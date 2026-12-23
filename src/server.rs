//! JSON-lines RPC over a Unix socket (`--listen`), shared with the UI loop.
//!
//! Each connection runs on its own threads and forwards request lines to the
//! thread that owns the `Editor` as `Request`s; that thread hands them to a
//! `Hub`, which answers them and tells subscribers about changes. Keeping the
//! editor on one thread means requests and key presses never interleave
//! within a command.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::editor::Editor;
use crate::rpc;

/// What a connection sends to the editor's thread; `usize` is the
/// connection's number.
pub enum Request {
    /// One request line and where to send the reply.
    Rpc(usize, String, Sender<String>),
    /// Send `changed` notifications to this connection from now on.
    Subscribe(usize, Sender<String>),
    /// A connection came, or went.
    Open(usize),
    Close(usize),
}

static NEXT_CONN: AtomicUsize = AtomicUsize::new(1);

/// Tell programs looking for a session (the MCP bridge, #80) that this one
/// listens on `sock`: `<state dir>/sessions/<pid>.json` holds the socket,
/// the working directory and the process. Returns the file, to remove when
/// the session ends; a file left by a session that was killed names a
/// process that is gone, and the bridge removes it.
pub fn register_session(sock: &std::path::Path) -> Option<PathBuf> {
    let dir = crate::undo::state_dir().join("sessions");
    std::fs::create_dir_all(&dir).ok()?;
    let cwd = std::env::current_dir().ok()?;
    let started = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let info = json!({"socket": cwd.join(sock), "cwd": cwd, "pid": std::process::id(), "started": started});
    let file = dir.join(format!("{}.json", std::process::id()));
    std::fs::write(&file, info.to_string() + "\n").ok()?;
    Some(file)
}

/// The socket of the session for directory `cwd`, as the MCP bridge finds
/// it (`find_session` in `plugin/kiri_mcp.py`): `KIRI_SOCKET` if it answers
/// (the kiri that started this program, #108), else of the sessions working
/// in it or in a directory above it, the closest, then the newest. A
/// session whose socket does not answer (killed, its file left) is skipped;
/// the bridge removes such files, this does not.
pub fn find_session(cwd: &std::path::Path) -> Option<PathBuf> {
    let mine = std::env::var_os("KIRI_SOCKET").filter(|s| !s.is_empty()).map(PathBuf::from);
    mine.filter(|s| connect(s).is_ok()).or_else(|| find_session_in(&crate::undo::state_dir().join("sessions"), cwd))
}

pub fn find_session_in(dir: &std::path::Path, cwd: &std::path::Path) -> Option<PathBuf> {
    let here = cwd.canonicalize().ok()?;
    let mut found: Vec<((usize, u64), PathBuf)> = Vec::new();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
        let Ok(info) = serde_json::from_str::<Value>(&text) else { continue };
        let (Some(top), Some(sock)) = (info["cwd"].as_str(), info["socket"].as_str()) else { continue };
        let Ok(top) = std::path::Path::new(top).canonicalize() else { continue };
        if here.starts_with(&top) {
            found.push(((top.as_os_str().len(), info["started"].as_u64().unwrap_or(0)), sock.into()));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, s)| s).find(|s| connect(s).is_ok())
}

/// Connect to a session's socket, whose path may be longer than the ~100
/// bytes such paths are limited to: then it is reached from its directory
/// (as `connect_unix` in the bridge; this changes the working directory for
/// a moment, so call it before starting threads that use relative paths).
pub fn connect(sock: &std::path::Path) -> io::Result<std::os::unix::net::UnixStream> {
    use std::os::unix::net::UnixStream;
    if sock.as_os_str().len() < 100 {
        return UnixStream::connect(sock);
    }
    let here = std::env::current_dir()?;
    std::env::set_current_dir(sock.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")))?;
    let s = UnixStream::connect(sock.file_name().unwrap_or_default());
    std::env::set_current_dir(here)?;
    s
}

/// The socket a kiri made: its device and inode, to tell it from one made
/// at the same path later by another kiri.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketId(u64, u64);

fn socket_id(path: &std::path::Path) -> Option<SocketId> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    std::fs::symlink_metadata(path).ok().filter(|m| m.file_type().is_socket()).map(|m| SocketId(m.dev(), m.ino()))
}

/// Remove the socket at `path` if it is still the one this kiri made (#110):
/// never a file (`kiri --listen README.md` once took README.md for the
/// socket's path and removed it), nor a socket another kiri made there since.
pub fn remove_socket(path: &std::path::Path, made: SocketId) {
    if socket_id(path) == Some(made) {
        let _ = std::fs::remove_file(path);
    }
}

/// Listen on `path` (#110): nothing there, it is made; a stale socket (no
/// one answers) is replaced; a socket another kiri listens on, or anything
/// that is not a socket, is an error and stays as it is. The socket made.
pub fn spawn_listener<T: Send + 'static>(
    path: PathBuf,
    tx: Sender<T>,
    wrap: fn(Request) -> T,
) -> io::Result<SocketId> {
    use std::os::unix::fs::FileTypeExt;
    if let Ok(m) = std::fs::symlink_metadata(&path) {
        if !m.file_type().is_socket() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} is not a socket: --listen takes the path of a socket to make (kiri does not replace a file)", path.display())));
        }
        if std::os::unix::net::UnixStream::connect(&path).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, format!("{} is in use by another session", path.display())));
        }
        let _ = std::fs::remove_file(&path);
    }
    let listener = UnixListener::bind(&path)?;
    let made = socket_id(&path).ok_or_else(|| io::Error::other(format!("{}: the socket was not made", path.display())))?;
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            let conn = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
            thread::spawn(move || {
                let Ok(mut writer) = stream.try_clone() else { return };
                if tx.send(wrap(Request::Open(conn))).is_err() {
                    return;
                }
                let (otx, orx) = mpsc::channel::<String>();
                thread::spawn(move || {
                    for line in orx {
                        if writeln!(writer, "{line}").is_err() {
                            break;
                        }
                    }
                });
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if line.trim().is_empty() {
                        continue;
                    }
                    // `subscribe` is answered and the subscriber kept in the
                    // same `Hub::handle`: sent as a second request, it could
                    // come after others, whose notifications it then missed
                    // (a busy CI machine paused this thread between the two).
                    if tx.send(wrap(Request::Rpc(conn, line, otx.clone()))).is_err() {
                        break;
                    }
                }
                let _ = tx.send(wrap(Request::Close(conn)));
            });
        }
    });
    Ok(made)
}

/// A socket this kiri listens on, and its session's file: what to remove
/// when it quits (`end`).
pub struct Listening {
    path: PathBuf,
    made: SocketId,
    session: Option<PathBuf>,
}

