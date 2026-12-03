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
kiri-hub pty [--cols N] [--rows N] -- COMMAND [ARG...]\n\
Open the kiri hub's window, starting the hub if it is not running.\n  \
DIR           a project: its kiri (started in the hub if none works there) in its desk\n  \
--background  start the hub in a session of its own, its log in a file\n  \
--no-open     print the URL only\n  \
--stop        stop the hub (not while a kiri it started has unsaved buffers)\n  \
--force       with --stop: stop it anyway, what is unsaved lost\n\
pty: run COMMAND on a pseudo-terminal for the hub, framed on stdin and stdout";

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
