//! kiri-hub: open the hub's window, starting the hub if it is not running
//! (#182). It is installed with kiri (`cargo install --path .`); the hub
//! itself, an Elixir project, stays in the checkout it was built from: its
//! `hub/`, or `KIRI_HUB_HOME`.
//!
//! Under a kiri (KIRI_SOCKET, which kiri gives to what it starts: `:GhosttyRun
//! kiri-hub`, `:!kiri-hub --background`), the hub is that kiri's own: its
//! tools' socket is `$TMPDIR/kiri/hub-<hash of the kiri's socket>.sock`, its
//! port one the system chooses (`KIRI_HUB_PORT=0`), and it ends when that kiri
//! ends (`KIRI_HUB_ONCE`): two kiri, two hubs. (A hub started outside any
//! kiri follows them all, #153: its `/all`.) Without KIRI_SOCKET, the hub of the default socket and port
//! (`$TMPDIR/kiri/hub.sock`, 4000), as `mix phx.server` in `hub/` starts it.
//!
//! `kiri-hub DIR` (#195) opens a project in the hub of every kiri (started if
//! need be): the kiri working in DIR, or one the hub starts there on a
//! pseudo-terminal, in its desk (the tools' socket's `project`). Under a kiri,
//! `kiri-hub` (`:Hub`) opens that kiri's desk in the hub of every kiri when
//! that hub runs and follows it (`desk`), and starts the kiri's own hub only
//! when not. The hub of every kiri in the foreground runs in a process group
//! of its own: Ctrl-C asks it to `quit`, which it refuses while a kiri it
//! started has unsaved buffers; a second Ctrl-C stops it anyway.
//!
//! When that hub answers on its socket, its window opens at once: the URL,
//! with the key of the person at this machine, comes from the socket's `url`
//! (the key is written in no file). Else the hub starts, in the foreground
//! (its log in this terminal: in a Ghostty split, which closes with kiri) or
//! with `--background` (in a session of its own, its log next to its socket),
//! and the window opens once it answers: with `open` (macOS) or `xdg-open`, or
//! `KIRI_HUB_OPENER`; not with `--no-open`, nor over ssh (the URL is printed).
//!
//! `kiri-hub --stop` asks the hub `kiri-hub` would open (under a kiri, that
//! kiri's own hub when it runs, else the hub of every kiri) to `quit`, and
//! waits until it no longer answers. The hub refuses while a kiri it started
//! has unsaved buffers, and says which: `--stop --force` stops it anyway.
//!
//! `kiri-hub pty` runs a command on a pseudo-terminal for the hub's terminal
//! panels (the desk's windows, #192): the hub has no pty of its own, so it
//! starts this as a port (`KiriHub.Term`, `KIRI_HUB_PTY` names this binary).
//!
//! `kiri-hub pair` (#250) goes between a project's kiri in Ghostty and its
//! Chrome window (the one with the hub's tab of that project), both ways: one
//! key of macOS's Shortcuts runs it (`mod pair`). `kiri-hub pair --all`: the
//! page of every kiri (`/all`) of the hub of every kiri in Chrome, its tab
//! if one shows it. From that page in front, `kiri-hub pair` goes to the
//! kiri of the task manager's current step's project (#251, the hub's
//! `here`): choose a task there, then the key.
//!
//! `kiri-hub draw` (#261): the kiri of the window in front, found as `pair`
//! finds it, runs `:Draw` (RPC `ex`): its 'drawprg', from the person's
//! kirirc, on its `.kiri/sketch/`.
//!
//! Only std and serde_json (a dependency of kiri's already): nothing of kiri
//! itself, whose binary does not change.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: kiri-hub [--background] [--no-open] [DIR]\n       \
kiri-hub --stop [--force]\n       \
kiri-hub pty [--cols N] [--rows N] -- COMMAND [ARG...]\n       \
kiri-hub pair [--all]\n       \
kiri-hub draw\n\
Open the kiri hub's window, starting the hub if it is not running.\n  \
DIR           a project: its kiri (started in the hub if none works there) in its desk\n  \
--background  start the hub in a session of its own, its log in a file\n  \
--no-open     print the URL only\n  \
--stop        stop the hub (not while a kiri it started has unsaved buffers)\n  \
--force       with --stop: stop it anyway, what is unsaved lost\n\
pty: run COMMAND on a pseudo-terminal for the hub, framed on stdin and stdout\n\
pair: between the kiri in Ghostty and the project's Chrome window (its hub tab), both ways;\n  \
--all         the page of every kiri in Chrome (its tab if one shows it)\n\
draw: the kiri of the window in front runs :Draw (its 'drawprg' on .kiri/sketch/)";

/// The first start compiles the hub.
const WAIT: Duration = Duration::from_secs(300);

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Where the hub is: `KIRI_HUB_HOME`, else `hub/` of the checkout this was
/// built from.
fn hub_home() -> PathBuf {
    env("KIRI_HUB_HOME").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("hub"), PathBuf::from)
}

/// FNV-1a, 64 bits.
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn sockets_dir() -> PathBuf {
    Path::new(&env("TMPDIR").unwrap_or_else(|| "/tmp".into())).join("kiri")
}

/// The tools' socket of the hub of every kiri (#153): `KIRI_HUB_SOCKET`, else
/// `$TMPDIR/kiri/hub.sock`.
fn root_socket() -> PathBuf {
    env("KIRI_HUB_SOCKET").map_or_else(|| sockets_dir().join("hub.sock"), PathBuf::from)
}

/// The tools' socket of the hub of the kiri at `kiri` (#182): `KIRI_HUB_SOCKET`,
/// else named for the kiri's socket.
fn own_socket(kiri: &str) -> PathBuf {
    env("KIRI_HUB_SOCKET").map_or_else(
        || {
            let real = std::fs::canonicalize(kiri).unwrap_or_else(|_| PathBuf::from(kiri));
            sockets_dir().join(format!("hub-{:016x}.sock", fnv(&real.to_string_lossy())))
        },
        PathBuf::from,
    )
}

/// A request to the hub on `path`: its result, or its error's message; None
/// when no hub answers there.
fn ask(path: &Path, method: &str, params: serde_json::Value, wait: Duration) -> Option<Result<serde_json::Value, String>> {
    let mut s = UnixStream::connect(path).ok()?;
    s.set_read_timeout(Some(wait)).ok()?;
    let req = serde_json::json!({"id": 1, "method": method, "params": params});
    s.write_all(format!("{req}\n").as_bytes()).ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    let v: serde_json::Value = serde_json::from_str(&line).ok()?;
    Some(match v.get("error") {
        Some(e) => Err(e["message"].as_str().unwrap_or("refused").to_string()),
        None => Ok(v["result"].clone()),
    })
}

/// The window's URL from the hub on `path` (`page` `/all`: the page of
/// every kiri), or None when none answers.
fn ask_url(path: &Path, page: Option<&str>) -> Option<String> {
    let params = page.map_or_else(|| serde_json::json!({}), |p| serde_json::json!({"page": p}));
    ask(path, "url", params, Duration::from_secs(3))?.ok()?["url"].as_str().map(String::from)
}