impl Listening {
    pub fn end(self) {
        remove_socket(&self.path, self.made);
        if let Some(f) = self.session {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// Listen on `path` (absolute), for those looking by directory too
/// (`register_session`), and give it to what this kiri starts from now on
/// in `KIRI_SOCKET` (#108). Setting the variable with threads about is
/// safe as long as only Rust reads it (std locks the environment); C code
/// reading it (`getenv`) at the same time could see it torn.
pub fn listen<T: Send + 'static>(path: &std::path::Path, tx: Sender<T>, wrap: fn(Request) -> T) -> io::Result<Listening> {
    let made = spawn_listener(path.to_path_buf(), tx, wrap)?;
    let session = register_session(path);
    std::env::set_var("KIRI_SOCKET", path);
    Ok(Listening { path: path.to_path_buf(), made, session })
}

fn uid() -> u32 {
    extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: getuid cannot fail and touches no memory of ours.
    unsafe { getuid() }
}

/// Where `:Listen` makes its socket when given no path (#108): `<pid>.sock`
/// in `kiri/` under `$TMPDIR` (on macOS each user's own), else in
/// `/tmp/kiri-<uid>/` (no `$TMPDIR`, or the path too long for a socket).
/// The directory is made for this user alone; one that others may enter is
/// refused: whoever reaches the socket can run commands as this user.
pub fn auto_socket() -> Result<PathBuf, String> {
    let name = format!("{}.sock", std::process::id());
    let tmp = std::env::var_os("TMPDIR").filter(|t| !t.is_empty()).map(|t| PathBuf::from(t).join("kiri"));
    let dir = tmp.filter(|d| d.join(&name).as_os_str().len() < 100).unwrap_or_else(|| PathBuf::from(format!("/tmp/kiri-{}", uid())));
    private_dir(&dir)?;
    Ok(dir.join(name))
}

/// Make `dir` (mode 0700), or make sure that it is this user's and no one
/// else's.
fn private_dir(dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let _ = std::fs::DirBuilder::new().mode(0o700).create(dir);
    let m = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !m.is_dir() || m.uid() != uid() || m.mode() & 0o077 != 0 {
        return Err(format!("{}: not a directory of yours alone: kiri does not put its socket there", dir.display()));
    }
    Ok(())
}

impl Editor {
    /// `:Listen [path]` (#108): listen on `path` (made absolute), or on
    /// `auto_socket` without one. Already listening, it is that socket
    /// (and an error with another path). Needs the screen's loop.
    pub fn listen(&mut self, path: Option<&str>) -> Result<PathBuf, String> {
        if let Some(s) = &self.socket {
            return match path {
                Some(p) if std::env::current_dir().map(|d| d.join(p)).ok().as_ref() != Some(s) => Err(format!("Listen: already listening on {}", s.display())),
                _ => Ok(s.clone()),
            };
        }
        let Some(start) = self.listener.as_mut() else {
            return Err("Listen: only kiri with a screen listens (not --embed or --headless)".into());
        };
        let p = match path {
            Some(p) => std::env::current_dir().map_err(|e| e.to_string())?.join(crate::ex::expand_tilde(p)),
            None => auto_socket()?,
        };
        start(&p)?;
        self.socket = Some(p.clone());
        Ok(p)
    }
}

/// `kiri {files}` run by a program a listening kiri started (`KIRI_SOCKET`,
/// #108): the files open in that kiri, the first one in its window, and
/// this one waits until none of them is in a window there (`:q`, `:bd`),
/// or that kiri ends; so it can be `git commit`'s editor. `s` is connected
/// to it, at `sock`. `line`: `+N`.
pub fn remote(s: std::os::unix::net::UnixStream, sock: &std::path::Path, files: &[PathBuf], line: Option<usize>) -> io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut w = s;
    let mut n = 0;
    let mut call = |method: &str, params: Value| -> io::Result<Value> {
        n += 1;
        writeln!(w, "{}", json!({"id": n, "method": method, "params": params}))?;
        let mut l = String::new();
        loop {
            l.clear();
            if r.read_line(&mut l)? == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the kiri ended"));
            }
            let v: Value = serde_json::from_str(&l).unwrap_or_default();
            if v["id"] == json!(n) {
                return match v.get("error") {
                    Some(e) => Err(io::Error::other(e["message"].as_str().unwrap_or("error").to_string())),
                    None => Ok(v["result"].clone()),
                };
            }
        }
    };
    call("hello", json!({"name": format!("kiri {}", std::process::id()), "role": "viewer"}))?;
    let here = std::env::current_dir()?;
    let there = PathBuf::from(call("state", json!({}))?["cwd"].as_str().unwrap_or_default());
    let paths: Vec<PathBuf> = files.iter().map(|f| here.join(f)).collect();
    // The first file last, to be the one in the window.
    for (k, p) in paths.iter().enumerate().rev() {
        let shown = p.strip_prefix(&there).unwrap_or(p);
        call("open", json!({"path": shown, "focus": k == 0}))?;
    }
    if let Some(l) = line {
        call("ex", json!({"cmd": l.to_string()}))?;
    }
    eprintln!("kiri: opened in the kiri at {}; waiting for it to close them there (Ctrl-C to stop)", sock.display());
    let same = |a: &std::path::Path, b: &std::path::Path| a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y);
    loop {
        // The kiri ended (or broke): nothing more to wait for.
        let Ok(st) = call("state", json!({})) else { return Ok(()) };
        let open = st["buffers"].as_array().into_iter().flatten().any(|b| {
            b["shown"] == json!(true) && b["path"].as_str().is_some_and(|bp| paths.iter().any(|p| same(&there.join(bp), p)))
        });
        if !open {
            return Ok(());
        }
        thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// One connection as it is now (#81). Nothing of its past is kept: when
/// it goes, it is forgotten (#49).
pub struct Conn {
    /// From `hello`; none if it never said one.
    pub name: Option<String>,
    /// From `hello`; an agent if it never said one.
    pub role: Role,
    /// A lookout's problems now (`report`), replaced whole each time.
    pub report: Vec<Value>,
    /// A line it says about itself (`note`, #256): what the status cell
    /// shows of it. Any connection may set one; it goes with it.
    pub note: Option<String>,
    /// When it came (seconds since the epoch).
    pub since: u64,
    /// Its last request.
    pub last: Instant,
    /// The file its last request with a `path` was about.
    pub file: Option<String>,
    /// From `hello`: the AI agent's process the bridge runs under, which
    /// ties it to the state its hooks send (#104, #167), the kind of agent
    /// (`claude`, `agy`, ...), `KIRI_CELL` (#103) and `KIRI_PLACE` (`desk`
    /// for a cell of the hub's desk, #192).
    pub agent_pid: Option<u32>,
    pub agent: Option<String>,
    pub cell: Option<String>,
    pub place: Option<String>,
}

/// What a connection is, from `hello`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// An AI agent: counted on the status line (`showagents`).
    Agent,
    /// A window that only looks (#71, `kiri --status`): not counted.
    Viewer,
    /// A lookout (#102; a ghost until #188): not counted, and the hub
    /// refuses its writes. It stays one until it goes.
    Lookout,
    /// A person at a screen of their own, not kiri's (the hub's editor in a
    /// browser, #146): writes as an agent does, and is not counted as one
    /// (#157).
    Resident,
}

impl Role {
    const ALL: [Role; 4] = [Role::Agent, Role::Viewer, Role::Lookout, Role::Resident];

    /// Its name in `hello` and in `agents`.
    pub fn name(self) -> &'static str {
        match self {
            Role::Agent => "agent",
            Role::Viewer => "viewer",
            Role::Lookout => "lookout",
            Role::Resident => "resident",
        }
    }

    /// `ghost` is the lookout's name of before #188: the bridges and
    /// hooks of sessions running now still say it.
    fn from_name(name: &str) -> Option<Role> {
        let name = if name == "ghost" { "lookout" } else { name };
        Role::ALL.into_iter().find(|r| r.name() == name)
    }
}

/// What an AI agent's session (Claude Code's first, #104; any kind, #167)
/// is doing now, as its hooks last said. Replaced at each change,
/// forgotten when the session ends or its process is gone: no history.
pub struct Session {
    /// One of `AGENT_STATES`.
    pub state: &'static str,
    /// The kind of agent (`claude`, `agy`, ...), if its hook said.
    pub agent: Option<String>,
    pub session_id: Option<String>,
    /// Claude Code's file of the conversation (`transcript_path`): the
    /// hub's desk goes on with a conversation only when it is there.
    pub transcript: Option<String>,
    pub cwd: Option<String>,
    pub cell: Option<String>,
    /// Where its cell is, from `KIRI_PLACE`: `desk` for a panel of the
    /// hub's desk (#192), whose cells have the Ghostty grid's names; none
    /// for the Ghostty grid.
    pub place: Option<String>,
    /// When the state last changed.
    pub changed: Instant,
}

/// The states of `agent_state`: at work, waiting for the person to allow a
/// tool, waiting for the person's next prompt. The last two count as
/// waiting for the person (the status line's `!N`).
pub const AGENT_STATES: [&str; 3] = ["working", "permission", "reply"];

/// The agent's process in `hello` and `agent_state` (#167): `agent_pid`,
/// or `claude_pid` from a bridge or a hook of before.
fn pid_param(p: &Value) -> Option<u32> {
    let n = p.get("agent_pid").or_else(|| p.get("claude_pid")).and_then(Value::as_u64)?;
    (n > 0 && n <= i32::MAX as u64).then_some(n as u32)
}

/// The kind of agent (`agent`); Claude Code when only `claude_pid` says.
fn kind_param(p: &Value) -> Option<String> {
    let given = p.get("agent").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    given.or_else(|| p.get("claude_pid").filter(|v| !v.is_null()).map(|_| "claude".to_string()))
}

/// Whether process `pid` is there (someone else's counts too).
fn alive(pid: u32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const ESRCH: i32 = 3; // the same on macOS and Linux
    // SAFETY: signal 0 sends nothing; it only asks whether the process is there.
    pid > 0 && pid <= i32::MAX as u32 && (unsafe { kill(pid as i32, 0) } == 0 || io::Error::last_os_error().raw_os_error() != Some(ESRCH))
}

/// Where the hooks write the Claude Code logs (#113), for the answer of
/// `agent_state`: null with 'claudelog' off; else the directory, and for a
/// session in a cell of the grid this kiri opened, when the grid was
/// opened (the hook names the grid's directory after it, in local time).
fn log_answer(ed: &Editor, in_cell: bool) -> Value {
    if !ed.set.claudelog {
        return Value::Null;
    }
    let dir = std::env::current_dir().unwrap_or_default().join(".kiri").join("claude");
    #[cfg(feature = "ghostty")]
    let grid = ed.ghostty.grid.table.as_ref().filter(|_| in_cell).map(|t| t.opened);
    #[cfg(not(feature = "ghostty"))]
    let grid: Option<u64> = {
        let _ = in_cell;
        None
    };
    json!({"dir": dir.display().to_string(), "grid": grid})
}

