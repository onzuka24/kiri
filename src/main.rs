use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crossterm::event::{self, DisableBracketedPaste, DisableFocusChange, EnableBracketedPaste, EnableFocusChange, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor::SetCursorStyle, execute};

#[cfg(feature = "ime")]
use kiri::builtin::ime::Ime;
use kiri::editor::Editor;
use kiri::key::Key;
use kiri::{render, rpc, server};

const USAGE: &str = "usage: kiri [options] [+N] [file ...]
  -o / -O           open one window per file, stacked / side by side
  -p                open one tab page per file
  -c <cmd>          run an Ex command after loading files (repeatable)
  --keys <keys>     feed keys in Vim notation after loading (e.g. 'ggdG<Esc>')
  --clean           do not load ~/.config/kiri/kirirc
  -u <file>         load this file instead of the kirirc (-u NONE: nothing)
  --headless        no UI: run -c/--keys then exit (messages go to stderr)
  --embed           no UI: JSON-lines RPC on stdin/stdout
  -l, --listen <sock>  interactive UI plus JSON-lines RPC on a Unix socket
                    (made there; a file at that path is never replaced)
  --status          show the agents, the fog and the lookouts of a session
  --socket <sock>   the session for --status and --input-for
                    (default: $KIRI_SOCKET, else the one for this directory)
  --input-for <id>  be the input line of a Ghostty grid's cell, sending to split <id>
  --new             a kiri of its own: with $KIRI_SOCKET (in a split of a kiri),
                    `kiri {files}` opens them in that kiri and waits till they close
  -h, --help        show this help
  -V, --version     show version";

#[derive(Debug, Default, PartialEq)]
struct Args {
    files: Vec<PathBuf>,
    cmds: Vec<String>,
    keys: Vec<String>,
    clean: bool,
    /// `-u {file}`: read instead of the kirirc (also with `--headless` and
    /// `--embed`, which do not read the kirirc).
    rc: Option<PathBuf>,
    headless: bool,
    embed: bool,
    listen: Option<PathBuf>,
    line: Option<usize>,
    /// `-o` / `-O`: one window per file, stacked (false) or side by side (true).
    split: Option<bool>,
    /// `-p`: one tab page per file.
    tabs: bool,
    /// `--status`: the status cell of the Ghostty grid (#103), not an editor.
    status: bool,
    /// `--socket`: the session `--status` reads (else found by directory).
    socket: Option<PathBuf>,
    /// `--input-for`: the input line of a cell of the Ghostty grid (#103),
    /// sending to this split; `--socket` is the editing kiri.
    input_for: Option<String>,
    /// An option was given (any but `+N` and `--`; `--new` says only this):
    /// a kiri of its own, even with `KIRI_SOCKET` (#108).
    own: bool,
}

/// Whether `kiri {files}` opens them in the kiri of `KIRI_SOCKET` (#108):
/// files (and `+N`) only. Any option asks for a kiri of its own, those
/// added later too (`--clean` is a test's or a script's kiri).
fn remote_files(a: &Args) -> bool {
    !a.files.is_empty() && !a.own
}

#[derive(Debug, PartialEq)]
enum Cli {
    Run(Args),
    /// `-h` / `-V`: print this and exit.
    Print(String),
}

/// `kiri 0.2.0 (8b563ed)`: the commit it was built from, with `-dirty` if
/// the sources had changes (#66, `build.rs`). Without git, the version alone.
fn version() -> String {
    match env!("KIRI_COMMIT") {
        "" => format!("kiri {}", env!("CARGO_PKG_VERSION")),
        c => format!("kiri {} ({c})", env!("CARGO_PKG_VERSION")),
    }
}