/// Which hub: one kiri's (#182), or the hub of every kiri (#153), maybe with
/// a project's directory to open in it (#195).
enum Hub {
    Own,
    Root(Option<PathBuf>),
}

/// What to open in the hub on `path`: the project's desk (its kiri started
/// there if none works in it), the page of every kiri, or the window.
fn target(path: &Path, hub: &Hub) -> Result<String, String> {
    match hub {
        Hub::Root(Some(dir)) => match ask(path, "project", serde_json::json!({"dir": dir}), Duration::from_secs(60)) {
            Some(Ok(r)) => r["url"].as_str().map(String::from).ok_or_else(|| "no URL".into()),
            Some(Err(m)) => Err(m),
            None => Err("the hub did not answer".into()),
        },
        Hub::Root(None) => ask_url(path, Some("/all")).ok_or_else(|| "the hub did not answer".into()),
        Hub::Own => ask_url(path, None).ok_or_else(|| "the hub did not answer".into()),
    }
}

fn show(url: &str, opening: bool) {
    println!("kiri hub: the window is at {url}");
    if !opening {
        return;
    }
    let opener = env("KIRI_HUB_OPENER").unwrap_or_else(|| if cfg!(target_os = "macos") { "open" } else { "xdg-open" }.into());
    let mut words = opener.split_whitespace();
    let Some(prg) = words.next() else { return };
    if let Err(e) = Command::new(prg).args(words).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        eprintln!("kiri-hub: {opener}: {e}");
    }
}