/// A Claude Code log the hook just wrote to (#113): read it again if it is
/// open with no changes (one undo step). A window whose cursor was on its
/// last line stays on the last line, as `tail -f`; one scrolled up to read
/// stays where it is.
fn follow_log(ed: &mut Editor, path: &std::path::Path) {
    let Some(i) = ed.bufs.iter().position(|b| b.path.as_deref().is_some_and(|p| crate::editor::same_file(p, path))) else { return };
    if ed.bufs[i].modified() {
        return;
    }
    let Ok((new, _)) = crate::buffer::Buffer::open(path) else { return };
    if new.text == ed.bufs[i].text {
        return;
    }
    let last = ed.bufs[i].last_line();
    let (active, cur) = (ed.win, ed.cur);
    let mine = |w: &crate::window::Window| w.id != active && w.buf == i && w.view.cursor.line == last;
    let tails: Vec<usize> = ed.wins.iter().chain(ed.tabs.iter().flat_map(|t| t.wins.iter())).filter(|w| mine(w)).map(|w| w.id).collect();
    let here = cur == i && ed.bufs[i].cursor.line == last;
    ed.external_edit_in(i, move |b| b.read_again(new));
    let end = crate::buffer::Pos::new(ed.bufs[i].last_line(), 0);
    for w in ed.wins.iter_mut().chain(ed.tabs.iter_mut().flat_map(|t| t.wins.iter_mut())).filter(|w| tails.contains(&w.id)) {
        w.view.cursor = end;
        w.view.want_dirty = true;
    }
    if here {
        ed.bufs[i].cursor = end;
        ed.bufs[i].want_dirty = true;
    }
    // Every window of this tab page scrolls to its cursor.
    ed.sync_layout();
}

/// Answers requests and notifies subscribers when the buffer changes, or
/// when the connections do.
#[derive(Default)]
pub struct Hub {
    subscribers: Vec<(usize, Sender<String>)>,
    /// What was last reported: the current buffer and its version, and a
    /// sum over all buffers (an agent may have changed one that is not on
    /// screen).
    last_seen: Option<(usize, u64, u64)>,
    conns: BTreeMap<usize, Conn>,
    /// The agents' sessions by the pid of their process (#104, #167).
    sessions: BTreeMap<u32, Session>,
    /// The list changed since `agents_changed` was last sent: someone came
    /// or went, said `hello`, or moved to another file (not the time of a
    /// request alone, or every request would send one).
    conns_changed: bool,
    /// The fog and its members when `agents_changed` was last sent: the
    /// person may clear it, which takes everyone out.
    last_fog: (bool, usize),
    /// The switches when `notify` last looked (#43, `toggles::states`).
    #[cfg(feature = "toggles")]
    last_toggles: Option<crate::builtin::toggles::States>,
}

impl Hub {
    pub fn handle(&mut self, ed: &mut Editor, req: Request) {
        match req {
            Request::Rpc(conn, line, reply) => {
                if let Some(resp) = self.request(ed, conn, &line) {
                    let _ = reply.send(resp);
                }
                // After its answer: what changes from now on comes after it.
                if line.contains("\"subscribe\"") {
                    self.subscribers.push((conn, reply));
                }
            }
            Request::Subscribe(conn, s) => self.subscribers.push((conn, s)),
            Request::Open(conn) => {
                let since = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                self.conns.insert(conn, Conn { name: None, role: Role::Agent, report: Vec::new(), note: None, since, last: Instant::now(), file: None, agent_pid: None, agent: None, cell: None, place: None });
                self.conns_changed = true;
            }
            Request::Close(conn) => {
                // Gone without `leave`: out of the fog, which stays (#88).
                ed.fog_gone(conn);
                self.conns.remove(&conn);
                self.subscribers.retain(|(c, _)| *c != conn);
                self.conns_changed = true;
            }
        }
        // A session counts before its bridge connects (#104).
        let alone = self.sessions.keys().filter(|p| !self.conns.values().any(|c| c.agent_pid == Some(**p))).count();
        ed.agents = self.conns.values().filter(|c| c.role == Role::Agent).count() + alone;
        ed.waiting = self.sessions.values().filter(|c| c.state != "working").count();
    }

    /// `agent_state` from an agent's hook (#104, #167): the session's state
    /// replaces the one before; `ended` forgets it. The same state again
    /// (`PostToolUse` after each tool) changes nothing and tells nobody.
    /// With `log`, the hook wrote that Claude Code log (#113), which is read
    /// again; the answer says where the logs go (`log_answer`).
    fn agent_state(&mut self, ed: &mut Editor, p: &Value) -> Result<Value, String> {
        let Some(pid) = pid_param(p) else { return Err("agent_pid: the pid of the agent's process".to_string()) };
        let state = p.get("state").and_then(Value::as_str).unwrap_or("");
        let text = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
        if state == "ended" {
            let gone = self.sessions.remove(&pid);
            // Its cell of the Ghostty grid has no conversation to go on with.
            #[cfg(feature = "ghostty")]
            if let Some(s) = gone.as_ref().filter(|s| s.place.is_none()) {
                if let Some(cell) = s.cell.as_deref() {
                    crate::builtin::grid::ended(ed, cell, s.session_id.as_deref());
                }
            }
            self.conns_changed |= gone.is_some();
        } else {
            let Some(state) = AGENT_STATES.iter().find(|s| **s == state) else {
                return Err(format!("state is one of {}, or ended; not {state:?}", AGENT_STATES.join(", ")));
            };
            let (agent, session_id, transcript, cwd, cell, place) = (kind_param(p), text("session_id"), text("transcript"), text("cwd"), text("cell"), text("place"));
            let same = self.sessions.get(&pid).is_some_and(|c| c.state == *state && c.agent == agent && c.session_id == session_id && c.transcript == transcript && c.cwd == cwd && c.cell == cell && c.place == place);
            if !same {
                // The conversation its cell of the Ghostty grid goes on with.
                #[cfg(feature = "ghostty")]
                if let (Some(c), Some(a), Some(s), None) = (&cell, &agent, &session_id, &place) {
                    let r = crate::builtin::grid::Resume { agent: a.clone(), session: s.clone(), transcript: transcript.clone() };
                    crate::builtin::grid::told(ed, c, r, text("role").as_deref() == Some("lookout"));
                }
                self.sessions.insert(pid, Session { state, agent, session_id, transcript, cwd, cell, place, changed: Instant::now() });
                self.conns_changed = true;
            }
        }
        // Sessions whose agent is gone (it crashed, or was killed before
        // `SessionEnd`) go too.
        self.prune();
        if let Some(log) = p.get("log").and_then(Value::as_str) {
            follow_log(ed, std::path::Path::new(log));
        }
        Ok(json!({"log": log_answer(ed, p.get("cell").is_some_and(Value::is_string))}))
    }

    /// Forget the agents' sessions whose process is gone.
    fn prune(&mut self) {
        let before = self.sessions.len();
        self.sessions.retain(|pid, _| alive(*pid));
        self.conns_changed |= self.sessions.len() != before;
    }

    /// `hello`, `agents`, `report` (#102) and `fog` with `join` / `leave`
    /// (#88) are about the connections, which only the hub knows; the rest
    /// goes to `rpc`, noting the file a request is about. A lookout's
    /// requests that could change anything are refused here (403), so no
    /// lookout writes whatever the program behind it does.
    fn request(&mut self, ed: &mut Editor, conn: usize, line: &str) -> Option<String> {
        let lookout = self.conns.get(&conn).is_some_and(|c| c.role == Role::Lookout);
        let Ok(req) = serde_json::from_str::<Value>(line) else {
            return if lookout { None } else { rpc::handle_line(ed, line) };
        };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(json!({}));
        let id = req.get("id").cloned();
        if lookout && !lookout_may(method, &params) {
            let m = format!("a lookout only reads: {method} is refused");
            return Some(json!({"id": id?, "error": {"code": 403, "message": m}}).to_string());
        }
        if let Some(c) = self.conns.get_mut(&conn) {
            c.last = Instant::now();
            // A lookout reads every file it checks: that is not where it is.
            if let Some(p) = params.get("path").and_then(Value::as_str).filter(|_| c.role != Role::Lookout) {
                if c.file.as_deref() != Some(p) {
                    c.file = Some(p.to_string());
                    self.conns_changed = true;
                }
            }
        }
        let res = match method {
            "hello" => {
                let name = params.get("role").and_then(Value::as_str).unwrap_or("agent");
                match Role::from_name(name) {
                    None => Err(format!("role is agent, viewer, lookout or resident, not {name}")),
                    Some(r) if lookout && r != Role::Lookout => Err("a lookout stays a lookout until it goes".to_string()),
                    Some(role) => {
                        if let Some(c) = self.conns.get_mut(&conn) {
                            c.name = params.get("name").and_then(Value::as_str).map(str::to_string);
                            c.role = role;
                            c.agent_pid = pid_param(&params);
                            c.agent = kind_param(&params);
                            c.cell = params.get("cell").and_then(Value::as_str).map(str::to_string);
                            c.place = params.get("place").and_then(Value::as_str).map(str::to_string);
                        }
                        self.conns_changed = true;
                        Ok(json!({"connection": conn}))
                    }
                }
            }
            "agents" => {
                self.prune();
                Ok(json!({"agents": self.list(ed)}))
            }
            "agent_state" => {
                // A hook's connection lasts for this one request: not an agent.
                if let Some(c) = self.conns.get_mut(&conn) {
                    c.role = Role::Viewer;
                }
                self.agent_state(ed, &params)
            }
            "report" if !lookout => Err("report is for a lookout (hello with role lookout)".to_string()),
            "report" => report_items(&params).map(|items| {
                let n = items.len();
                if let Some(c) = self.conns.get_mut(&conn).filter(|c| c.report != items) {
                    c.report = items;
                    self.conns_changed = true;
                }
                json!({"items": n})
            }),
            "note" => note_text(&params).map(|note| {
                if let Some(c) = self.conns.get_mut(&conn).filter(|c| c.note != note) {
                    c.note = note;
                    self.conns_changed = true;
                }
                json!({})
            }),
            "fog" if ["join", "leave"].iter().any(|k| params.get(k).and_then(Value::as_bool).unwrap_or(false)) => {
                self.conns_changed = true;
                rpc::fog_peer(ed, conn, &params)
            }
            _ => return rpc::handle_request(ed, &req),
        };
        let id = id?;
        Some(match res {
            Ok(v) => json!({"id": id, "result": v}),
            Err(m) => json!({"id": id, "error": {"code": 400, "message": m}}),
        }
        .to_string())
    }