/// Parse the arguments (without the program name).
fn parse_args(argv: impl IntoIterator<Item = String>) -> Result<Cli, String> {
    let mut a = Args::default();
    let mut it = argv.into_iter();
    while let Some(s) = it.next() {
        if s.starts_with('-') && s != "--" {
            a.own = true;
        }
        match s.as_str() {
            "-h" | "--help" => return Ok(Cli::Print(USAGE.to_string())),
            "-V" | "--version" => return Ok(Cli::Print(version())),
            "-c" => a.cmds.push(it.next().ok_or("-c needs an argument")?),
            "--keys" => a.keys.push(it.next().ok_or("--keys needs an argument")?),
            "-u" => match it.next().ok_or("-u needs an argument")? {
                f if f == "NONE" || f == "NORC" => a.clean = true,
                f => a.rc = Some(f.into()),
            },
            "--clean" => {
                a.clean = true;
            }
            "--headless" => a.headless = true,
            "-o" => a.split = Some(false),
            "-O" => a.split = Some(true),
            "-p" => a.tabs = true,
            "--embed" => a.embed = true,
            "-l" | "--listen" => a.listen = Some(it.next().ok_or(format!("{s} needs a socket path"))?.into()),
            "--status" => a.status = true,
            "--socket" => a.socket = Some(it.next().ok_or("--socket needs a socket path")?.into()),
            "--input-for" => a.input_for = Some(it.next().ok_or("--input-for needs the id of a Ghostty split")?),
            "--new" => {}
            "--" => a.files.extend(it.by_ref().map(PathBuf::from)),
            _ if s.starts_with('+') => a.line = Some(s[1..].parse().unwrap_or(usize::MAX)),
            _ if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option: {s}\n{USAGE}")),
            _ => a.files.push(s.into()),
        }
    }
    Ok(Cli::Run(a))
}

fn load_config(ed: &mut Editor) {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    let Some(path) = dir.map(|d| d.join("kiri").join("kirirc")) else { return };
    if path.exists() {
        source(ed, &path);
    }
}

fn source(ed: &mut Editor, path: &std::path::Path) {
    if let Err(e) = ed.source(path) {
        ed.error(e);
    }
}

fn setup(a: &Args, ed: &mut Editor) {
    if let Some(rc) = &a.rc {
        source(ed, rc);
    } else if !a.clean && !a.headless && !a.embed {
        load_config(ed);
    }
    // An error in the kirirc stays on screen: the "file read" messages
    // below must not hide it.
    let rc_error = ed.msg.clone().filter(|(_, is_error)| *is_error);
    // In order, so buffer i is file i (the first one reuses the empty buffer).
    for f in &a.files {
        if let Err(e) = ed.open(f) {
            ed.error(e);
        }
    }
    if rc_error.is_some() {
        ed.msg = rc_error;
    }
    let n = a.files.len();
    if let (Some(vertical), true) = (a.split, n > 1) {
        // New windows go above / left: split for the last file first.
        ed.switch_buffer(n - 1);
        for i in (0..n - 1).rev() {
            if let Err(e) = ed.split_window(vertical, Some(i), None) {
                ed.error(e);
                break;
            }
        }
    } else if n > 1 {
        ed.switch_buffer(0);
        if a.tabs {
            for i in 1..n {
                ed.tab_for_buffer(i);
            }
            ed.goto_tab(0);
        }
    }
    if let Some(l) = a.line {
        ed.run_ex(&format!("{}", l.min(ed.buf().line_count())));
    }
    for c in &a.cmds {
        ed.run_ex(c);
        if ed.quit {
            return;
        }
    }
    for k in &a.keys {
        ed.feed_str(k);
    }
}

fn to_key(k: KeyEvent) -> Option<Key> {
    if k.kind == KeyEventKind::Release {
        return None;
    }
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    Some(match k.code {
        KeyCode::Char(c) if ctrl => match c {
            '[' => Key::Esc,
            ' ' | '@' => return None,
            c => Key::Ctrl(c.to_ascii_lowercase()),
        },
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Esc => Key::Esc,
        KeyCode::Enter => Key::Enter,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => Key::BackTab,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        _ => return None,
    })
}

enum Msg {
    Term(Event),
    Server(server::Request),
    /// Work on another thread is done (lint #16, the file finder #33).
    Wake,
}

/// A build without the ime feature (#57) switches nothing.
#[cfg(not(feature = "ime"))]
#[derive(Default)]
struct Ime {}

#[cfg(not(feature = "ime"))]
impl Ime {
    fn refresh(&mut self, _: &kiri::settings::Settings, _: kiri::editor::Mode) {}
    fn mode_changed(&mut self, _: &kiri::settings::Settings, _: kiri::editor::Mode, _: kiri::editor::Mode) {}
}