/// Wait for the hub on `path` to answer while `hub` runs: whether it did.
fn wait_hub(path: &Path, hub: &mut Child) -> bool {
    let start = Instant::now();
    while start.elapsed() < WAIT {
        if !matches!(hub.try_wait(), Ok(None)) {
            return false;
        }
        if ask_url(path, None).is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

/// The signal that came last (0: none), for the hub of every kiri in the
/// foreground: Ctrl-C asks it to `quit`, which it refuses while a kiri it
/// started has unsaved buffers (#195).
static SIGNAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

extern "C" fn on_signal(sig: i32) {
    SIGNAL.store(sig, std::sync::atomic::Ordering::SeqCst);
}

const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

/// The hub of every kiri in the foreground, till it ends: Ctrl-C asks it to
/// quit (refused while a kiri it started has unsaved buffers, which it
/// says); a second Ctrl-C within 5 seconds, or the terminal closing, stops
/// it anyway. It runs in a process group of its own, so that Ctrl-C comes
/// only here (to the BEAM it is the break menu).
fn watch_root(path: &Path, child: &mut Child) -> ExitCode {
    let mut asked: Option<Instant> = None;
    let mut forced: Option<Instant> = None;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return ExitCode::from(s.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(0)),
            Ok(None) => {}
            Err(_) => return ExitCode::FAILURE,
        }
        let sig = SIGNAL.swap(0, std::sync::atomic::Ordering::SeqCst);
        if sig == SIGINT && asked.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            match ask(path, "quit", serde_json::json!({}), Duration::from_secs(5)) {
                Some(Err(m)) => {
                    eprintln!("\nkiri-hub: {m}\nkiri-hub: Ctrl-C again within 5 seconds stops it anyway");
                    asked = Some(Instant::now());
                }
                Some(Ok(_)) => {}
                None => forced = forced.or(Some(Instant::now() - Duration::from_secs(3))),
            }
        } else if sig != 0 {
            let _ = ask(path, "quit", serde_json::json!({"force": true}), Duration::from_secs(3));
            forced = forced.or(Some(Instant::now()));
        }
        // A hub that does not stop when told is stopped.
        if forced.is_some_and(|t| t.elapsed() >= Duration::from_secs(3)) {
            let _ = child.kill();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn on_path(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

extern "C" {
    fn setsid() -> i32;
    fn setpgid(pid: i32, pgid: i32) -> i32;
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("pty") {
        return pty::main(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("pair") {
        return pair::main(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("draw") {
        return pair::draw_main(&args[1..]);
    }
    let (mut background, mut opening, mut dir) = (false, env("SSH_CONNECTION").is_none(), None);
    let (mut stopping, mut force) = (false, false);
    for a in args {
        match a.as_str() {
            "--background" => background = true,
            "--no-open" => opening = false,
            "--stop" => stopping = true,
            "--force" => force = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            d if !d.starts_with('-') && dir.is_none() => dir = Some(PathBuf::from(d)),
            _ => {
                eprintln!("kiri-hub: unknown argument {a}\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    if stopping || force {
        if !stopping || background || dir.is_some() {
            eprintln!("kiri-hub: --stop takes --force only\n{USAGE}");
            return ExitCode::from(2);
        }
        return stop(force);
    }
    let fail = |m: String| {
        eprintln!("kiri-hub: {m}");
        ExitCode::FAILURE
    };

    // A project (#195): the hub of every kiri, and the directory's kiri in it.
    if let Some(d) = dir {
        return match std::fs::canonicalize(&d) {
            Ok(d) if d.is_dir() => run(&root_socket(), Hub::Root(Some(d)), background, opening),
            _ => fail(format!("{} is not a directory", d.display())),
        };
    }
    match env("KIRI_SOCKET") {
        // Under a kiri (`:Hub`): its desk in the hub of every kiri, when that
        // one runs and follows it (#195); else the kiri's own hub (#182).
        Some(kiri) => {
            if env("KIRI_HUB_SOCKET").is_none() {
                let desk = ask(&root_socket(), "desk", serde_json::json!({"socket": kiri}), Duration::from_secs(5));
                if let Some(Ok(r)) = desk {
                    if let Some(url) = r["url"].as_str() {
                        show(url, opening);
                        return ExitCode::SUCCESS;
                    }
                }
            }
            run(&own_socket(&kiri), Hub::Own, background, opening)
        }
        None => run(&root_socket(), Hub::Root(None), background, opening),
    }
}

/// Whether a hub answers on `path`.
fn answers(path: &Path) -> bool {
    UnixStream::connect(path).is_ok()
}

/// `--stop`: the hub `kiri-hub` would open (under a kiri, its own hub when
/// that runs, else the hub of every kiri) asked to `quit`, then waited for
/// until it no longer answers. Refused while a kiri the hub started has
/// unsaved buffers, unless `force`.
fn stop(force: bool) -> ExitCode {
    let path = match env("KIRI_SOCKET") {
        Some(kiri) if answers(&own_socket(&kiri)) => own_socket(&kiri),
        _ => root_socket(),
    };
    match ask(&path, "quit", serde_json::json!({"force": force}), Duration::from_secs(20)) {
        None => {
            println!("kiri-hub: no hub runs ({} does not answer)", path.display());
            ExitCode::SUCCESS
        }
        Some(Err(m)) => {
            eprintln!("kiri-hub: the hub did not stop: {m}\nkiri-hub: --stop --force stops it anyway (what is unsaved is lost)");
            ExitCode::FAILURE
        }
        Some(Ok(_)) => {
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if !answers(&path) {
                    println!("kiri-hub: the hub stopped");
                    return ExitCode::SUCCESS;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            eprintln!("kiri-hub: the hub said it stops, and still answers on {}", path.display());
            ExitCode::FAILURE
        }
    }
}

/// The hub on `path`, started if it does not answer, and what to open in it.
fn run(path: &Path, kind: Hub, background: bool, opening: bool) -> ExitCode {
    let fail = |m: String| {
        eprintln!("kiri-hub: {m}");
        ExitCode::FAILURE
    };
    let open = |path: &Path| match target(path, &kind) {
        Ok(url) => {
            show(&url, opening);
            true
        }
        Err(m) => {
            eprintln!("kiri-hub: {m}");
            false
        }
    };
    if ask_url(path, None).is_some() {
        return if open(path) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let own = matches!(kind, Hub::Own);

    let hub = hub_home();
    if !hub.join("mix.exs").is_file() {
        return fail(format!("the hub is not at {}: set KIRI_HUB_HOME to the hub/ of a kiri checkout", hub.display()));
    }
    if !on_path("mix") {
        return fail("mix (Elixir) is not found: install Erlang and Elixir (mise.toml in the kiri repository names the versions)".into());
    }
    if !hub.join("deps").is_dir() {
        return fail(format!("the hub's dependencies are not fetched yet: run `mix setup` in {}", hub.display()));
    }

    let mut cmd = Command::new("mix");
    cmd.arg("phx.server").current_dir(&hub).env("KIRI_HUB_SOCKET", path);
    // The desk's terminals run on this binary's `pty` (#192).
    if let Ok(me) = std::env::current_exe() {
        cmd.env("KIRI_HUB_PTY", me);
    }
    if env("KIRI_HUB_DIR").is_none() {
        if let Ok(cwd) = std::env::current_dir() {
            cmd.env("KIRI_HUB_DIR", cwd);
        }
    }
    if own {
        if env("KIRI_HUB_PORT").is_none() {
            cmd.env("KIRI_HUB_PORT", "0");
        }
        cmd.env("KIRI_HUB_ONCE", "1");
    } else {
        // The hub of every kiri prefers none (a page names one, `?s=`).
        cmd.env_remove("KIRI_SOCKET").env_remove("KIRI_HUB_ONCE");
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
    }

    if background {
        let log = path.with_extension("log");
        let out = match File::create(&log).and_then(|f| Ok((f.try_clone()?, f))) {
            Ok(o) => o,
            Err(e) => return fail(format!("{}: {e}", log.display())),
        };
        cmd.stdin(Stdio::null()).stdout(out.0).stderr(out.1);
        // A session of its own: closing the terminal does not end it.
        // SAFETY: setsid is async-signal-safe, as pre_exec needs.
        unsafe {
            cmd.pre_exec(|| {
                setsid();
                Ok(())
            });
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return fail(format!("mix: {e}")),
        };
        if !wait_hub(path, &mut child) {
            return fail(format!("the hub did not start; its log is {}", log.display()));
        }
        return if open(path) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }

    // In the foreground the hub's log goes to this terminal; the window
    // opens once it answers, and this waits for the hub to end. The hub of
    // every kiri has a process group of its own, Ctrl-C asking it to quit
    // (`watch_root`); one kiri's ends with the terminal (a Ghostty split
    // closing hangs up both).
    if !own {
        // SAFETY: setpgid is async-signal-safe, as pre_exec needs.
        unsafe {
            cmd.pre_exec(|| {
                setpgid(0, 0);
                Ok(())
            });
        }
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(format!("mix: {e}")),
    };
    if !own {
        for sig in [SIGINT, SIGHUP, SIGTERM] {
            // SAFETY: the handler only stores the signal's number.
            unsafe { signal(sig, on_signal) };
        }
    }
    if wait_hub(path, &mut child) {
        open(path);
    }
    if !own {
        return watch_root(path, &mut child);
    }
    match child.wait() {
        Ok(s) => ExitCode::from(s.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1)),
        Err(e) => fail(format!("mix: {e}")),
    }
}

/// `kiri-hub pair` (#250): one key, from macOS's Shortcuts (a shell script
/// with a keyboard shortcut), goes between a project's kiri in Ghostty and its
/// Chrome window, both ways. A project is a kiri's session (its file in kiri's
/// `sessions`: `cwd`, `pid`); its Chrome window is the one with a tab of the
/// hub showing it (an address of this machine, its title `<project> · …`,
/// #249). With Ghostty in front: the kiri of the terminal in front (its tty
/// is the kiri's, else the deepest kiri's directory holds its own), and its
/// Chrome window comes to the front as it was left (its tab too); with no
/// such window, the project's desk opens in a new one (the hub of every
/// kiri's `desk`, else the kiri's own hub's `url`). With Chrome in front: the
/// project of the hub's tab in the front window, and its kiri's terminal in
/// Ghostty (its tty, else one in its directory) takes the focus. Nothing of
/// kiri's, nothing from the browser: the scripts go to `osascript`
/// (`KIRI_HUB_OSASCRIPT` in the tests), two a press (about 0.1 s each).
mod pair {
    use super::{ask, own_socket, root_socket};
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode, Stdio};
    use std::time::Duration;

    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
        #[cfg(target_os = "macos")]
        fn confstr(name: i32, buf: *mut std::ffi::c_char, len: usize) -> usize;
    }

    /// macOS's temporary directory of this user (`getconf
    /// DARWIN_USER_TEMP_DIR`): where `TMPDIR` points in a terminal.
    #[cfg(target_os = "macos")]
    fn user_temp_dir() -> Option<PathBuf> {
        const CS_DARWIN_USER_TEMP_DIR: i32 = 65537;
        let mut buf = vec![0u8; 1024];
        // SAFETY: buf is writable for its length; confstr writes at most that, ending with a NUL.
        let n = unsafe { confstr(CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr().cast(), buf.len()) };
        if n == 0 || n > buf.len() {
            return None;
        }
        buf.truncate(n - 1);
        String::from_utf8(buf).ok().map(PathBuf::from)
    }

    #[cfg(not(target_os = "macos"))]
    fn user_temp_dir() -> Option<PathBuf> {
        None
    }

    /// The temporary directory the hubs' and kiri's sockets are in, when
    /// `TMPDIR` does not say it: macOS's Shortcuts runs a script without the
    /// terminal's `TMPDIR`, or with one of its own. Among `candidates`, the
    /// first with the hub of every kiri's socket, else (`TMPDIR` without
    /// kiri's directory) the first with kiri's directory. None while
    /// `TMPDIR` has the hub's socket, or `KIRI_HUB_SOCKET` names the hub
    /// (the tests).
    pub fn temp_dir_for(tmpdir: Option<&Path>, candidates: &[PathBuf], named: bool) -> Option<PathBuf> {
        if named || tmpdir.is_some_and(|t| t.join("kiri").join("hub.sock").exists()) {
            return None;
        }
        let with = |name: &str| candidates.iter().find(|c| c.join("kiri").join(name).exists()).cloned();
        with("hub.sock").or_else(|| if tmpdir.is_some_and(|t| t.join("kiri").is_dir()) { None } else { with("") })
    }

    /// A temporary directory of macOS's (`/var/folders/xx/yyy/T/…`) up to
    /// its `T`: an application's own (Shortcuts') is under the user's.
    pub fn up_to_t(p: &Path) -> Option<PathBuf> {
        let n = p.components().position(|c| c.as_os_str() == "T")?;
        Some(p.components().take(n + 1).collect())
    }

    /// Where the sockets may be: macOS's temporary directory of this user,
    /// both cut at their `T`, and the directory above each kiri's socket
    /// (`$TMPDIR/kiri/<pid>.sock`, from its session's file: kiri's state is
    /// under `HOME`, which Shortcuts keeps).
    fn candidates(tmpdir: Option<&Path>, ss: &[Session]) -> Vec<PathBuf> {
        let mut c: Vec<PathBuf> = Vec::new();
        let user = user_temp_dir();
        c.extend(user.clone());
        c.extend(user.as_deref().and_then(up_to_t));
        c.extend(tmpdir.and_then(up_to_t));
        c.extend(ss.iter().filter_map(|s| Some(Path::new(&s.socket).parent()?.parent()?.to_path_buf())));
        c.dedup();
        c
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Session {
        pub cwd: PathBuf,
        pub pid: i32,
        pub socket: String,
        /// Its terminal (`/dev/ttys003`), when it has one.
        pub tty: Option<String>,
    }

    impl Session {
        /// The project's name, as the hub's tabs show it (#249).
        pub fn name(&self) -> String {
            self.cwd.file_name().map_or_else(|| self.cwd.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
        }
    }

    /// A tab of Chrome: its window's id, whether it is the window's active
    /// tab, its address and its title.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Tab {
        pub window: String,
        pub active: bool,
        pub url: String,
        pub title: String,
    }

    /// What is in front, as the first script tells.
    #[derive(Debug, PartialEq)]
    pub enum Front {
        /// The terminal in front (tty, working directory) and every tab of
        /// Chrome's.
        Ghostty { tty: String, dir: String, tabs: Vec<Tab> },
        /// The tabs of Chrome's front window.
        Chrome { tabs: Vec<Tab> },
        /// Another application (its id).
        Other(String),
    }

    const GHOSTTY: &str = "com.mitchellh.ghostty";
    const CHROME: &str = "com.google.Chrome";

    /// What is in front, in one script: a first line (`ghostty` with its tty
    /// and directory, `chrome`, or `other` with the application's id), then a
    /// line for each tab (window id, 1 for the window's active tab else 0,
    /// address, title; tab-separated).
    fn front_script() -> String {
        let tabs_of = tabs_of();
        format!(
            r#"{tabs_of}set sep to character id 9
set nl to character id 10
set f to id of application (path to frontmost application as text)
if f is "{GHOSTTY}" then
	tell application id "{GHOSTTY}"
		set t to focused terminal of selected tab of front window
		set d to ""
		try
			set d to working directory of t
		end try
		set out to "ghostty" & sep & (tty of t) & sep & d & nl
	end tell
	if application id "{CHROME}" is running then
		tell application id "{CHROME}"
			repeat with w in (every window)
				set out to out & my tabsOf(w)
			end repeat
		end tell
	end if
	return out
else if f is "{CHROME}" then
	set out to "chrome" & nl
	tell application id "{CHROME}"
		if (count of windows) > 0 then set out to out & my tabsOf(front window)
	end tell
	return out
end if
return "other" & sep & f & nl
"#
        )
    }

    /// The AppleScript handler `tabsOf(w)`: a line for each tab of Chrome's
    /// window `w` (window id, 1 for its active tab else 0, address, title;
    /// tab-separated), two Apple Events for the window (one a tab is slow).
    fn tabs_of() -> String {
        format!(
            r#"on tabsOf(w)
	set sep to character id 9
	set nl to character id 10
	tell application id "{CHROME}"
		set i to id of w
		set a to active tab index of w
		set us to URL of tabs of w
		set ts to title of tabs of w
	end tell
	set out to ""
	repeat with k from 1 to count of us
		set m to "0"
		if k = a then set m to "1"
		set out to out & i & sep & m & sep & (item k of us) & sep & (item k of ts) & nl
	end repeat
	return out
end tabsOf
"#
        )
    }

    /// Every tab of Chrome's, as `tabsOf` gives them (`--all`).
    fn all_tabs_script() -> String {
        format!("{}set out to \"\"\ntell application id \"{CHROME}\"\n\trepeat with w in (every window)\n\t\tset out to out & my tabsOf(w)\n\tend repeat\nend tell\nreturn out\n", tabs_of())
    }

    /// The tabs of `tabsOf`'s lines.
    pub fn parse_tabs<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<Tab> {
        lines
            .filter_map(|l| {
                let mut f = l.splitn(4, '\t');
                let (window, active) = (f.next()?.to_string(), f.next()? == "1");
                Some(Tab { window, active, url: f.next()?.to_string(), title: f.next().unwrap_or("").to_string() })
            })
            .collect()
    }

    /// The tab of page `page` (the URL the hub gave, its key cut off): its
    /// window and its place there (from 1).
    pub fn tab_of<'a>(tabs: &'a [Tab], page: &str) -> Option<(&'a str, usize)> {
        let page = page.split(['?', '#']).next().unwrap_or(page);
        let t = tabs.iter().find(|t| t.url.strip_prefix(page).is_some_and(|r| r.is_empty() || r.starts_with(['?', '#'])))?;
        let at = tabs.iter().filter(|u| u.window == t.window).position(|u| std::ptr::eq(u, t))? + 1;
        Some((t.window.as_str(), at))
    }

    pub fn parse_front(out: &str) -> Option<Front> {
        let mut lines = out.lines();
        let first: Vec<&str> = lines.next()?.split('\t').collect();
        let tabs = parse_tabs(lines);
        match first.as_slice() {
            ["ghostty", tty, dir] => Some(Front::Ghostty { tty: tty.to_string(), dir: dir.to_string(), tabs }),
            ["chrome"] => Some(Front::Chrome { tabs }),
            ["other", id] => Some(Front::Other(id.to_string())),
            _ => None,
        }
    }

    /// An AppleScript string.
    fn quote(s: &str) -> String {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    }

    /// A tab of the hub (an address of this machine, #249's title) showing
    /// project `name`.
    pub fn hub_tab(t: &Tab, name: &str) -> bool {
        ["http://127.0.0.1:", "http://localhost:"].iter().any(|p| t.url.starts_with(p))
            && t.title.strip_prefix(name).is_some_and(|r| r.starts_with(" · "))
    }

    /// The kiri of the terminal in front: the one on its tty, else the one
    /// whose directory is the deepest holding the terminal's.
    pub fn of_terminal<'a>(ss: &'a [Session], tty: &str, dir: &str) -> Option<&'a Session> {
        if let Some(s) = ss.iter().find(|s| s.tty.as_deref() == Some(tty)) {
            return Some(s);
        }
        let dir = Path::new(dir);
        if dir.as_os_str().is_empty() {
            return None;
        }
        ss.iter().filter(|s| dir.starts_with(&s.cwd)).max_by_key(|s| s.cwd.components().count())
    }

    /// Whether `t` shows the page of every kiri (`/all`) of a hub of this
    /// machine's.
    pub fn all_page(t: &Tab) -> bool {
        ["http://127.0.0.1:", "http://localhost:"].iter().any(|p| {
            t.url.strip_prefix(p).and_then(|r| r.find('/').map(|i| &r[i..])).is_some_and(|path| {
                path.strip_prefix("/all").is_some_and(|r| r.is_empty() || r.starts_with(['?', '#']))
            })
        })
    }

    /// The kiri of the task manager's current step's project (#251), as the
    /// hub of every kiri tells (`here`).
    fn here(ss: &[Session]) -> Result<&Session, String> {
        let r = match ask(&root_socket(), "here", serde_json::json!({}), Duration::from_secs(3)) {
            Some(Ok(r)) => r,
            Some(Err(m)) => return Err(m),
            None => return Err("the hub of every kiri does not run: start it with kiri-hub".into()),
        };
        let sock = r["socket"].as_str().ok_or("the hub named no kiri")?;
        let real = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
        ss.iter().find(|s| s.socket == sock || real(&s.socket) == real(sock)).ok_or_else(|| format!("no kiri of this machine's listens on {sock}"))
    }

    /// The kiri shown by a tab of the hub, if `t` is one.
    fn shown<'a>(ss: &'a [Session], t: &Tab) -> Option<&'a Session> {
        ss.iter().find(|s| hub_tab(t, &s.name()))
    }

    /// The kiri of the hub's tabs among `tabs` (a window's): its active tab's
    /// when that is the hub's (a window may hold two projects'), else the
    /// first that names one.
    pub fn of_tabs<'a>(ss: &'a [Session], tabs: &[Tab]) -> Option<&'a Session> {
        tabs.iter().find(|t| t.active).and_then(|t| shown(ss, t)).or_else(|| tabs.iter().find_map(|t| shown(ss, t)))
    }

    /// The Chrome window of project `s` (the window of a tab of the hub
    /// showing it), and the tab to make active there (from 1): none when the
    /// window is left as it is, its active tab another project's hub's
    /// when the project's own is.
    pub fn window_of<'a>(ss: &[Session], s: &Session, tabs: &'a [Tab]) -> Option<(&'a str, Option<usize>)> {
        let name = s.name();
        let mine = tabs.iter().find(|t| hub_tab(t, &name))?;
        let w: Vec<&Tab> = tabs.iter().filter(|t| t.window == mine.window).collect();
        let other = w.iter().find(|t| t.active).and_then(|t| shown(ss, t)).is_some_and(|o| o.name() != name);
        let at = other.then(|| w.iter().position(|t| std::ptr::eq(*t, mine)).map(|i| i + 1)).flatten();
        Some((mine.window.as_str(), at))
    }

    /// The sessions of `dir` (kiri's `sessions`) whose kiri runs, with their
    /// terminals.
    pub fn sessions(dir: &Path) -> Vec<Session> {
        let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut ss: Vec<Session> = rd
            .filter_map(|e| {
                let p = e.ok()?.path();
                if p.extension()? != "json" {
                    return None;
                }
                let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok()?;
                let pid = i32::try_from(v["pid"].as_i64()?).ok()?;
                // SAFETY: signal 0 only asks whether the process is there.
                if pid <= 0 || unsafe { kill(pid, 0) } != 0 {
                    return None;
                }
                Some(Session { cwd: PathBuf::from(v["cwd"].as_str()?), pid, socket: v["socket"].as_str()?.to_string(), tty: None })
            })
            .collect();
        ss.sort_by_key(|s| s.pid);
        let ttys = ttys(&ss.iter().map(|s| s.pid).collect::<Vec<_>>());
        for s in &mut ss {
            s.tty = ttys.iter().find(|(p, _)| *p == s.pid).map(|(_, t)| t.clone());
        }
        ss
    }

    /// The terminals of processes `pids`, from one `ps`.
    fn ttys(pids: &[i32]) -> Vec<(i32, String)> {
        if pids.is_empty() {
            return Vec::new();
        }
        let list = pids.iter().map(i32::to_string).collect::<Vec<_>>().join(",");
        let Ok(out) = Command::new("ps").args(["-o", "pid=,tty=", "-p", &list]).stderr(Stdio::null()).output() else { return Vec::new() };
        parse_ps(&String::from_utf8_lossy(&out.stdout))
    }

    pub fn parse_ps(out: &str) -> Vec<(i32, String)> {
        out.lines()
            .filter_map(|l| {
                let mut w = l.split_whitespace();
                let pid = w.next()?.parse().ok()?;
                let tty = w.next()?;
                (!tty.starts_with('?')).then(|| (pid, format!("/dev/{tty}")))
            })
            .collect()
    }

    fn state_dir() -> PathBuf {
        let state = std::env::var_os("XDG_STATE_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state")))
            .unwrap_or_else(|| PathBuf::from("."));
        state.join("kiri")
    }

    /// Run `script`: what it returns, or what went wrong.
    fn osascript(script: &str) -> Result<String, String> {
        let prg = super::env("KIRI_HUB_OSASCRIPT").unwrap_or_else(|| "osascript".into());
        let mut child = Command::new(&prg).arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("{prg}: {e}"))?;
        child.stdin.take().ok_or("no stdin")?.write_all(script.as_bytes()).map_err(|e| format!("{prg}: {e}"))?;
        let (mut out, mut err) = (String::new(), String::new());
        child.stdout.take().ok_or("no stdout")?.read_to_string(&mut out).map_err(|e| format!("{prg}: {e}"))?;
        child.stderr.take().ok_or("no stderr")?.read_to_string(&mut err).map_err(|e| format!("{prg}: {e}"))?;
        match child.wait() {
            Ok(s) if s.success() => Ok(out),
            _ => Err(err.trim().to_string()),
        }
    }

    /// Chrome's window `id` to the front, its tab as it was, or tab `tab`
    /// (from 1).
    pub fn raise_script(id: &str, tab: Option<usize>) -> String {
        let id = id.parse::<i64>().unwrap_or(0);
        let tab = tab.map_or_else(String::new, |n| format!("\tset active tab index of w to {n}\n"));
        format!("tell application id \"{CHROME}\"\n\tset w to first window whose id is {id}\n{tab}\tset index of w to 1\n\tactivate\nend tell\n")
    }

    /// `url` in a new window of Chrome's: the window made, not `front
    /// window`, which with Chrome's windows in full screen Spaces is still
    /// another one a moment after (2026-12-23: the URL replaced another
    /// project's desk, and the new window stayed empty).
    pub fn new_window_script(url: &str) -> String {
        format!("tell application id \"{CHROME}\"\n\tset w to make new window\n\tset URL of active tab of w to {}\n\tset index of w to 1\n\tactivate\nend tell\n", quote(url))
    }

    /// The focus to kiri `s`'s terminal in Ghostty: the one on its tty, else
    /// one whose directory is its.
    pub fn focus_script(s: &Session) -> String {
        let tty = quote(s.tty.as_deref().unwrap_or(""));
        let dir = quote(&s.cwd.to_string_lossy());
        format!(
            "tell application id \"{GHOSTTY}\"\n\ttry\n\t\tset t to first terminal whose tty is {tty}\n\ton error\n\t\ttry\n\t\t\tset t to first terminal whose working directory is {dir}\n\t\ton error\n\t\t\terror \"no terminal of Ghostty's shows the kiri of {name}\"\n\t\tend try\n\tend try\n\tfocus t\n\tactivate\nend tell\n",
            name = s.name().replace(['\\', '"'], "")
        )
    }

    /// The URL of project `s`'s desk: from the hub of every kiri, else from
    /// the kiri's own hub.
    fn desk_url(s: &Session) -> Result<String, String> {
        let wait = Duration::from_secs(3);
        if let Some(Ok(r)) = ask(&root_socket(), "desk", serde_json::json!({"socket": s.socket}), wait) {
            if let Some(u) = r["url"].as_str() {
                return Ok(u.to_string());
            }
        }
        if let Some(Ok(r)) = ask(&own_socket(&s.socket), "url", serde_json::json!({}), wait) {
            if let Some(u) = r["url"].as_str() {
                return Ok(u.to_string());
            }
        }
        Err(format!("no hub follows the kiri of {}: start it with :Hub", s.name()))
    }

    pub fn main(args: &[String]) -> ExitCode {
        let all = match args {
            [] => false,
            [a] if a == "--all" => true,
            _ => {
                eprintln!("kiri-hub pair: takes --all only");
                return ExitCode::from(2);
            }
        };
        let given = super::env("TMPDIR");
        let tmpdir = given.as_deref().map(PathBuf::from);
        let ss = sessions(&state_dir().join("sessions"));
        let found = temp_dir_for(tmpdir.as_deref(), &candidates(tmpdir.as_deref(), &ss), super::env("KIRI_HUB_SOCKET").is_some());
        if let Some(t) = &found {
            // Before any thread: what `sockets_dir` reads.
            std::env::set_var("TMPDIR", t);
        }
        let count = ss.len();
        match if all { run_all() } else { run(ss) } {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("kiri-hub pair: {e}");
                // A key of Shortcuts shows little: what went wrong, and where
                // it looked, for the person to read.
                let env = |k: &str| super::env(k).unwrap_or_else(|| "(none)".into());
                let log = format!(
                    "kiri-hub pair{}: {e}\nTMPDIR {}\nused {}\nHOME {}\nPATH {}\nsessions {}\n",
                    if all { " --all" } else { "" },
                    given.as_deref().unwrap_or("(none)"),
                    found.as_deref().map_or_else(|| "(as given)".into(), |p| p.display().to_string()),
                    env("HOME"),
                    env("PATH"),
                    count
                );
                let _ = std::fs::write(state_dir().join("pair.log"), log);
                ExitCode::FAILURE
            }
        }
    }

    fn run(ss: Vec<Session>) -> Result<(), String> {
        let out = osascript(&front_script())?;
        let front = parse_front(&out).ok_or_else(|| format!("osascript answered {out:?}"))?;
        match front {
            Front::Ghostty { tty, dir, tabs } => {
                let s = of_terminal(&ss, &tty, &dir).ok_or_else(|| format!("no kiri works in {dir}"))?;
                match window_of(&ss, s, &tabs) {
                    Some((w, tab)) => osascript(&raise_script(w, tab)).map(drop),
                    None => osascript(&new_window_script(&desk_url(s)?)).map(drop),
                }
            }
            Front::Chrome { tabs } => {
                // From the page of every kiri: the kiri of the current step (#251).
                let s = if tabs.iter().any(|t| t.active && all_page(t)) {
                    here(&ss)?
                } else {
                    of_tabs(&ss, &tabs).ok_or("no tab of the hub showing a kiri in Chrome's front window")?
                };
                osascript(&focus_script(s)).map(drop)
            }
            Front::Other(id) => Err(format!("neither Ghostty nor Chrome is in front ({id})")),
        }
    }

    /// `kiri-hub draw` (#261): a key of macOS's Shortcuts runs it too.
    pub fn draw_main(args: &[String]) -> ExitCode {
        if !args.is_empty() {
            eprintln!("kiri-hub draw: takes no argument");
            return ExitCode::from(2);
        }
        match draw() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("kiri-hub draw: {e}");
                ExitCode::FAILURE
            }
        }
    }

    /// The kiri of the window in front, as `pair` finds it (from the page of
    /// every kiri, the current step's), runs `:Draw`: its 'drawprg' (the
    /// person's kirirc), on its sketch directory.
    fn draw() -> Result<(), String> {
        let out = osascript(&front_script())?;
        let front = parse_front(&out).ok_or_else(|| format!("osascript answered {out:?}"))?;
        let ss = sessions(&state_dir().join("sessions"));
        let s = match &front {
            Front::Ghostty { tty, dir, .. } => of_terminal(&ss, tty, dir).ok_or_else(|| format!("no kiri works in {dir}"))?,
            Front::Chrome { tabs } if tabs.iter().any(|t| t.active && all_page(t)) => here(&ss)?,
            Front::Chrome { tabs } => of_tabs(&ss, tabs).ok_or("no tab of the hub showing a kiri in Chrome's front window")?,
            Front::Other(id) => return Err(format!("neither Ghostty nor Chrome is in front ({id})")),
        };
        match ask(Path::new(&s.socket), "ex", serde_json::json!({"cmd": "Draw"}), Duration::from_secs(3)) {
            Some(Ok(_)) => Ok(()),
            Some(Err(m)) => Err(format!("the kiri of {}: {m}", s.name())),
            None => Err(format!("the kiri of {} does not answer on {}", s.name(), s.socket)),
        }
    }

    /// `--all`: the page of every kiri (`/all`) of the hub of every kiri in
    /// Chrome, its tab in its window to the front; in a new window when no
    /// tab shows it.
    fn run_all() -> Result<(), String> {
        let wait = Duration::from_secs(3);
        let url = match ask(&root_socket(), "url", serde_json::json!({"page": "/all"}), wait) {
            Some(Ok(r)) => r["url"].as_str().map(String::from).ok_or("the hub gave no URL")?,
            Some(Err(m)) => return Err(m),
            None => return Err("the hub of every kiri does not run: start it with kiri-hub".into()),
        };
        let tabs = parse_tabs(osascript(&all_tabs_script())?.lines());
        match tab_of(&tabs, &url) {
            Some((w, at)) => osascript(&raise_script(w, Some(at))).map(drop),
            None => osascript(&new_window_script(&url)).map(drop),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn s(cwd: &str, pid: i32, tty: Option<&str>) -> Session {
            Session { cwd: cwd.into(), pid, socket: format!("/tmp/{pid}.sock"), tty: tty.map(String::from) }
        }

        fn tab(w: &str, url: &str, title: &str) -> Tab {
            Tab { window: w.into(), active: false, url: url.into(), title: title.into() }
        }

        fn active(t: Tab) -> Tab {
            Tab { active: true, ..t }
        }

        #[test]
        fn front() {
            let out = "ghostty\t/dev/ttys003\t/p/kiri/src\n7\t1\thttp://127.0.0.1:4000/desk?t=k\tkiri · desk\n9\t0\thttps://github.com/x\tIssue · x\twith a tab\n";
            assert_eq!(
                parse_front(out),
                Some(Front::Ghostty {
                    tty: "/dev/ttys003".into(),
                    dir: "/p/kiri/src".into(),
                    tabs: vec![
                        active(tab("7", "http://127.0.0.1:4000/desk?t=k", "kiri · desk")),
                        tab("9", "https://github.com/x", "Issue · x\twith a tab")
                    ]
                })
            );
            assert_eq!(parse_front("chrome\n"), Some(Front::Chrome { tabs: vec![] }));
            assert_eq!(parse_front("other\tcom.apple.Safari\n"), Some(Front::Other("com.apple.Safari".into())));
            assert_eq!(parse_front(""), None);
        }

        #[test]
        fn the_kiri_of_a_terminal() {
            let ss = [s("/p/kiri", 1, Some("/dev/ttys001")), s("/p/kiri/hub", 2, Some("/dev/ttys002")), s("/p/app", 3, None)];
            // Its tty first: the kiri itself, wherever it is.
            assert_eq!(of_terminal(&ss, "/dev/ttys002", "/elsewhere").map(|s| s.pid), Some(2));
            // Else the deepest directory holding the terminal's (a split under it).
            assert_eq!(of_terminal(&ss, "/dev/ttys009", "/p/kiri/hub/lib").map(|s| s.pid), Some(2));
            assert_eq!(of_terminal(&ss, "/dev/ttys009", "/p/kiri/src").map(|s| s.pid), Some(1));
            // Whole names only: /p/kiri-other is not under /p/kiri.
            assert_eq!(of_terminal(&ss, "/dev/ttys009", "/p/kiri-other"), None);
            assert_eq!(of_terminal(&ss, "/dev/ttys009", ""), None);
        }

        #[test]
        fn a_tab_of_the_page_of_every_kiri() {
            assert!(all_page(&tab("1", "http://127.0.0.1:4000/all?t=k", "kiri hub")));
            assert!(all_page(&tab("1", "http://localhost:4000/all", "")));
            assert!(all_page(&tab("1", "http://127.0.0.1:4000/all#tasks", "")));
            assert!(!all_page(&tab("1", "http://127.0.0.1:4000/allx?t=k", "")));
            assert!(!all_page(&tab("1", "http://127.0.0.1:4000/desk?t=k&s=a", "kiri · desk")));
            assert!(!all_page(&tab("1", "https://example.com:4000/all", "")));
        }

        #[test]
        fn the_hubs_tabs() {
            let ss = [s("/p/kiri", 1, None), s("/p/app", 2, None)];
            let tabs = [
                tab("5", "https://github.com/o/kiri", "kiri · Issue #1 · o/kiri"),
                tab("6", "http://127.0.0.1:4000/fog?t=k", "app · fog"),
                tab("7", "http://localhost:4100/desk?t=k", "kiri · desk"),
            ];
            // GitHub's titles have " · " too: only the hub's addresses count.
            assert_eq!(window_of(&ss, &ss[0], &tabs), Some(("7", None)));
            assert_eq!(window_of(&ss, &ss[1], &tabs), Some(("6", None)));
            assert_eq!(window_of(&ss, &s("/p/other", 3, None), &tabs), None);
            assert_eq!(of_tabs(&ss, &tabs[..1]), None);
            assert_eq!(of_tabs(&ss, &tabs).map(|s| s.pid), Some(2));
            // One window with two projects' tabs: Chrome's active tab says which.
            let one = [
                tab("5", "https://github.com/o/kiri", "Issues · o/kiri"),
                tab("5", "http://127.0.0.1:4000/desk?t=k", "app · desk"),
                active(tab("5", "http://127.0.0.1:4000/doc?t=k", "kiri · a.md")),
                tab("5", "http://127.0.0.1:4000/desk?t=k", "kiri · desk"),
            ];
            assert_eq!(of_tabs(&ss, &one).map(|s| s.pid), Some(1));
            // Going there from app's kiri: app's tab, not kiri's left active.
            assert_eq!(window_of(&ss, &ss[1], &one), Some(("5", Some(2))));
            assert_eq!(window_of(&ss, &ss[0], &one), Some(("5", None)));
            // Another site active: the window as it was left.
            let mut gh = one.clone();
            gh[2].active = false;
            gh[0].active = true;
            assert_eq!(window_of(&ss, &ss[1], &gh), Some(("5", None)));
            assert_eq!(of_tabs(&ss, &gh).map(|s| s.pid), Some(2));
            // A name that only begins the other's: "kiri" is not "kiri-hub".
            assert!(!hub_tab(&tab("1", "http://127.0.0.1:1/", "kiri-hub · desk"), "kiri"));
            assert!(!hub_tab(&tab("1", "http://127.0.0.1:1/", "kiri hub"), "kiri"));
        }

        #[test]
        fn the_page_of_every_kiri() {
            let tabs = parse_tabs(
                "5\t1\thttps://github.com/o/kiri\tkiri\n9\t0\thttp://127.0.0.1:4000/desk?t=k\tkiri · desk\n9\t1\thttp://127.0.0.1:4000/all?t=k\tkiri hub\n9\t0\thttp://127.0.0.1:4000/allx\tx\n"
                    .lines(),
            );
            assert_eq!(tabs.len(), 4);
            // The hub's URL has this machine's key: the page is matched without it.
            assert_eq!(tab_of(&tabs, "http://127.0.0.1:4000/all?t=other"), Some(("9", 2)));
            // Another hub's port, another page: none.
            assert_eq!(tab_of(&tabs, "http://127.0.0.1:4100/all?t=k"), None);
            assert_eq!(tab_of(&tabs[..2], "http://127.0.0.1:4000/all?t=k"), None);
            assert_eq!(tab_of(&tabs[3..], "http://127.0.0.1:4000/all?t=k"), None);
        }

        #[test]
        fn temp_dir_without_tmpdir() {
            let d = std::env::temp_dir().join(format!("kiri-hub-pair-{}", std::process::id()));
            let (user, other, hub) = (d.join("user"), d.join("other"), d.join("hub"));
            std::fs::create_dir_all(user.join("kiri")).unwrap();
            std::fs::create_dir_all(&other).unwrap();
            std::fs::create_dir_all(hub.join("kiri")).unwrap();
            std::fs::write(hub.join("kiri").join("hub.sock"), "").unwrap();
            // No TMPDIR, or one without kiri's directory (Shortcuts'): the
            // candidate with the hub's socket, else with kiri's directory.
            assert_eq!(temp_dir_for(None, &[other.clone(), user.clone(), hub.clone()], false), Some(hub.clone()));
            assert_eq!(temp_dir_for(Some(&other), &[other.clone(), user.clone()], false), Some(user.clone()));
            // TMPDIR with kiri's directory but no hub: another's hub, or as it is.
            let one = std::slice::from_ref;
            assert_eq!(temp_dir_for(Some(&user), one(&hub), false), Some(hub.clone()));
            assert_eq!(temp_dir_for(Some(&user), one(&other), false), None);
            // TMPDIR with the hub, a hub named, nothing found: as it is.
            assert_eq!(temp_dir_for(Some(&hub), one(&user), false), None);
            assert_eq!(temp_dir_for(None, one(&hub), true), None);
            assert_eq!(temp_dir_for(None, one(&other), false), None);
            assert_eq!(temp_dir_for(None, &[], false), None);
            std::fs::remove_dir_all(&d).unwrap();
            // An application's own temporary directory: the user's above it.
            let app = Path::new("/var/folders/02/abc/T/com.apple.WorkflowKit.BackgroundShortcutRunner/");
            assert_eq!(up_to_t(app), Some(PathBuf::from("/var/folders/02/abc/T")));
            assert_eq!(up_to_t(Path::new("/tmp")), None);
        }

        #[test]
        fn ps() {
            assert_eq!(parse_ps("  12 ttys003\n  34 ??\n"), vec![(12, "/dev/ttys003".into())]);
        }

        #[test]
        fn scripts() {
            assert!(raise_script("12", None).contains("first window whose id is 12"));
            assert!(!raise_script("12", None).contains("active tab index"));
            assert!(raise_script("12", Some(3)).contains("set active tab index of w to 3"));
            assert!(raise_script("12; do shell script", None).contains("whose id is 0"));
            assert!(new_window_script("http://127.0.0.1:1/?t=\"k\"").contains(r#"to "http://127.0.0.1:1/?t=\"k\"""#));
            let f = focus_script(&s("/p/my \"app\"", 1, Some("/dev/ttys001")));
            assert!(f.contains(r#"whose tty is "/dev/ttys001""#), "{f}");
            assert!(f.contains(r#"whose working directory is "/p/my \"app\"""#), "{f}");
        }
    }
}

/// `kiri-hub pty` (#192): a command on a pseudo-terminal, for the hub's
/// terminal panels. Both ways the bytes go in frames of a 4-byte big-endian
/// length (Erlang's `{:packet, 4}`). From the hub, a frame's first byte says
/// what it is: 0, what is typed (the rest); 1, the size (columns and rows,
/// two 16-bit numbers). To the hub, what the terminal shows. It ends with the
/// command, with its exit code (128 + the signal, as a shell says); when the
/// hub goes (its end of stdin closes), the command's session is hung up.
mod pty {
    use std::ffi::{c_char, c_int, c_ulong, c_void, CString};
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;
    use std::process::ExitCode;
    use std::sync::mpsc;
    use std::time::Duration;

    #[repr(C)]
    struct Winsize {
        rows: u16,
        cols: u16,
        xpixel: u16,
        ypixel: u16,
    }

    #[cfg(target_os = "macos")]
    const TIOCSWINSZ: c_ulong = 0x8008_7467;
    #[cfg(not(target_os = "macos"))]
    const TIOCSWINSZ: c_ulong = 0x5414;
    const SIGHUP: c_int = 1;

    #[cfg_attr(target_os = "linux", link(name = "util"))]
    extern "C" {
        fn forkpty(master: *mut c_int, name: *mut c_char, termp: *const u8, winp: *const Winsize) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        fn execvp(file: *const c_char, argv: *const *const c_char) -> c_int;
        fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
        fn kill(pid: c_int, sig: c_int) -> c_int;
        fn dup(fd: c_int) -> c_int;
        fn write(fd: c_int, buf: *const c_void, n: usize) -> isize;
        fn _exit(code: c_int) -> !;
    }

    fn size(fd: c_int, cols: u16, rows: u16) {
        let ws = Winsize { rows, cols, xpixel: 0, ypixel: 0 };
        // SAFETY: fd is the master of the pty; ws lives through the call.
        unsafe { ioctl(fd, TIOCSWINSZ, &ws as *const Winsize) };
    }

    fn frame(out: &mut impl Write, data: &[u8]) -> std::io::Result<()> {
        out.write_all(&(data.len() as u32).to_be_bytes())?;
        out.write_all(data)?;
        out.flush()
    }

    pub fn main(args: &[String]) -> ExitCode {
        let (mut cols, mut rows, mut i) = (80u16, 24u16, 0);
        while i < args.len() {
            match args[i].as_str() {
                "--cols" | "--rows" if i + 1 < args.len() => {
                    let Ok(n) = args[i + 1].parse::<u16>() else {
                        eprintln!("kiri-hub pty: {} takes a number", args[i]);
                        return ExitCode::from(2);
                    };
                    if args[i] == "--cols" {
                        cols = n;
                    } else {
                        rows = n;
                    }
                    i += 2;
                }
                "--" => {
                    i += 1;
                    break;
                }
                _ => break,
            }
        }
        let words = &args[i..];
        if words.is_empty() {
            eprintln!("kiri-hub pty: no command\n{}", super::USAGE);
            return ExitCode::from(2);
        }
        let Ok(argv) = words.iter().map(|w| CString::new(w.as_str())).collect::<Result<Vec<_>, _>>() else {
            eprintln!("kiri-hub pty: a NUL in the command");
            return ExitCode::from(2);
        };
        let mut ptrs: Vec<*const c_char> = argv.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(std::ptr::null());

        let mut master: c_int = -1;
        let ws = Winsize { rows, cols, xpixel: 0, ypixel: 0 };
        // SAFETY: forkpty writes the master's fd; the child only calls
        // async-signal-safe functions (execvp, write, _exit) before exec.
        let pid = unsafe { forkpty(&mut master, std::ptr::null_mut(), std::ptr::null(), &ws) };
        if pid < 0 {
            eprintln!("kiri-hub pty: forkpty: {}", std::io::Error::last_os_error());
            return ExitCode::FAILURE;
        }
        if pid == 0 {
            // SAFETY: in the child, before exec: argv lives until execvp.
            unsafe {
                execvp(ptrs[0], ptrs.as_ptr());
                let msg = b"kiri-hub pty: cannot run the command\r\n";
                write(2, msg.as_ptr().cast(), msg.len());
                _exit(127);
            }
        }

        // SAFETY: master is ours; the duplicate is for the reading thread.
        let (mut to_term, mut from_term) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(dup(master))) };
        let (done_tx, done_rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 65536];
            let mut out = std::io::stdout().lock();
            // The read fails (EIO) once the command's side is closed.
            while let Ok(n) = from_term.read(&mut buf) {
                if n == 0 || frame(&mut out, &buf[..n]).is_err() {
                    break;
                }
            }
            let _ = done_tx.send(());
        });
        std::thread::spawn(move || {
            let mut input = std::io::stdin().lock();
            let mut len = [0u8; 4];
            while input.read_exact(&mut len).is_ok() {
                let mut data = vec![0u8; u32::from_be_bytes(len) as usize];
                if input.read_exact(&mut data).is_err() {
                    break;
                }
                match data.split_first() {
                    Some((0, typed)) => {
                        if to_term.write_all(typed).is_err() {
                            break;
                        }
                    }
                    Some((1, s)) if s.len() == 4 => size(master, u16::from_be_bytes([s[0], s[1]]), u16::from_be_bytes([s[2], s[3]])),
                    _ => {}
                }
            }
            // The hub is gone: hang up the command's session.
            // SAFETY: plain signals to the child and its process group.
            unsafe {
                kill(-pid, SIGHUP);
                kill(pid, SIGHUP);
            }
        });

        let mut status: c_int = 0;
        // SAFETY: pid is our child.
        while unsafe { waitpid(pid, &mut status, 0) } < 0 {
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                return ExitCode::FAILURE;
            }
        }
        // What it printed last, before going.
        let _ = done_rx.recv_timeout(Duration::from_secs(1));
        let code = if status & 0x7f == 0 { (status >> 8) & 0xff } else { 128 + (status & 0x7f) };
        ExitCode::from(code as u8)
    }
}
