use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread;

use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor::SetCursorStyle, execute};

use kiri::editor::Editor;
use kiri::key::Key;
use kiri::{render, rpc};

const USAGE: &str = "usage: kiri [options] [+N] [file ...]
  -o / -O           open one window per file, stacked / side by side
  -c <cmd>          run an Ex command after loading files (repeatable)
  --keys <keys>     feed keys in Vim notation after loading (e.g. 'ggdG<Esc>')
  --clean           do not load ~/.config/kiri/kirirc
  --headless        no UI: run -c/--keys then exit (messages go to stderr)
  --embed           no UI: JSON-lines RPC on stdin/stdout
  --listen <sock>   interactive UI plus JSON-lines RPC on a Unix socket
  -h, --help        show this help
  -V, --version     show version";

struct Args {
    files: Vec<PathBuf>,
    cmds: Vec<String>,
    keys: Vec<String>,
    clean: bool,
    headless: bool,
    embed: bool,
    listen: Option<PathBuf>,
    line: Option<usize>,
    /// `-o` / `-O`: one window per file, stacked (false) or side by side (true).
    split: Option<bool>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args { files: vec![], cmds: vec![], keys: vec![], clean: false, headless: false, embed: false, listen: None, line: None, split: None };
    let mut it = std::env::args().skip(1);
    while let Some(s) = it.next() {
        match s.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("kiri {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "-c" => a.cmds.push(it.next().ok_or("-c needs an argument")?),
            "--keys" => a.keys.push(it.next().ok_or("--keys needs an argument")?),
            "--clean" | "-u" => {
                if s == "-u" {
                    it.next();
                }
                a.clean = true;
            }
            "--headless" => a.headless = true,
            "-o" => a.split = Some(false),
            "-O" => a.split = Some(true),
            "--embed" => a.embed = true,
            "--listen" => a.listen = Some(it.next().ok_or("--listen needs a socket path")?.into()),
            "--" => a.files.extend(it.by_ref().map(PathBuf::from)),
            _ if s.starts_with('+') => a.line = Some(s[1..].parse().unwrap_or(usize::MAX)),
            _ if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option: {s}\n{USAGE}")),
            _ => a.files.push(s.into()),
        }
    }
    Ok(a)
}

fn load_config(ed: &mut Editor) {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    let Some(path) = dir.map(|d| d.join("kiri").join("kirirc")) else { return };
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    for (i, line) in text.lines().enumerate() {
        if let Err(e) = ed.exec_ex(line) {
            ed.error(format!("{}:{}: {e}", path.display(), i + 1));
            break;
        }
    }
}

fn setup(a: &Args, ed: &mut Editor) {
    if !a.clean && !a.headless && !a.embed {
        load_config(ed);
    }
    // In order, so buffer i is file i (the first one reuses the empty buffer).
    for f in &a.files {
        if let Err(e) = ed.open(f) {
            ed.error(e);
        }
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
    Rpc(String, Sender<String>),
    Subscribe(Sender<String>),
}

fn spawn_listener(path: PathBuf, tx: Sender<Msg>) -> io::Result<()> {
    use std::os::unix::net::UnixListener;
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            thread::spawn(move || {
                let Ok(mut writer) = stream.try_clone() else { return };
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
                    if tx.send(Msg::Rpc(line, otx.clone())).is_err() {
                        break;
                    }
                    if is_sub && tx.send(Msg::Subscribe(otx.clone())).is_err() {
                        break;
                    }
                }
            });
        }
    });
    Ok(())
}

fn restore_terminal() {
    let mut out = io::stdout();
    let _ = execute!(out, DisableBracketedPaste, SetCursorStyle::DefaultUserShape, LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
}

fn run_tui(mut ed: Editor, listen: Option<PathBuf>) -> io::Result<()> {
    let (tx, rx) = mpsc::channel::<Msg>();
    if let Some(p) = &listen {
        spawn_listener(p.clone(), tx.clone())?;
    }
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

    let mut term = render::Terminal::default();
    let mut subscribers: Vec<Sender<String>> = Vec::new();
    let mut last_seen = (usize::MAX, 0u64);
    let res = (|| -> io::Result<()> {
        loop {
            let (w, h) = terminal::size()?;
            let (w, h) = (w as usize, h as usize);
            ed.resize(w, h);
            let frame = render::build(&ed, w, h);
            term.draw(&mut out, &frame)?;
            if ed.quit {
                return Ok(());
            }
            let Ok(first) = rx.recv() else { return Ok(()) };
            let mut batch = vec![first];
            batch.extend(rx.try_iter());
            for m in batch {
                match m {
                    Msg::Term(Event::Key(k)) => {
                        if let Some(k) = to_key(k) {
                            ed.handle_key(k);
                        }
                    }
                    Msg::Term(Event::Paste(s)) => ed.paste(&s),
                    Msg::Term(Event::Resize(..)) => term.invalidate(),
                    Msg::Term(_) => {}
                    Msg::Rpc(line, reply) => {
                        if let Some(resp) = rpc::handle_line(&mut ed, &line) {
                            let _ = reply.send(resp);
                        }
                    }
                    Msg::Subscribe(s) => subscribers.push(s),
                }
                if ed.quit {
                    break;
                }
            }
            let seen = (ed.buf().id, ed.buf().version);
            if seen != last_seen && !subscribers.is_empty() {
                let n = rpc::notification(&ed);
                subscribers.retain(|s| s.send(n.clone()).is_ok());
            }
            last_seen = seen;
        }
    })();
    restore_terminal();
    if let Some(p) = &listen {
        let _ = std::fs::remove_file(p);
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
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let mut ed = Editor::new();
    if args.headless || args.embed {
        ed.regs.no_clipboard = true;
    } else if let Ok((w, h)) = terminal::size() {
        // Size the layout before `-o` / `-O` and `-c` split windows.
        ed.resize(w as usize, h as usize);
    }
    setup(&args, &mut ed);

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
    if !io::IsTerminal::is_terminal(&io::stdout()) {
        eprintln!("kiri: stdout is not a terminal (use --headless or --embed)");
        std::process::exit(2);
    }
    if let Err(e) = run_tui(ed, args.listen) {
        eprintln!("kiri: {e}");
        std::process::exit(1);
    }
}