fn restore_terminal() {
    let mut out = io::stdout();
    let _ = execute!(out, DisableBracketedPaste, DisableFocusChange, SetCursorStyle::DefaultUserShape, LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
}

/// The sockets this kiri listens on (`--listen`, `:Listen`): removed when
/// it quits.
type Ends = std::sync::Arc<std::sync::Mutex<Vec<server::Listening>>>;

/// Let `:Listen` listen (#108): what comes through the socket goes to the
/// screen's loop, through `tx`.
fn listener(ed: &mut Editor, tx: &mpsc::Sender<Msg>, ends: &Ends) {
    let (tx, ends) = (tx.clone(), ends.clone());
    ed.listener = Some(Box::new(move |p: &std::path::Path| {
        let l = server::listen(p, tx.clone(), Msg::Server).map_err(|e| e.to_string())?;
        if let Ok(mut ends) = ends.lock() {
            ends.push(l);
        }
        Ok(())
    }));
}

fn run_tui(mut ed: Editor, tx: mpsc::Sender<Msg>, rx: mpsc::Receiver<Msg>, ends: Ends) -> io::Result<()> {
    ed.has_screen = true;
    terminal::enable_raw_mode()?;
    let mut out = io::BufWriter::with_capacity(1 << 16, io::stdout());
    execute!(out, EnterAlternateScreen, EnableBracketedPaste)?;
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        hook(info);
    }));
    {
        let tx = tx.clone();
        thread::spawn(move || {
            while let Ok(ev) = event::read() {
                if tx.send(Msg::Term(ev)).is_err() {
                    break;
                }
            }
        });
    }

    {
        // Called by a thread of a feature only once that feature is used.
        let tx = tx.clone();
        ed.waker = Some(std::sync::Arc::new(move || {
            let _ = tx.send(Msg::Wake);
        }));
    }
    let mut term = render::Terminal::default();
    let mut hub = server::Hub::default();
    // The input source (#57): focus events are asked for only while
    // 'imeauto' or 'gaslight' (#39) is on, and nothing is switched before
    // the first frame.
    let mut ime = Ime::default();
    let (mut focus, mut started) = (false, false);
    // The terminal has the focus (known while focus events are asked for):
    // the fog drifts only then (#171).
    let mut focused = true;
    let res = (|| -> io::Result<()> {
        loop {
            let (w, h) = terminal::size()?;
            let (w, h) = (w as usize, h as usize);
            ed.resize(w, h);
            #[cfg(feature = "preview")]
            kiri::builtin::preview::refresh(&mut ed);
            // Pictures (#34): the terminal gets them before the frame that
            // draws their placeholders.
            #[cfg(feature = "image")]
            io::Write::write_all(&mut out, kiri::builtin::picture::prepare(&mut ed).as_bytes())?;
            let frame = render::build(&ed, w, h);
            term.draw(&mut out, &frame)?;
            if ed.quit {
                return Ok(());
            }
            if ((cfg!(feature = "ime") && ed.set.imeauto) || (cfg!(feature = "gaslight") && ed.set.gaslight)) != focus {
                focus = !focus;
                if focus {
                    execute!(out, EnableFocusChange)?;
                } else {
                    execute!(out, DisableFocusChange)?;
                }
            }
            if !started {
                started = true;
                ime.refresh(&ed.set, ed.mode);
            }
            // Keys that may become a longer mapping wait 'timeoutlen' for
            // the rest, then run as they are.
            let first = if ed.keys_waiting() && ed.set.timeout {
                match rx.recv_timeout(Duration::from_millis(ed.set.timeoutlen as u64)) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let before = ed.mode;
                        ed.flush_keys();
                        #[cfg(feature = "fogofwar")]
                        kiri::builtin::fogofwar::seen(&mut ed);
                        ime.mode_changed(&ed.set, before, ed.mode);
                        #[cfg(feature = "claude")]
                        kiri::builtin::claude::after(&mut ed);
                        #[cfg(feature = "lsp")]
                        kiri::builtin::lsp::after(&mut ed);
                        hub.notify(&ed);
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                }
            } else if term.drifting() && (focused || !focus) {
                // A picture of fog drifts (#171): moved ten times a second
                // (the picture only), till something comes.
                loop {
                    match rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(m) => break m,
                        Err(mpsc::RecvTimeoutError::Timeout) => term.drift(&mut out)?,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                    }
                }
            } else {
                let Ok(m) = rx.recv() else { return Ok(()) };
                m
            };
            let mut batch = vec![first];
            batch.extend(rx.try_iter());
            for m in batch {
                let before = ed.mode;
                // What the person does, as opposed to agents (#41).
                #[cfg(feature = "fogofwar")]
                let person = matches!(m, Msg::Term(_));
                match m {
                    Msg::Term(Event::Key(k)) => {
                        if let Some(k) = to_key(k) {
                            ed.handle_key(k);
                        }
                    }
                    Msg::Term(Event::Paste(s)) => ed.paste(&s),
                    Msg::Term(Event::Resize(..)) => term.invalidate(),
                    Msg::Term(Event::FocusLost) => focused = false,
                    Msg::Term(Event::FocusGained) => {
                        focused = true;
                        ime.refresh(&ed.set, ed.mode);
                        #[cfg(feature = "gaslight")]
                        kiri::builtin::gaslight::focus(&mut ed);
                    }
                    Msg::Term(_) => {}
                    Msg::Server(req) => hub.handle(&mut ed, req),
                    Msg::Wake => ed.take_background(),
                }
                #[cfg(feature = "fogofwar")]
                if person {
                    kiri::builtin::fogofwar::seen(&mut ed);
                }
                ime.mode_changed(&ed.set, before, ed.mode);
                if ed.quit {
                    break;
                }
            }
            // The selection to Claude Code, a diff's tab page closed (#17).
            #[cfg(feature = "claude")]
            kiri::builtin::claude::after(&mut ed);
            // The language servers get their buffers and the changes (#143).
            #[cfg(feature = "lsp")]
            kiri::builtin::lsp::after(&mut ed);
            hub.notify(&ed);
        }
    })();
    let _ = io::Write::write_all(&mut out, term.clear_fog().as_bytes());
    #[cfg(feature = "image")]
    {
        let _ = io::Write::write_all(&mut out, kiri::builtin::picture::quit(&mut ed).as_bytes());
        let _ = io::Write::flush(&mut out);
    }
    restore_terminal();
    // The Ghostty split closes with kiri, as with its input line (#91).
    #[cfg(feature = "ghostty")]
    kiri::builtin::ghostty::quit(&mut ed);
    // Claude Code's connections close, its lock file goes (#17).
    #[cfg(feature = "claude")]
    kiri::builtin::claude::quit(&mut ed);
    // The language servers are told to stop (#143).
    #[cfg(feature = "lsp")]
    kiri::builtin::lsp::quit(&mut ed);
    #[cfg(feature = "brainfog")]
    kiri::builtin::brainfog::quit(&mut ed);
    if let Ok(mut ends) = ends.lock() {
        ends.drain(..).for_each(server::Listening::end);
    }
    res
}