    /// The connections now: agents, viewers, lookouts and residents, with how long each
    /// has been quiet and whether it is in the deep fog; a lookout also with
    /// its problems now (`report`). A bridge that said its `agent_pid`
    /// carries its session's state (#104); a session whose bridge has not
    /// connected is a row of its own, with no connection. The rows of
    /// agents have the same keys (null when unknown).
    pub fn list(&self, ed: &Editor) -> Vec<Value> {
        let secs = |i: Instant| (i.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        let with_state = |mut row: Value, pid: Option<u32>, agent: Option<&String>, cell: Option<&String>, place: Option<&String>| {
            let cl = pid.and_then(|p| self.sessions.get(&p));
            row["agent_pid"] = json!(pid);
            row["agent"] = json!(agent.or(cl.and_then(|c| c.agent.as_ref())));
            row["cell"] = json!(cell.or(cl.and_then(|c| c.cell.as_ref())));
            row["state"] = json!(cl.map(|c| c.state));
            row["state_s"] = json!(cl.map(|c| secs(c.changed)));
            row["session_id"] = json!(cl.and_then(|c| c.session_id.as_ref()));
            row["transcript"] = json!(cl.and_then(|c| c.transcript.as_ref()));
            row["cwd"] = json!(cl.and_then(|c| c.cwd.as_ref()));
            row["place"] = json!(place.or(cl.and_then(|c| c.place.as_ref())));
            row
        };
        let mut rows: Vec<Value> = self
            .conns
            .iter()
            .map(|(n, c)| {
                let mut v = json!({"connection": n, "name": c.name, "role": c.role.name(), "since": c.since,
                       "idle_s": secs(c.last), "file": c.file, "fog": ed.in_fog(*n), "note": c.note});
                if c.role == Role::Lookout {
                    v["report"] = json!(c.report);
                }
                with_state(v, c.agent_pid, c.agent.as_ref(), c.cell.as_ref(), c.place.as_ref())
            })
            .collect();
        for pid in self.sessions.keys().filter(|p| !self.conns.values().any(|c| c.agent_pid == Some(**p))) {
            let row = json!({"connection": null, "name": null, "role": "agent", "since": null, "idle_s": null, "file": null, "fog": false, "note": null});
            rows.push(with_state(row, Some(*pid), None, None, None));
        }
        rows
    }

    /// Call after a batch of events: sends `changed` if the current buffer
    /// or the version of any buffer changed since the last call, and
    /// `agents_changed` if the connections did.
    pub fn notify(&mut self, ed: &Editor) {
        let all = ed.bufs.iter().fold(0u64, |acc, b| acc.wrapping_add((b.id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ b.version));
        let seen = (ed.buf().id, ed.buf().version, all);
        if self.last_seen != Some(seen) && !self.subscribers.is_empty() {
            let n = rpc::notification(ed);
            self.subscribers.retain(|(_, s)| s.send(n.clone()).is_ok());
        }
        self.last_seen = Some(seen);
        // A switch turned (#43), by whoever: `toggled`.
        #[cfg(feature = "toggles")]
        {
            let now = crate::builtin::toggles::states(ed);
            if let Some(before) = self.last_toggles.filter(|&b| b != now && !self.subscribers.is_empty()) {
                let n = crate::builtin::toggles::toggled(ed, before, now);
                self.subscribers.retain(|(_, s)| s.send(n.clone()).is_ok());
            }
            self.last_toggles = Some(now);
        }
        let fog = (ed.set.deepfog, ed.fog_peers.members.as_ref().map_or(0, |m| m.len()));
        if fog != self.last_fog {
            self.last_fog = fog;
            self.conns_changed = true;
        }
        if self.conns_changed {
            self.conns_changed = false;
            if !self.subscribers.is_empty() {
                let n = json!({"method": "agents_changed", "params": {"agents": self.list(ed)}}).to_string();
                self.subscribers.retain(|(_, s)| s.send(n.clone()).is_ok());
            }
        }
    }
}

/// What a lookout (#102) may ask: what reads, and its own report.
fn lookout_may(method: &str, params: &Value) -> bool {
    let flag = |k: &str| params.get(k).and_then(Value::as_bool).unwrap_or(false);
    match method {
        "state" | "subscribe" | "get_lines" | "get_text" | "search" | "registers" | "help" | "agents" | "hello" | "report" | "note" | "toggles" => true,
        // The language servers read (#143): asking one changes no text.
        "lsp_diagnostics" | "lsp_request" | "lsp_result" => true,
        "fog" => !["enter", "clear", "join", "leave"].iter().any(|k| flag(k)),
        _ => false,
    }
}

/// The most problems one report holds.
const REPORT_MAX: usize = 1000;

/// A report's `items`, each as `{path, line, col, severity, text}`: `path`
/// may be null (a problem of no one file), `line` and `col` count from 1
/// as a compiler prints them (null if not known), `severity` is `error`
/// (the default), `warning` or `info`.
/// The most characters of a note (#256): one line of the status cell.
const NOTE_MAX: usize = 200;

/// A `note`'s text: one line (runs of whitespace and control characters
/// made one space), none when empty or null.
fn note_text(params: &Value) -> Result<Option<String>, String> {
    let text = match params.get("text") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s,
        Some(_) => return Err("text is a string".into()),
    };
    let line = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    match line.chars().count() {
        0 => Ok(None),
        n if n > NOTE_MAX => Err(format!("a note is at most {NOTE_MAX} characters, not {n}")),
        _ => Ok(Some(line)),
    }
}

fn report_items(params: &Value) -> Result<Vec<Value>, String> {
    let list = params.get("items").and_then(Value::as_array).ok_or("missing items array")?;
    if list.len() > REPORT_MAX {
        return Err(format!("{} items: a report holds at most {REPORT_MAX}", list.len()));
    }
    let mut out = Vec::with_capacity(list.len());
    for (k, it) in list.iter().enumerate() {
        let text = it.get("text").and_then(Value::as_str).ok_or(format!("item {k}: missing text"))?;
        let severity = it.get("severity").and_then(Value::as_str).unwrap_or("error");
        if !matches!(severity, "error" | "warning" | "info") {
            return Err(format!("item {k}: severity is error, warning or info, not {severity}"));
        }
        let num = |key: &str| match it.get(key) {
            None | Some(Value::Null) => Ok(Value::Null),
            Some(v) => v.as_u64().filter(|&n| n > 0).map(Value::from).ok_or(format!("item {k}: {key} counts from 1")),
        };
        let path = match it.get("path") {
            None | Some(Value::Null) => Value::Null,
            Some(Value::String(s)) => json!(s),
            Some(_) => return Err(format!("item {k}: path is a string")),
        };
        out.push(json!({"path": path, "line": num("line")?, "col": num("col")?, "severity": severity, "text": text}));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    struct Client {
        w: UnixStream,
        r: BufReader<UnixStream>,
    }

    impl Client {
        fn connect(path: &std::path::Path) -> Client {
            let w = UnixStream::connect(path).unwrap();
            w.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let r = BufReader::new(w.try_clone().unwrap());
            Client { w, r }
        }

        fn send(&mut self, v: Value) {
            writeln!(self.w, "{v}").unwrap();
        }

        fn recv(&mut self) -> Value {
            let mut line = String::new();
            self.r.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap()
        }

        /// The next message, or None if none comes in the read timeout.
        fn try_recv(&mut self) -> Option<Value> {
            let mut line = String::new();
            self.r.read_line(&mut line).ok().filter(|&n| n > 0)?;
            serde_json::from_str(&line).ok()
        }

        /// The next message that is not about who is connected (those
        /// come whenever someone comes or goes) nor `toggled` (a buffer
        /// unsaved is a notice, #43).
        fn recv_no_agents(&mut self) -> Value {
            loop {
                let m = self.recv();
                if m["method"] != "agents_changed" && m["method"] != "toggled" {
                    return m;
                }
            }
        }
    }

    /// Two clients on one session: one edits, the other subscribes, and a
    /// stale `if_version` is refused (the flow of tools/agents_demo.py).
    #[test]
    fn socket_session() {
        // Short path: macOS limits Unix socket paths to 104 bytes.
        let path = PathBuf::from(format!("/tmp/kiri-test-{}.sock", std::process::id()));
        let (tx, rx) = mpsc::channel::<Request>();
        spawn_listener(path.clone(), tx, |r| r).unwrap();

        // The editor thread: what the UI loop does, minus the terminal.
        let editor = thread::spawn(move || {
            let mut ed = Editor::new();
            ed.bufs[0] = Buffer::from_text("a\nb");
            let mut hub = Hub::default();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ed.quit && Instant::now() < deadline {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(req) => hub.handle(&mut ed, req),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                hub.notify(&ed);
            }
            ed.buf().contents()
        });

        let mut a = Client::connect(&path);
        let mut b = Client::connect(&path);
        b.send(json!({"id": 1, "method": "subscribe"}));
        assert!(b.recv()["result"].is_object());
        a.send(json!({"id": 1, "method": "state"}));
        let v0 = a.recv()["result"]["version"].as_u64().unwrap();

        a.send(json!({"id": 2, "method": "set_lines", "params": {"start": 0, "end": 1, "lines": ["A"], "if_version": v0}}));
        let v1 = a.recv()["result"]["version"].as_u64().unwrap();
        assert_ne!(v0, v1);
        // B hears about it, with the new state.
        let n = b.recv_no_agents();
        assert_eq!(n["method"], "changed");
        assert_eq!(n["params"]["version"].as_u64(), Some(v1));

        // B edits with the version it had: refused.
        b.send(json!({"id": 2, "method": "insert", "params": {"at": {"line": 0, "col": 0}, "text": "x", "if_version": v0}}));
        let r = b.recv_no_agents();
        assert_eq!(r["id"], 2);
        assert_eq!(r["error"]["code"], 409);
        // Out of range: refused, not clamped.
        b.send(json!({"id": 3, "method": "insert", "params": {"at": {"line": 9, "col": 0}, "text": "x"}}));
        assert_eq!(b.recv_no_agents()["error"]["code"], 400);

        a.send(json!({"id": 3, "method": "quit", "params": {"force": true}}));
        a.recv();
        assert_eq!(editor.join().unwrap(), "A\nb\n");
        let _ = std::fs::remove_file(&path);
    }

    /// Who is here now (#81): `hello`, `agents`, the count for the status
    /// line (viewers not in it), and `agents_changed` to subscribers.
    #[test]
    fn presence() {
        let path = PathBuf::from(format!("/tmp/kiri-test-p{}.sock", std::process::id()));
        let (tx, rx) = mpsc::channel::<Request>();
        spawn_listener(path.clone(), tx, |r| r).unwrap();
        let (count_tx, count_rx) = mpsc::channel::<usize>();
        let editor = thread::spawn(move || {
            let mut ed = Editor::new();
            let mut hub = Hub::default();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ed.quit && Instant::now() < deadline {
                match rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(req) => hub.handle(&mut ed, req),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                hub.notify(&ed);
                let _ = count_tx.send(ed.agents);
            }
        });
        let count = |n: usize| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if count_rx.recv_timeout(Duration::from_millis(100)) == Ok(n) {
                    return true;
                }
            }
            false
        };
        let mut view = Client::connect(&path);
        view.send(json!({"id": 1, "method": "hello", "params": {"name": "browser", "role": "viewer"}}));
        assert!(view.recv()["result"]["connection"].is_u64());
        view.send(json!({"id": 2, "method": "subscribe"}));
        assert!(view.recv()["result"].is_object());
        assert!(count(0), "a viewer is not an agent");
        let mut a = Client::connect(&path);
        a.send(json!({"id": 1, "method": "hello", "params": {"name": "worker-1"}}));
        a.recv();
        let mut b = Client::connect(&path);
        b.send(json!({"id": 1, "method": "get_lines", "params": {"path": "/tmp/kiri-presence-x.txt", "start": 0, "end": 1}}));
        b.recv();
        assert!(count(2));
        // The list: a named one, one that never said hello, the viewer.
        a.send(json!({"id": 2, "method": "agents"}));
        let list = a.recv()["result"]["agents"].as_array().unwrap().clone();
        let names: Vec<Value> = list.iter().map(|c| c["name"].clone()).collect();
        assert_eq!(names, vec![json!("browser"), json!("worker-1"), Value::Null]);
        assert_eq!(list[2]["file"], "/tmp/kiri-presence-x.txt");
        assert_eq!(list[0]["role"], "viewer");
        // The viewer heard of them; a bad role is refused. (It once timed
        // out on CI and never locally: on failure, say what came.)
        let mut got = Vec::new();
        let heard = loop {
            let Some(n) = view.try_recv() else { break false };
            if n["method"] == "agents_changed" && n["params"]["agents"].as_array().is_some_and(|a| a.len() == 3) {
                break true;
            }
            got.push(n);
        };
        assert!(heard, "the viewer heard only: {got:?}");
        a.send(json!({"id": 3, "method": "hello", "params": {"role": "boss"}}));
        assert_eq!(a.recv()["error"]["code"], 400);
        // One goes: it is forgotten.
        drop(b);
        assert!(count(1));
        a.send(json!({"id": 4, "method": "quit", "params": {"force": true}}));
        a.recv();
        editor.join().unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// `--listen` never removes what is not a socket, nor a live one.
    #[test]
    fn listen_path() {
        let dir = std::env::temp_dir().join(format!("kiri-listen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("README.md");
        std::fs::write(&file, "keep me").unwrap();
        let (tx, _rx) = std::sync::mpsc::channel::<Request>();
        let e = spawn_listener(file.clone(), tx.clone(), |r| r).unwrap_err();
        assert!(e.to_string().contains("is not a socket"), "{e}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
        // A symbolic link to a file: neither is touched.
        let link = dir.join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(spawn_listener(link.clone(), tx.clone(), |r| r).is_err());
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
        // A stale socket is replaced; a live one is not, and still answers.
        let sock = dir.join("s");
        drop(UnixListener::bind(&sock).unwrap());
        let made = spawn_listener(sock.clone(), tx.clone(), |r| r).unwrap();
        let e = spawn_listener(sock.clone(), tx.clone(), |r| r).unwrap_err();
        assert!(e.to_string().contains("is in use by another session"), "{e}");
        assert!(std::os::unix::net::UnixStream::connect(&sock).is_ok());
        // Quitting removes only the socket it made: not a file, not one made
        // there since by another kiri.
        remove_socket(&file, made);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
        std::fs::remove_file(&sock).unwrap();
        let other = UnixListener::bind(&sock).unwrap();
        remove_socket(&sock, made);
        assert!(sock.exists());
        drop(other);
        let made = socket_id(&sock).unwrap();
        remove_socket(&sock, made);
        assert!(!sock.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `:Listen` (#108): its directory is the user's alone, and it listens
    /// once.
    #[test]
    fn listen_later() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("kiri-listen-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mine = dir.join("mine");
        private_dir(&mine).unwrap();
        assert_eq!(std::fs::metadata(&mine).unwrap().permissions().mode() & 0o777, 0o700);
        private_dir(&mine).unwrap();
        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_dir(&open).unwrap_err().contains("not a directory of yours alone"));
        std::fs::write(dir.join("file"), "").unwrap();
        assert!(private_dir(&dir.join("file")).is_err());
        let auto = auto_socket().unwrap();
        assert_eq!(auto.file_name().unwrap().to_string_lossy(), format!("{}.sock", std::process::id()));
        assert!(auto.as_os_str().len() < 100);
        let mut ed = Editor::new();
        assert_eq!(ed.listen(None).unwrap_err(), "Listen: only kiri with a screen listens (not --embed or --headless)");
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let a = asked.clone();
        ed.listener = Some(Box::new(move |p: &std::path::Path| {
            a.lock().unwrap().push(p.to_path_buf());
            Ok(())
        }));
        let sock = dir.join("k.sock");
        assert_eq!(ed.exec_ex(&format!("Listen {}", sock.display())), Ok(()));
        assert_eq!(ed.msg, Some((format!("listening on {}", sock.display()), false)));
        assert_eq!(ed.listen(None), Ok(sock.clone()));
        assert_eq!(ed.listen(Some("other.sock")).unwrap_err(), format!("Listen: already listening on {}", sock.display()));
        assert_eq!(*asked.lock().unwrap(), vec![sock]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `kiri {file}` under `KIRI_SOCKET` (#108): the file opens in that
    /// kiri, and the caller waits until it is in no window there.
    #[test]
    fn remote_waits_till_closed() {
        let dir = std::env::temp_dir().join(format!("kiri-remote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (sock, file) = (dir.join("k.sock"), dir.join("msg.txt"));
        std::fs::write(&file, "hello\n").unwrap();
        let (tx, rx) = mpsc::channel::<Request>();
        spawn_listener(sock.clone(), tx, |r| r).unwrap();
        thread::spawn(move || {
            let mut ed = Editor::new();
            let mut hub = Hub::default();
            for req in rx {
                hub.handle(&mut ed, req);
            }
        });
        let (s, f) = (sock.clone(), file.clone());
        let waiting = thread::spawn(move || remote(connect(&s).unwrap(), &s, &[f], Some(1)));
        let mut c = BufReader::new(connect(&sock).unwrap());
        let mut ask = |method: &str, params: Value| -> Value {
            writeln!(c.get_mut(), "{}", json!({"id": 1, "method": method, "params": params})).unwrap();
            let mut l = String::new();
            c.read_line(&mut l).unwrap();
            serde_json::from_str::<Value>(&l).unwrap()["result"].clone()
        };
        let shown = |st: &Value| st["buffers"].as_array().unwrap().iter().any(|b| b["path"].as_str().is_some_and(|p| p.ends_with("msg.txt")) && b["shown"] == json!(true));
        let t = Instant::now();
        while !shown(&ask("state", json!({}))) {
            assert!(t.elapsed().as_secs() < 5, "never opened");
            thread::sleep(std::time::Duration::from_millis(20));
        }
        thread::sleep(std::time::Duration::from_millis(400));
        assert!(!waiting.is_finished(), "it waits while the file is in a window");
        ask("ex", json!({"cmd": "bd"}));
        let t = Instant::now();
        while !waiting.is_finished() {
            assert!(t.elapsed().as_secs() < 5, "still waiting after :bd");
            thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(waiting.join().unwrap().is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// One request from connection `conn`, straight to the hub; the result.
    fn ask(hub: &mut Hub, ed: &mut Editor, conn: usize, method: &str, params: Value) -> Value {
        let (tx, rx) = mpsc::channel();
        hub.handle(ed, Request::Rpc(conn, json!({"id": 1, "method": method, "params": params}).to_string(), tx));
        let r: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap();
        if r["error"].is_object() {
            r
        } else {
            r["result"].clone()
        }
    }

    /// `subscribe` keeps the subscriber as it answers: what changes right
    /// after is heard, after the answer. (It was a second request from the
    /// connection's thread, which could come after the next connections,
    /// and `presence` failed on CI when it did.)
    #[test]
    fn subscribed_as_answered() {
        let mut ed = Editor::new();
        let mut hub = Hub::default();
        let (tx, rx) = mpsc::channel();
        hub.handle(&mut ed, Request::Open(1));
        hub.handle(&mut ed, Request::Rpc(1, r#"{"id":1,"method":"subscribe"}"#.into(), tx));
        hub.notify(&ed);
        hub.handle(&mut ed, Request::Open(2));
        hub.notify(&ed);
        let got: Vec<Value> = rx.try_iter().map(|l| serde_json::from_str(&l).unwrap()).collect();
        assert_eq!(got.first().map(|m| m["id"].clone()), Some(json!(1)), "the answer first: {got:?}");
        assert!(got.iter().any(|m| m["method"] == "agents_changed" && m["params"]["agents"].as_array().is_some_and(|a| a.len() == 2)));
    }

    /// A switch turned (#43) by a key, by `:set`, or by another connection's
    /// `toggle`: subscribers hear `toggled` once, naming it. Nothing is sent
    /// when nothing turned.
    #[cfg(feature = "toggles")]
    #[test]
    fn toggled() {
        let mut ed = Editor::new();
        let mut hub = Hub::default();
        let (tx, rx) = mpsc::channel();
        hub.handle(&mut ed, Request::Open(1));
        hub.handle(&mut ed, Request::Subscribe(1, tx));
        hub.notify(&ed);
        while rx.try_recv().is_ok() {}
        let heard = |rx: &mpsc::Receiver<String>| -> Vec<Value> {
            rx.try_iter().map(|l| serde_json::from_str::<Value>(&l).unwrap()).filter(|m| m["method"] == "toggled").collect()
        };
        ed.feed_str(":set list<CR>");
        hub.notify(&ed);
        let got = heard(&rx);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["params"]["changed"], json!(["list"]));
        hub.notify(&ed);
        assert!(heard(&rx).is_empty());
        assert_eq!(ask(&mut hub, &mut ed, 2, "toggle", json!({"name": "list", "on": false})), json!({"name": "list", "on": false}));
        hub.notify(&ed);
        let got = heard(&rx);
        assert_eq!(got[0]["params"]["changed"], json!(["list"]));
        assert!(got[0]["params"]["toggles"].as_array().unwrap().iter().any(|r| r["name"] == "list" && r["on"] == false));
        ed.feed_str("j");
        hub.notify(&ed);
        assert!(heard(&rx).is_empty());
    }

    /// Sessions as equals in the deep fog (#88): the first `join` brings it,
    /// the last `leave` clears it and alone gets the diff, and one that goes
    /// without leaving does not clear it.
    #[test]
    fn fog_peers() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("a\nb\nc");
        let mut hub = Hub::default();
        for c in [1, 2, 3] {
            hub.handle(&mut ed, Request::Open(c));
        }
        let (join, leave) = (json!({"join": true}), json!({"leave": true}));
        assert_eq!(ask(&mut hub, &mut ed, 1, "fog", join.clone()), json!({"deepfog": true, "members": 1, "brought": true}));
        ask(&mut hub, &mut ed, 1, "set_lines", json!({"start": 0, "end": 1, "lines": ["A"]}));
        // A second join only joins: the diff still starts at the first.
        assert_eq!(ask(&mut hub, &mut ed, 2, "fog", join.clone()), json!({"deepfog": true, "members": 2, "brought": false}));
        ask(&mut hub, &mut ed, 2, "set_lines", json!({"start": 2, "end": 3, "lines": ["C"]}));
        let list = ask(&mut hub, &mut ed, 3, "agents", json!({}));
        let fogs: Vec<Value> = list["agents"].as_array().unwrap().iter().map(|c| c["fog"].clone()).collect();
        assert_eq!(fogs, vec![json!(true), json!(true), json!(false)]);
        assert_eq!(ed.fog_peers.members.as_ref().map(|m| m.len()), Some(2));
        // A leave that is not the last does not clear; leaving twice is refused.
        assert_eq!(ask(&mut hub, &mut ed, 1, "fog", leave.clone()), json!({"last": false, "members": 1}));
        assert!(ed.set.deepfog);
        assert_eq!(ask(&mut hub, &mut ed, 1, "fog", leave.clone())["error"]["code"], 400);
        // The last leave clears it and gets what `clear` gives.
        let r = ask(&mut hub, &mut ed, 2, "fog", leave.clone());
        assert_eq!((r["last"].clone(), r["deepfog"].clone(), r["members"].clone()), (json!(true), json!(false), json!(0)));
        assert_eq!(r["files"].as_array().unwrap().len(), 1);
        let diff = r["diff"].as_str().unwrap();
        assert!(diff.contains("-a\n+A\n") && diff.contains("-c\n+C\n"), "{diff}");
        assert!(!ed.set.deepfog && ed.bufs[0].fog_base.is_none());
        // A join right after brings a new fog; the diff starts then.
        assert_eq!(ask(&mut hub, &mut ed, 3, "fog", join.clone())["brought"], true);
        ask(&mut hub, &mut ed, 3, "set_lines", json!({"start": 1, "end": 2, "lines": ["B"]}));
        // It goes without leaving: out of the fog, which stays.
        hub.handle(&mut ed, Request::Close(3));
        assert!(ed.set.deepfog);
        assert_eq!(ed.fog_peers.members.as_ref().map(|m| m.len()), Some(0));
        // The next session carries on with it, and its leave clears it.
        assert_eq!(ask(&mut hub, &mut ed, 1, "fog", join.clone()), json!({"deepfog": true, "members": 1, "brought": false}));
        let r = ask(&mut hub, &mut ed, 1, "fog", leave.clone());
        assert_eq!((r["last"].clone(), r["deepfog"].clone()), (json!(true), json!(false)));
        let diff = r["diff"].as_str().unwrap();
        assert!(diff.contains("-b\n+B\n") && !diff.contains("+A"), "{diff}");
    }

    /// A fog brought by `:set deepfog` (or `enter`) is cleared by whoever
    /// brought it: the last `leave` says it was the last, and the fog stays.
    #[test]
    fn fog_peers_in_a_fog_set_by_hand() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("a\nb");
        let mut hub = Hub::default();
        hub.handle(&mut ed, Request::Open(1));
        ed.run_ex("set deepfog");
        assert_eq!(ask(&mut hub, &mut ed, 1, "fog", json!({"join": true}))["brought"], false);
        ask(&mut hub, &mut ed, 1, "set_lines", json!({"start": 0, "end": 1, "lines": ["A"]}));
        let r = ask(&mut hub, &mut ed, 1, "fog", json!({"leave": true}));
        assert_eq!((r["last"].clone(), r["deepfog"].clone(), r["diff"].clone()), (json!(true), json!(true), Value::Null));
        assert_eq!(r["files"].as_array().unwrap().len(), 1);
        assert!(ed.set.deepfog && ed.bufs[0].fog_base.is_some());
        // The person clears it; nobody is in the fog any more.
        ed.run_ex("set nodeepfog");
        assert!(!ed.set.deepfog && ed.fog_peers.members.is_none());
        let r = ask(&mut hub, &mut ed, 1, "fog", json!({"enter": true}));
        assert_eq!(r["deepfog"], true);
        ask(&mut hub, &mut ed, 1, "fog", json!({"join": true}));
        assert_eq!(ask(&mut hub, &mut ed, 1, "fog", json!({"leave": true}))["deepfog"], true);
    }

    /// A note (#256): any connection's one line in `agents`, made one line,
    /// cleared by an empty one, gone with the connection.
    #[test]
    fn note() {
        let mut ed = Editor::new();
        let mut hub = Hub::default();
        hub.handle(&mut ed, Request::Open(1));
        hub.handle(&mut ed, Request::Open(2));
        let (tx, rx) = mpsc::channel();
        hub.handle(&mut ed, Request::Subscribe(2, tx));
        ask(&mut hub, &mut ed, 1, "hello", json!({"name": "kiri hub", "role": "viewer"}));
        hub.notify(&ed);
        while rx.try_recv().is_ok() {}
        assert_eq!(ask(&mut hub, &mut ed, 1, "note", json!({"text": " 書く ▸\n下書き\t "})), json!({}));
        hub.notify(&ed);
        let heard: Value = serde_json::from_str(&rx.try_recv().expect("agents_changed")).unwrap();
        assert_eq!(heard["method"], "agents_changed");
        let note = |hub: &mut Hub, ed: &mut Editor| {
            let list = ask(hub, ed, 2, "agents", json!({}));
            list["agents"].as_array().unwrap().iter().find(|a| a["connection"] == 1).map(|a| a["note"].clone())
        };
        assert_eq!(note(&mut hub, &mut ed), Some(json!("書く ▸ 下書き")));
        // The same note again tells nothing.
        ask(&mut hub, &mut ed, 1, "note", json!({"text": "書く ▸ 下書き"}));
        hub.notify(&ed);
        assert!(rx.try_recv().is_err());
        assert_eq!(ask(&mut hub, &mut ed, 1, "note", json!({"text": 3}))["error"]["code"], 400);
        assert_eq!(ask(&mut hub, &mut ed, 1, "note", json!({"text": "x".repeat(201)}))["error"]["code"], 400);
        assert_eq!(note(&mut hub, &mut ed), Some(json!("書く ▸ 下書き")), "a refused note changes nothing");
        ask(&mut hub, &mut ed, 1, "note", json!({"text": " "}));
        assert_eq!(note(&mut hub, &mut ed), Some(Value::Null));
        ask(&mut hub, &mut ed, 1, "note", json!({"text": "x"}));
        hub.handle(&mut ed, Request::Close(1));
        assert_eq!(note(&mut hub, &mut ed), None);
    }

    /// A lookout (#102): not counted, reads and subscribes, every write is
    /// refused by the hub, and its report is one list that a new report
    /// replaces and that goes with it.
    #[test]
    fn lookout() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("a\nb");
        let mut hub = Hub::default();
        hub.handle(&mut ed, Request::Open(1));
        hub.handle(&mut ed, Request::Open(2));
        let (tx, rx) = mpsc::channel();
        hub.handle(&mut ed, Request::Subscribe(2, tx));
        ask(&mut hub, &mut ed, 1, "hello", json!({"name": "check", "role": "lookout"}));
        assert_eq!(ed.agents, 1, "a lookout is not an agent");
        for (m, p) in [
            ("set_lines", json!({"start": 0, "end": 1, "lines": ["A"]})),
            ("edit", json!({"start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 1}, "text": "A"})),
            ("edits", json!({"edits": []})),
            ("insert", json!({"at": {"line": 0, "col": 0}, "text": "A"})),
            ("keys", json!({"keys": "dd"})),
            ("ex", json!({"cmd": "%d"})),
            ("save", json!({})),
            ("open", json!({"path": "/tmp/kiri-lookout-x.txt"})),
            ("set_cursor", json!({"at": {"line": 1, "col": 0}})),
            ("undo", json!({})),
            ("redo", json!({})),
            ("fog", json!({"enter": true})),
            ("fog", json!({"join": true})),
            ("toggle", json!({"name": "number"})),
            ("quit", json!({"force": true})),
        ] {
            assert_eq!(ask(&mut hub, &mut ed, 1, m, p)["error"]["code"], 403, "{m}");
        }
        assert_eq!(ed.buf().contents(), "a\nb\n");
        assert!(!ed.quit && !ed.set.deepfog);
        // What reads is answered; it cannot become an agent.
        assert_eq!(ask(&mut hub, &mut ed, 1, "get_text", json!({}))["text"], "a\nb");
        assert!(ask(&mut hub, &mut ed, 1, "subscribe", json!({}))["buffers"].is_array());
        assert_eq!(ask(&mut hub, &mut ed, 1, "fog", json!({}))["deepfog"], false);
        assert_eq!(ask(&mut hub, &mut ed, 1, "hello", json!({"role": "agent"}))["error"]["code"], 400);
        // Only a lookout reports; bad items are refused whole.
        let items = json!([{"path": "src/a.rs", "line": 3, "col": 5, "severity": "error", "text": "E0308: mismatched types"},
                           {"text": "the build failed"}]);
        assert_eq!(ask(&mut hub, &mut ed, 2, "report", json!({"items": items}))["error"]["code"], 400);
        assert_eq!(ask(&mut hub, &mut ed, 1, "report", json!({"items": [{"text": "x", "severity": "bad"}]}))["error"]["code"], 400);
        assert_eq!(ask(&mut hub, &mut ed, 1, "report", json!({"items": [{"text": "x", "line": 0}]}))["error"]["code"], 400);
        hub.notify(&ed);
        while rx.try_recv().is_ok() {}
        assert_eq!(ask(&mut hub, &mut ed, 1, "report", json!({"items": items})), json!({"items": 2}));
        hub.notify(&ed);
        let heard: Value = serde_json::from_str(&rx.try_recv().expect("agents_changed")).unwrap();
        assert_eq!(heard["method"], "agents_changed");
        let list = ask(&mut hub, &mut ed, 2, "agents", json!({}));
        let g = &list["agents"][0];
        assert_eq!((g["role"].clone(), g["name"].clone()), (json!("lookout"), json!("check")));
        assert_eq!(g["report"][0], json!({"path": "src/a.rs", "line": 3, "col": 5, "severity": "error", "text": "E0308: mismatched types"}));
        assert_eq!(g["report"][1], json!({"path": null, "line": null, "col": null, "severity": "error", "text": "the build failed"}));
        assert!(list["agents"][1].get("report").is_none(), "only lookouts report");
        // The same report again says nothing; an empty one replaces it.
        ask(&mut hub, &mut ed, 1, "report", json!({"items": items}));
        hub.notify(&ed);
        assert!(rx.try_recv().is_err());
        ask(&mut hub, &mut ed, 1, "report", json!({"items": []}));
        assert_eq!(ask(&mut hub, &mut ed, 2, "agents", json!({}))["agents"][0]["report"], json!([]));
        // It goes, and its report with it.
        hub.handle(&mut ed, Request::Close(1));
        assert_eq!(ask(&mut hub, &mut ed, 2, "agents", json!({}))["agents"].as_array().unwrap().len(), 1);
        assert_eq!(ed.agents, 1);
    }

    /// A resident (#157): a person at a screen of their own (the hub's
    /// editor, #146). Listed with its role, not counted as an agent, and
    /// writes as an agent does; a lookout cannot become one.
    #[test]
    fn resident() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("a\nb");
        let mut hub = Hub::default();
        hub.handle(&mut ed, Request::Open(1));
        hub.handle(&mut ed, Request::Open(2));
        assert_eq!(ed.agents, 2);
        assert_eq!(ask(&mut hub, &mut ed, 1, "hello", json!({"name": "hana", "role": "resident"}))["connection"], 1);
        assert_eq!(ed.agents, 1, "a resident is not an agent");
        ask(&mut hub, &mut ed, 1, "edits", json!({"edits": [{"start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 1}, "text": "A"}]}));
        assert_eq!(ed.buf().contents(), "A\nb\n");
        assert_eq!(ask(&mut hub, &mut ed, 1, "undo", json!({}))["moved"], true);
        assert_eq!(ed.buf().contents(), "a\nb\n");
        let list = ask(&mut hub, &mut ed, 2, "agents", json!({}));
        let r = &list["agents"][0];
        assert_eq!((r["role"].clone(), r["name"].clone()), (json!("resident"), json!("hana")));
        assert!(r.get("report").is_none());
        assert_eq!(list["agents"][1]["role"], "agent");
        // Back to an agent, and a lookout stays a lookout.
        ask(&mut hub, &mut ed, 1, "hello", json!({"role": "agent"}));
        assert_eq!(ed.agents, 2);
        // `ghost`, the name of before #188, is still a lookout.
        ask(&mut hub, &mut ed, 2, "hello", json!({"role": "ghost"}));
        assert_eq!(ask(&mut hub, &mut ed, 1, "agents", json!({}))["agents"][1]["role"], "lookout");
        assert_eq!(ask(&mut hub, &mut ed, 2, "hello", json!({"role": "resident"}))["error"]["code"], 400);
    }

    /// An agent's state from its hooks (#104, #167): one per session,
    /// replaced and never stacked; one row with the bridge that said the
    /// same `agent_pid`; the count of those waiting for the person; gone at
    /// `ended`, and with its process. `claude_pid` of before is Claude Code's.
    #[test]
    fn agent_states() {
        let mut ed = Editor::new();
        let mut hub = Hub::default();
        let me = std::process::id();
        let (tx, rx) = mpsc::channel();
        hub.handle(&mut ed, Request::Open(1));
        hub.handle(&mut ed, Request::Subscribe(1, tx));
        ask(&mut hub, &mut ed, 1, "hello", json!({"name": "watch", "role": "viewer"}));
        // The hooks' connection: not an agent once it has said a state.
        hub.handle(&mut ed, Request::Open(9));
        let state = |hub: &mut Hub, ed: &mut Editor, pid: u32, s: &str| {
            ask(hub, ed, 9, "agent_state", json!({"agent_pid": pid, "agent": "agy", "session_id": "s1", "state": s, "cwd": "/w", "cell": "c1"}))
        };
        let heard = |hub: &mut Hub, ed: &Editor| {
            hub.notify(ed);
            let mut n = 0;
            while let Ok(m) = rx.try_recv() {
                n += usize::from(m.contains("agents_changed"));
            }
            n > 0
        };
        let agents = |hub: &mut Hub, ed: &mut Editor| -> Vec<Value> {
            let list = ask(hub, ed, 1, "agents", json!({}));
            list["agents"].as_array().unwrap().iter().filter(|a| a["role"] == "agent").cloned().collect()
        };
        heard(&mut hub, &ed);
        // SessionStart: waiting for a prompt, before the bridge connects.
        // 'claudelog' is off: no log to write (#113).
        assert_eq!(state(&mut hub, &mut ed, me, "reply"), json!({"log": null}));
        assert_eq!((ed.agents, ed.waiting), (1, 1));
        assert!(heard(&mut hub, &ed));
        let rows = agents(&mut hub, &mut ed);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!((r["connection"].clone(), r["idle_s"].clone()), (Value::Null, Value::Null));
        assert_eq!((r["agent_pid"].clone(), r["agent"].clone(), r["state"].clone(), r["session_id"].clone()), (json!(me), json!("agy"), json!("reply"), json!("s1")));
        assert_eq!((r["cwd"].clone(), r["cell"].clone()), (json!("/w"), json!("c1")));
        assert!(r.get("claude_pid").is_none());
        // Its bridge connects and says the same agent_pid: one row.
        hub.handle(&mut ed, Request::Open(2));
        ask(&mut hub, &mut ed, 2, "hello", json!({"name": "worker", "agent_pid": me, "agent": "agy"}));
        assert_eq!((ed.agents, ed.waiting), (1, 1));
        let rows = agents(&mut hub, &mut ed);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0]["name"].clone(), rows[0]["state"].clone(), rows[0]["cell"].clone(), rows[0]["agent"].clone()), (json!("worker"), json!("reply"), json!("c1"), json!("agy")));
        assert!(rows[0]["idle_s"].is_number() && rows[0]["state_s"].is_number());
        assert_eq!(rows[0]["place"], Value::Null);
        // A bridge in a panel of the hub's desk says so (#192).
        hub.handle(&mut ed, Request::Open(3));
        ask(&mut hub, &mut ed, 3, "hello", json!({"name": "desk-2", "cell": "2", "place": "desk"}));
        let rows = agents(&mut hub, &mut ed);
        let desk = rows.iter().find(|r| r["name"] == "desk-2").unwrap();
        assert_eq!((desk["cell"].clone(), desk["place"].clone()), (json!("2"), json!("desk")));
        hub.handle(&mut ed, Request::Close(3));
        // A prompt: at work. The same state again (PostToolUse) tells nobody.
        heard(&mut hub, &ed);
        state(&mut hub, &mut ed, me, "working");
        assert_eq!((ed.agents, ed.waiting), (1, 0));
        assert!(heard(&mut hub, &ed));
        state(&mut hub, &mut ed, me, "working");
        assert!(!heard(&mut hub, &ed));
        // Asking to use a tool: waiting again. Only the state now is kept.
        state(&mut hub, &mut ed, me, "permission");
        assert_eq!(ed.waiting, 1);
        assert_eq!(agents(&mut hub, &mut ed)[0]["state"], "permission");
        assert_eq!(hub.sessions.len(), 1);
        // What is not a state, or not a pid, is refused.
        assert_eq!(state(&mut hub, &mut ed, me, "thinking")["error"]["code"], 400);
        assert_eq!(state(&mut hub, &mut ed, 0, "working")["error"]["code"], 400);
        // SessionEnd: forgotten; the bridge's row stays, with no state.
        heard(&mut hub, &ed);
        state(&mut hub, &mut ed, me, "ended");
        assert_eq!((ed.agents, ed.waiting), (1, 0));
        assert!(heard(&mut hub, &ed));
        let rows = agents(&mut hub, &mut ed);
        assert_eq!((rows.len(), rows[0]["state"].clone()), (1, Value::Null));
        // A `claude` that is gone without SessionEnd goes when `agents` is asked.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        hub.sessions.insert(dead, Session { state: "permission", agent: None, session_id: None, transcript: None, cwd: None, cell: None, place: None, changed: Instant::now() });
        assert_eq!(agents(&mut hub, &mut ed).len(), 1);
        assert!(hub.sessions.is_empty());
        assert!(heard(&mut hub, &ed));
        // A hook and a bridge of before (`claude_pid`): Claude Code, one row.
        ask(&mut hub, &mut ed, 9, "agent_state", json!({"claude_pid": me, "session_id": "s2", "state": "working"}));
        ask(&mut hub, &mut ed, 2, "hello", json!({"name": "old", "claude_pid": me}));
        let rows = agents(&mut hub, &mut ed);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0]["agent_pid"].clone(), rows[0]["agent"].clone(), rows[0]["state"].clone()), (json!(me), json!("claude"), json!("working")));
    }

    /// The Claude Code logs (#113): where they go, in the answer of
    /// `agent_state` ('claudelog' on, the grid's time for a session in a
    /// cell), and a log the hook wrote is read again when it is open with no
    /// changes, a window at its last line staying at the last line.
    #[test]
    fn claude_logs() {
        let dir = std::env::temp_dir().join(format!("kiri-claudelog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("cell-1.md");
        std::fs::write(&log, "# a\nb\n").unwrap();
        let mut ed = Editor::new();
        ed.resize(30, 12);
        let mut hub = Hub::default();
        hub.handle(&mut ed, Request::Open(9));
        let me = std::process::id();
        let state = |hub: &mut Hub, ed: &mut Editor, more: Value| {
            let mut p = json!({"agent_pid": me, "agent": "claude", "session_id": "s1", "state": "reply", "cell": "1"});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            ask(hub, ed, 9, "agent_state", p)
        };
        assert_eq!(state(&mut hub, &mut ed, json!({})), json!({"log": null}));
        ed.run_ex("set claudelog");
        let r = state(&mut hub, &mut ed, json!({}));
        let want = std::env::current_dir().unwrap().join(".kiri/claude");
        assert_eq!(r["log"]["dir"], json!(want.display().to_string()));
        assert_eq!(r["log"]["grid"], Value::Null, "no grid open");
        #[cfg(feature = "ghostty")]
        {
            ed.ghostty.grid.table = Some(crate::builtin::grid::Table { layout: crate::builtin::grid::parse("kc").unwrap(), ids: Vec::new(), agents: vec!["claude".into()], cmds: Default::default(), last: None, opened: 1764051000, sessions: Default::default(), record: None });
            assert_eq!(state(&mut hub, &mut ed, json!({}))["log"]["grid"], 1764051000);
            assert_eq!(state(&mut hub, &mut ed, json!({"cell": null}))["log"]["grid"], Value::Null, "not in a cell");
            // The conversation of the cell is recorded for the grid made again; one ended is not.
            let record = dir.join("grid.json");
            ed.ghostty.grid.table.as_mut().unwrap().record = Some(record.clone());
            state(&mut hub, &mut ed, json!({"session_id": "s2", "transcript": "/c/s2.jsonl"}));
            let r = &crate::builtin::grid::read_record(&record)["1"];
            assert_eq!((r.session.as_str(), r.transcript.as_deref()), ("s2", Some("/c/s2.jsonl")));
            assert_eq!(hub.list(&ed).last().unwrap()["transcript"], "/c/s2.jsonl");
            // A panel of the hub's desk of the same name is not that cell (#192).
            state(&mut hub, &mut ed, json!({"session_id": "s3", "place": "desk"}));
            assert_eq!(crate::builtin::grid::read_record(&record)["1"].session, "s2");
            assert_eq!(hub.list(&ed).last().unwrap()["place"], "desk");
            state(&mut hub, &mut ed, json!({"state": "ended", "place": "desk"}));
            assert_eq!(crate::builtin::grid::read_record(&record)["1"].session, "s2");
            state(&mut hub, &mut ed, json!({"session_id": "s2"}));
            state(&mut hub, &mut ed, json!({"state": "ended"}));
            assert!(!record.exists(), "its conversation ended");
        }
        // Open in two windows: one at the last line, one above it.
        ed.run_ex(&format!("e {}", log.display()));
        ed.run_ex("split");
        ed.feed_str("G");
        let other = ed.wins.iter().find(|w| w.id != ed.win).unwrap().id;
        std::fs::write(&log, "# a\nb\nc\nd\n").unwrap();
        state(&mut hub, &mut ed, json!({"log": log.display().to_string()}));
        assert_eq!(ed.buf().contents(), "# a\nb\nc\nd\n");
        assert!(!ed.buf().modified());
        assert_eq!(ed.buf().cursor.line, 3, "at the last line: follows");
        assert_eq!(ed.win_state(other).1.cursor.line, 0, "above it: stays");
        // One undo step.
        ed.feed_str("u");
        assert_eq!(ed.buf().contents(), "# a\nb\n");
        ed.feed_str("<C-r>");
        // With changes, it is not read again.
        ed.feed_str("ggx");
        std::fs::write(&log, "# a\nb\nc\nd\ne\n").unwrap();
        state(&mut hub, &mut ed, json!({"log": log.display().to_string()}));
        assert_eq!(ed.buf().contents(), " a\nb\nc\nd\n");
        // A file that is not open is not opened.
        let n = ed.bufs.len();
        state(&mut hub, &mut ed, json!({"log": dir.join("cell-2.md").display().to_string()}));
        assert_eq!(ed.bufs.len(), n);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
