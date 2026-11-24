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

/// Listen on `path` (replacing a stale socket file). Requests are passed to
/// `tx` wrapped by `wrap`, so the owner can mix them with other events.
pub fn spawn_listener<T: Send + 'static>(
    path: PathBuf,
    tx: Sender<T>,
    wrap: fn(Request) -> T,
) -> io::Result<()> {
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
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
                    let is_sub = line.contains("\"subscribe\"");
                    if tx.send(wrap(Request::Rpc(conn, line, otx.clone()))).is_err() {
                        break;
                    }
                    if is_sub && tx.send(wrap(Request::Subscribe(conn, otx.clone()))).is_err() {
                        break;
                    }
                }
                let _ = tx.send(wrap(Request::Close(conn)));
            });
        }
    });
    Ok(())
}

/// One connection as it is now (#81). Nothing of its past is kept: when
/// it goes, it is forgotten (#49).
pub struct Conn {
    /// From `hello`; none if it never said one.
    pub name: Option<String>,
    /// `agent`, or `viewer` (a window that only looks: not counted).
    pub viewer: bool,
    /// When it came (seconds since the epoch).
    pub since: u64,
    /// Its last request.
    pub last: Instant,
    /// The file its last request with a `path` was about.
    pub file: Option<String>,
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
    /// The list changed since `agents_changed` was last sent: someone came
    /// or went, said `hello`, or moved to another file (not the time of a
    /// request alone, or every request would send one).
    conns_changed: bool,
    /// The fog and its members when `agents_changed` was last sent: the
    /// person may clear it, which takes everyone out.
    last_fog: (bool, usize),
}

impl Hub {
    pub fn handle(&mut self, ed: &mut Editor, req: Request) {
        match req {
            Request::Rpc(conn, line, reply) => {
                if let Some(resp) = self.request(ed, conn, &line) {
                    let _ = reply.send(resp);
                }
            }
            Request::Subscribe(conn, s) => self.subscribers.push((conn, s)),
            Request::Open(conn) => {
                let since = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                self.conns.insert(conn, Conn { name: None, viewer: false, since, last: Instant::now(), file: None });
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
        ed.agents = self.conns.values().filter(|c| !c.viewer).count();
    }

    /// `hello`, `agents` and `fog` with `join` / `leave` (#88) are about the
    /// connections, which only the hub knows; the rest goes to `rpc`,
    /// noting the file a request is about.
    fn request(&mut self, ed: &mut Editor, conn: usize, line: &str) -> Option<String> {
        let Ok(req) = serde_json::from_str::<Value>(line) else { return rpc::handle_line(ed, line) };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(json!({}));
        let id = req.get("id").cloned();
        if let Some(c) = self.conns.get_mut(&conn) {
            c.last = Instant::now();
            if let Some(p) = params.get("path").and_then(Value::as_str) {
                if c.file.as_deref() != Some(p) {
                    c.file = Some(p.to_string());
                    self.conns_changed = true;
                }
            }
        }
        let res = match method {
            "hello" => {
                let role = params.get("role").and_then(Value::as_str).unwrap_or("agent");
                if role != "agent" && role != "viewer" {
                    Err(format!("role is agent or viewer, not {role}"))
                } else {
                    if let Some(c) = self.conns.get_mut(&conn) {
                        c.name = params.get("name").and_then(Value::as_str).map(str::to_string);
                        c.viewer = role == "viewer";
                    }
                    self.conns_changed = true;
                    Ok(json!({"connection": conn}))
                }
            }
            "agents" => Ok(json!({"agents": self.list(ed)})),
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

    /// The connections now: agents and viewers, with how long each has
    /// been quiet and whether it is in the deep fog.
    pub fn list(&self, ed: &Editor) -> Vec<Value> {
        self.conns
            .iter()
            .map(|(n, c)| {
                json!({"connection": n, "name": c.name, "role": if c.viewer { "viewer" } else { "agent" }, "since": c.since,
                       "idle_s": (c.last.elapsed().as_secs_f64() * 10.0).round() / 10.0, "file": c.file, "fog": ed.in_fog(*n)})
            })
            .collect()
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
        /// come whenever someone comes or goes).
        fn recv_no_agents(&mut self) -> Value {
            loop {
                let m = self.recv();
                if m["method"] != "agents_changed" {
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
}