fn run_embed(mut ed: Editor) -> io::Result<()> {
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(resp) = rpc::handle_line(&mut ed, &line) {
            writeln!(out, "{resp}")?;
            out.flush()?;
        }
        if ed.quit {
            break;
        }
    }
    Ok(())
}

fn main() {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Cli::Run(a)) => a,
        Ok(Cli::Print(s)) => {
            println!("{s}");
            return;
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if args.status {
        // No editor and no kirirc: it only reads the session.
        #[cfg(feature = "ghostty")]
        let res = kiri::builtin::status::run(args.socket);
        #[cfg(not(feature = "ghostty"))]
        let res: io::Result<()> = Err(io::Error::other("--status is not in this build of kiri (feature ghostty)"));
        if let Err(e) = res {
            eprintln!("kiri: {e}");
            std::process::exit(1);
        }
        return;
    }
    // `KIRI_SOCKET` is the socket of the kiri that started this one (#108),
    // in one of its Ghostty splits say. `kiri {files}` there opens them in
    // that kiri, unless it is gone. What this kiri starts (`:!`, `:make`,
    // its own splits) is told its own socket once it listens
    // (`server::listen`), and none before: not the one this kiri was given.
    // Removed before any thread starts.
    let inherited = std::env::var_os("KIRI_SOCKET").filter(|s| !s.is_empty()).map(PathBuf::from);
    std::env::remove_var("KIRI_SOCKET");
    let screen = !args.headless && !args.embed;
    if screen && !io::IsTerminal::is_terminal(&io::stdout()) {
        eprintln!("kiri: stdout is not a terminal (use --headless or --embed)");
        std::process::exit(2);
    }
    if let Some(sock) = inherited.as_ref().filter(|_| remote_files(&args)) {
        if let Ok(s) = server::connect(sock) {
            if let Err(e) = server::remote(s, sock, &args.files, args.line) {
                eprintln!("kiri: {}: {e}", sock.display());
                std::process::exit(1);
            }
            return;
        }
    }
    let mut ed = Editor::new();
    let (tx, rx) = mpsc::channel::<Msg>();
    let ends = Ends::default();
    if screen {
        listener(&mut ed, &tx, &ends);
        if let Some(p) = &args.listen {
            if let Err(e) = ed.listen(Some(&p.to_string_lossy())) {
                eprintln!("kiri: {e}");
                std::process::exit(1);
            }
        }
    }
    // Where the files were left (#40): only for the person at the screen,
    // and not with `--clean` (as Neovim's ShaDa).
    #[cfg(feature = "brainfog")]
    if !args.clean && !args.headless && !args.embed {
        ed.brainfog.dir = Some(kiri::undo::state_dir());
    }
    if args.headless || args.embed {
        ed.regs.no_clipboard = true;
    } else if let Ok((w, h)) = terminal::size() {
        // Size the layout before `-o` / `-O` and `-c` split windows.
        ed.resize(w as usize, h as usize);
    }
    setup(&args, &mut ed);
    // The Ghostty grid (#103): a cell's input line, or the editing kiri
    // whose socket the cells' kiris are given.
    #[cfg(feature = "ghostty")]
    {
        if let Some(id) = &args.input_for {
            kiri::builtin::grid::fit_input();
            kiri::builtin::grid::input_for(&mut ed, id, args.socket.clone().or(inherited), std::env::var("KIRI_CELL").ok());
        }
    }
    #[cfg(not(feature = "ghostty"))]
    if args.input_for.is_some() {
        eprintln!("kiri: --input-for is not in this build of kiri (feature ghostty)");
        std::process::exit(2);
    }

    if args.embed {
        if let Err(e) = run_embed(ed) {
            eprintln!("kiri: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.headless {
        if let Some((m, err)) = &ed.msg {
            eprintln!("{m}");
            if *err {
                std::process::exit(1);
            }
        }
        return;
    }
    if let Err(e) = run_tui(ed, tx, rx, ends) {
        eprintln!("kiri: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Result<Cli, String> {
        parse_args(s.iter().map(|x| x.to_string()))
    }

    fn run(s: &[&str]) -> Args {
        match args(s) {
            Ok(Cli::Run(a)) => a,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_options() {
        let a = run(&["-c", "set ts=4", "--keys", "dd", "-c", "w", "+3", "-O", "a.txt", "b.txt"]);
        assert_eq!(a.cmds, ["set ts=4", "w"]);
        assert_eq!(a.keys, ["dd"]);
        assert_eq!(a.line, Some(3));
        assert_eq!(a.split, Some(true));
        assert_eq!(a.files, [PathBuf::from("a.txt"), PathBuf::from("b.txt")]);
        // `+` alone means the last line; `-u NONE` reads no kirirc.
        assert_eq!(run(&["+"]).line, Some(usize::MAX));
        let a = run(&["-u", "NONE", "-o", "--headless", "--", "-x", "+1"]);
        assert!(a.clean && a.headless && a.rc.is_none());
        assert_eq!(run(&["--clean", "-u", "my.rc"]).rc, Some(PathBuf::from("my.rc")));
        assert_eq!(a.split, Some(false));
        assert_eq!(a.files, [PathBuf::from("-x"), PathBuf::from("+1")]);
        assert_eq!(run(&["--listen", "/tmp/s", "--embed"]).listen, Some(PathBuf::from("/tmp/s")));
        let a = run(&["--input-for", "A-1", "--socket", "/tmp/s"]);
        assert_eq!((a.input_for.as_deref(), a.socket), (Some("A-1"), Some(PathBuf::from("/tmp/s"))));
        let a = run(&["--status", "--socket", "/tmp/s"]);
        assert!(a.status && a.socket == Some(PathBuf::from("/tmp/s")));
    }

    /// `kiri {files}` under `KIRI_SOCKET` opens them in that kiri (#108):
    /// files and `+N` only: any option, `--new` and `--clean` too, is a kiri
    /// of its own.
    #[test]
    fn files_for_the_kiri_of_kiri_socket() {
        assert!(remote_files(&run(&["a.txt"])));
        assert!(remote_files(&run(&["+3", "a.txt", "b.txt"])));
        assert!(remote_files(&run(&["--", "-a.txt"])));
        assert!(!remote_files(&run(&[])));
        assert!(!remote_files(&run(&["+3"])));
        for other in [&["--new", "a"][..], &["--clean", "a"], &["-u", "NONE", "a"], &["-c", "q", "a"], &["--keys", "x", "a"], &["-O", "a", "b"], &["-p", "a"], &["-u", "rc", "a"], &["--headless", "a"], &["--embed", "a"], &["-l", "s", "a"]] {
            assert!(!remote_files(&run(other)), "{other:?}");
        }
    }

    #[test]
    fn rejects_bad_options() {
        assert!(args(&["--nope"]).unwrap_err().starts_with("unknown option: --nope"));
        assert_eq!(args(&["-c"]).unwrap_err(), "-c needs an argument");
        assert_eq!(args(&["--listen"]).unwrap_err(), "--listen needs a socket path");
        // `-l` is `--listen` (#110).
        assert_eq!(run(&["-l", "/tmp/s", "a.txt"]).listen, Some(PathBuf::from("/tmp/s")));
        assert_eq!(args(&["-l"]).unwrap_err(), "-l needs a socket path");
        assert_eq!(args(&["--input-for"]).unwrap_err(), "--input-for needs the id of a Ghostty split");
        assert_eq!(args(&["--socket"]).unwrap_err(), "--socket needs a socket path");
        assert_eq!(args(&["-h", "--nope"]), Ok(Cli::Print(USAGE.to_string())));
        assert!(matches!(args(&["-V"]), Ok(Cli::Print(v)) if v.starts_with("kiri ")));
    }

    #[test]
    fn version_names_the_commit() {
        let v = version();
        assert_eq!(args(&["--version"]), Ok(Cli::Print(v.clone())));
        let rest = v.strip_prefix(&format!("kiri {}", env!("CARGO_PKG_VERSION"))).unwrap();
        // The tests run in the checkout (`git` is on the PATH for `:Git`
        // too), so the commit is there: a short hash, maybe `-dirty`.
        if std::path::Path::new(".git").exists() {
            let commit = rest.strip_prefix(" (").and_then(|r| r.strip_suffix(')')).unwrap_or_else(|| panic!("{v}"));
            let hash = commit.strip_suffix("-dirty").unwrap_or(commit);
            assert!(hash.len() >= 7 && hash.chars().all(|c| c.is_ascii_hexdigit()), "{v}");
        } else {
            assert_eq!(rest, "");
        }
    }

    /// Files in a fresh directory; returns their paths.
    fn files(names: &[(&str, &str)]) -> Vec<PathBuf> {
        let dir = std::env::temp_dir().join(format!("kiri-main-{}-{}", std::process::id(), names[0].0));
        std::fs::create_dir_all(&dir).unwrap();
        names
            .iter()
            .map(|(n, text)| {
                let p = dir.join(n);
                std::fs::write(&p, text).unwrap();
                p
            })
            .collect()
    }

    fn start(a: &Args) -> Editor {
        let mut ed = Editor::new();
        setup(a, &mut ed);
        ed
    }

    #[test]
    fn opens_files_in_order() {
        let f = files(&[("one", "1\n"), ("two", "2\n2\n2\n")]);
        let ed = start(&Args { files: f.clone(), clean: true, ..Default::default() });
        // Like Vim: buffer 1 is the first file and is shown first.
        assert_eq!(ed.bufs.len(), 2);
        assert_eq!(ed.buf().path.as_ref(), Some(&f[0]));
        assert_eq!(ed.bufs[1].path.as_ref(), Some(&f[1]));
        assert_eq!(ed.wins.len(), 1);
    }

    #[test]
    fn one_window_per_file() {
        let f = files(&[("o1", "1\n"), ("o2", "2\n"), ("o3", "3\n")]);
        for vertical in [false, true] {
            let ed = start(&Args { files: f.clone(), clean: true, split: Some(vertical), ..Default::default() });
            // Top (or left) to bottom (or right): file 1, 2, 3; the first is active.
            let shown: Vec<usize> = ed.layout.ids().into_iter().map(|id| ed.win_state(id).0).collect();
            assert_eq!(shown, [0, 1, 2]);
            assert_eq!(ed.win, ed.layout.ids()[0]);
            let rects = ed.rects();
            assert_eq!(rects[1].1.x > 0, vertical);
        }
    }

    #[test]
    fn line_commands_and_keys() {
        let f = files(&[("l1", "a\nb\nc\nd\n")]);
        let a = Args { files: f, clean: true, line: Some(3), cmds: vec!["s/c/C/".into()], keys: vec!["x".into()], ..Default::default() };
        let ed = start(&a);
        // `+3` goes to line 3, `-c` runs there, then `--keys`.
        assert_eq!(ed.buf().contents(), "a\nb\n\nd\n");
        assert_eq!(ed.buf().cursor.line, 2);
        // Past the end (`+` alone): the last line.
        let f = files(&[("l2", "a\nb\n")]);
        let ed = start(&Args { files: f, clean: true, line: Some(usize::MAX), ..Default::default() });
        assert_eq!(ed.buf().cursor.line, 1);
    }
}
