//! The status cell of the Ghostty grid (#103): `kiri --status`. A small
//! kiri with no buffer and no kirirc: it connects to the editing kiri's
//! socket as a `viewer` and draws, as text, the agents by cell (with the
//! state Claude Code's hooks tell, #104), the deep fog (#75, #88), the
//! lookouts' problems (#102) and the connections' notes (#256). It only reads. It draws again when
//! `agents_changed` or `changed` comes, and once a second for the idle
//! seconds (only the rows that changed reach the terminal).

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use serde_json::{json, Value};
use unicode_width::UnicodeWidthStr;

use crate::buffer::char_width;
use crate::builtin::highlight::{truecolor_default, Highlights, Hl, Palette};
use crate::render::{Frame, Terminal};
use crate::server;

/// The least time between two `fog` questions while there is a fog: kiri
/// diffs every buffer to answer (as the hub's window does, hub/).
const FOG_EVERY: Duration = Duration::from_secs(2);

/// What the cell shows: the last answers of `agents` and `fog`.
#[derive(Default)]
pub struct Status {
    /// The `agents` answer, or the list of the last `agents_changed`.
    pub agents: Vec<Value>,
    /// The `fog` answer: `deepfog`, `files`, and `members` once sessions
    /// have joined the fog.
    pub fog: Value,
    /// The editing kiri's working directory: paths under it are shown
    /// relative to it.
    pub cwd: Option<String>,
}

/// A state of #104 (`server::AGENT_STATES`) that waits for the person:
/// to allow a tool, or for the next prompt. The status line's `!N` counts
/// the same ones.
pub fn waits(state: &str) -> bool {
    matches!(state, "permission" | "reply")
}

/// Whether a row of `agents` is a lookout's (#102). A kiri started before
/// #188 and still running says `ghost`: this one may be newer than the
/// session it watches.
fn is_lookout(a: &Value) -> bool {
    matches!(a["role"].as_str(), Some("lookout" | "ghost"))
}

/// One part of a line, drawn with a group.
type Line = Vec<(String, Hl)>;

impl Status {
    /// The agents to show, with the lookouts and residents (not the
    /// viewers): by cell, then the rest as they came.
    fn rows(&self) -> Vec<&Value> {
        let mut rows: Vec<&Value> = self.agents.iter().filter(|a| a["role"] != "viewer").collect();
        rows.sort_by_key(|a| {
            let c = cell(a);
            (c.as_deref().and_then(|c| c.parse::<u64>().ok()).unwrap_or(u64::MAX), c.is_none(), c, a["connection"].as_u64().unwrap_or(u64::MAX))
        });
        rows
    }

    pub fn waiting(&self) -> usize {
        self.rows().iter().filter(|a| a["state"].as_str().is_some_and(waits)).count()
    }

    fn rel<'a>(&self, path: &'a str) -> &'a str {
        let Some(cwd) = &self.cwd else { return path };
        path.strip_prefix(cwd.as_str()).and_then(|p| p.strip_prefix('/')).unwrap_or(path)
    }

    /// The lines to draw, for width `w`; the idle seconds have grown by
    /// `age` since the list came.
    fn lines(&self, w: usize, age: f64) -> Vec<Line> {
        let rows = self.rows();
        let mut head: Line = vec![(format!("agents {}", rows.iter().filter(|a| a["role"] == "agent").count()), Hl::Title)];
        let waiting = self.waiting();
        if waiting > 0 {
            head.push(("  ".into(), Hl::Normal));
            head.push((format!("!{waiting}"), Hl::ErrorMsg));
        }
        let in_fog = self.fog["deepfog"] == true;
        if in_fog {
            let fog = match self.fog["members"].as_u64() {
                Some(n) => format!("[fog {n}]"),
                None => "[fog]".into(),
            };
            head.push(("  ".into(), Hl::Normal));
            head.push((fog, Hl::KiriDeepFog));
        }
        // The connections' notes first (#256; the hub's is the task of this
        // kiri's project), a line each: viewers' too.
        let mut out: Vec<Line> = self.agents.iter().filter_map(|a| a["note"].as_str()).map(|n| vec![(fit(n, w), Hl::Title)]).collect();
        out.push(head);
        if rows.is_empty() {
            out.push(vec![("no agents".into(), Hl::Comment)]);
        }
        // `cell name state file idle`, the file taking what is left.
        // A lookout and a resident (a person in the hub's editor, #157) say
        // what they are: neither is counted among the agents.
        let state = |a: &Value| {
            a["state"].as_str().map(str::to_string).unwrap_or_else(|| match a["role"].as_str() {
                _ if is_lookout(a) => "lookout".into(),
                Some("resident") => "resident".into(),
                _ => "-".into(),
            })
        };
        let cw = rows.iter().map(|a| cell(a).map_or(1, |c| c.width())).max().unwrap_or(0).clamp(2, 6);
        let nw = rows.iter().map(|a| name(a).width()).max().unwrap_or(0).clamp(4, 16);
        let sw = rows.iter().map(|a| state(a).width()).max().unwrap_or(1);
        let fw = w.saturating_sub(cw + nw + sw + 8);
        for a in &rows {
            let st = state(a);
            let hl = if waits(&st) { Hl::ErrorMsg } else { Hl::Normal };
            let file = a["file"].as_str().map_or("", |f| self.rel(f));
            // A session whose bridge has not connected: since its state came.
            let idle = a["idle_s"].as_f64().or(a["state_s"].as_f64()).map_or(String::new(), |s| ago(s + age));
            let c = fit(&cell(a).unwrap_or_else(|| "-".into()), cw);
            out.push(vec![
                (" ".repeat(cw.saturating_sub(c.width())) + &c + " ", hl),
                (pad(&fit(&name(a), nw), nw) + " ", hl),
                (pad(&st, sw) + " ", hl),
                (pad(&fit_left(file, fw), fw), Hl::Normal),
                (format!(" {idle:>4}"), Hl::Comment),
            ]);
        }
        if in_fog {
            let files = self.fog["files"].as_array().map_or(&[][..], |f| f.as_slice());
            out.push(Vec::new());
            let n = files.len();
            let head = if n == 0 { "fog: nothing changed yet".into() } else { format!("fog: {n} file{} changed", if n == 1 { "" } else { "s" }) };
            out.push(vec![(head, Hl::Title)]);
            for f in files {
                let path = f["path"].as_str().map_or("[No Name]", |p| self.rel(p));
                let (add, del) = (format!("+{}", f["added"].as_u64().unwrap_or(0)), format!("-{}", f["removed"].as_u64().unwrap_or(0)));
                let room = w.saturating_sub(add.len() + del.len() + 4);
                out.push(vec![("  ".into(), Hl::Normal), (add, Hl::Added), (" ".into(), Hl::Normal), (del, Hl::Removed), (" ".into(), Hl::Normal), (fit_left(path, room), Hl::Normal)]);
            }
        }
        for g in rows.iter().filter(|a| is_lookout(a)) {
            let items = g["report"].as_array().map_or(&[][..], |r| r.as_slice());
            out.push(Vec::new());
            let n = items.len();
            let head = match n {
                0 => format!("{}: no problems", name(g)),
                1 => format!("{}: 1 problem", name(g)),
                n => format!("{}: {n} problems", name(g)),
            };
            out.push(vec![(head, Hl::Title)]);
            for it in items {
                let (mark, hl) = match it["severity"].as_str() {
                    Some("warning") => ("W", Hl::KiriSignWarning),
                    Some("info") => ("I", Hl::KiriSignInfo),
                    _ => ("E", Hl::KiriSignError),
                };
                let mut at = it["path"].as_str().map(|p| self.rel(p).to_string()).unwrap_or_default();
                for k in ["line", "col"] {
                    if let Some(n) = it[k].as_u64().filter(|_| !at.is_empty()) {
                        at += &format!(":{n}");
                    }
                }
                let text = it["text"].as_str().unwrap_or("");
                let mut line = vec![("  ".into(), Hl::Normal), (mark.into(), hl), (" ".into(), Hl::Normal)];
                if !at.is_empty() {
                    line.push((at + " ", Hl::Comment));
                }
                line.push((text.into(), Hl::Normal));
                out.push(line);
            }
        }
        out
    }

    /// The cell's screen, `w` x `h`. Lines that do not fit end in a count
    /// of the ones left out.
    pub fn frame(&self, w: usize, h: usize, pal: &Palette, age: f64) -> Frame {
        let lines = self.lines(w, age);
        let mut f = Frame::new(w, h, pal.full(Hl::Normal));
        for (y, line) in lines.iter().take(h).enumerate() {
            if lines.len() > h && y + 1 == h {
                f.text_until(0, y, &format!("… {} more", lines.len() - y), pal.full(Hl::Comment), w);
                break;
            }
            let mut x = 0;
            for (s, hl) in line {
                x = f.text_until(x, y, s, pal.full(*hl), w);
            }
        }
        f.cursor = (0, h.saturating_sub(1));
        f
    }
}

/// The cell an agent was started in (`KIRI_CELL`, #103 and #104).
fn cell(a: &Value) -> Option<String> {
    match &a["cell"] {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The name it said; else its connection, or the kind and process of a
/// session whose bridge has not connected yet (`claude 4242`). An agent
/// that is not Claude Code says its kind after its name (#167).
fn name(a: &Value) -> String {
    let kind = a["agent"].as_str();
    let named = match (a["name"].as_str(), a["connection"].as_u64(), a["agent_pid"].as_u64()) {
        (Some(n), _, _) => n.to_string(),
        (None, Some(c), _) => format!("#{c}"),
        (None, None, Some(p)) => return format!("{} {p}", kind.unwrap_or("agent")),
        (None, None, None) => return kind.unwrap_or("agent").into(),
    };
    match kind {
        Some(k) if k != "claude" => format!("{named} {k}"),
        _ => named,
    }
}

fn ago(s: f64) -> String {
    let s = s.max(0.0) as u64;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        _ => format!("{}h", s / 3600),
    }
}

/// `s` cut to `width` columns, with `…` where it was cut.
fn fit(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in s.chars() {
        let cw = char_width(c, 0, 1).max(1);
        if used + cw > width {
            break;
        }
        used += cw;
        out.push(c);
    }
    out + if width > 0 { "…" } else { "" }
}

/// `s` cut from the left (the end of a path is what tells it apart).
fn fit_left(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let mut out: Vec<char> = Vec::new();
    let mut used = 1;
    for c in s.chars().rev() {
        let cw = char_width(c, 0, 1).max(1);
        if used + cw > width {
            break;
        }
        used += cw;
        out.push(c);
    }
    let tail: String = out.into_iter().rev().collect();
    if width > 0 { format!("…{tail}") } else { tail }
}

fn pad(s: &str, width: usize) -> String {
    format!("{s}{}", " ".repeat(width.saturating_sub(s.width())))
}

enum Msg {
    Line(Value),
    Gone,
    Term(Event),
}

/// The cell as it runs: what it shows, and what it has asked.
struct Live<W: Write> {
    st: Status,
    /// When `agents` came: its idle seconds grow from then.
    at: Instant,
    out: W,
    n: u64,
    asked: HashMap<u64, &'static str>,
    /// The fog changed (or may have): ask again, when `fog_ok` allows.
    fog_wanted: bool,
    fog_asking: bool,
    fog_last: Option<Instant>,
}

impl<W: Write> Live<W> {
    fn new(out: W) -> Live<W> {
        Live { st: Status::default(), at: Instant::now(), out, n: 0, asked: HashMap::new(), fog_wanted: true, fog_asking: false, fog_last: None }
    }

    fn ask(&mut self, method: &'static str, params: Value) -> io::Result<()> {
        self.n += 1;
        self.asked.insert(self.n, method);
        writeln!(self.out, "{}", json!({"id": self.n, "method": method, "params": params}))?;
        self.out.flush()
    }

    fn start(&mut self) -> io::Result<()> {
        self.ask("hello", json!({"name": "kiri status", "role": "viewer"}))?;
        self.ask("subscribe", json!({}))?;
        self.ask("agents", json!({}))?;
        self.ask_fog()
    }

    /// How long until the fog may be asked again (none: it needs not be).
    /// Without a fog the answer is cheap, so at once.
    fn fog_due(&self) -> Option<Duration> {
        if !self.fog_wanted || self.fog_asking {
            return None;
        }
        let since = self.fog_last.map_or(FOG_EVERY, |t| t.elapsed());
        Some(if self.st.fog["deepfog"] == true { FOG_EVERY.saturating_sub(since) } else { Duration::ZERO })
    }

    fn ask_fog(&mut self) -> io::Result<()> {
        if self.fog_due() == Some(Duration::ZERO) {
            self.fog_wanted = false;
            self.fog_asking = true;
            self.fog_last = Some(Instant::now());
            self.ask("fog", json!({}))?;
        }
        Ok(())
    }

    /// Take a line from kiri.
    fn take(&mut self, v: Value) {
        match v["method"].as_str() {
            Some("agents_changed") => {
                self.st.agents = v["params"]["agents"].as_array().cloned().unwrap_or_default();
                self.at = Instant::now();
                // The fog coming, going and its members come this way too.
                self.fog_wanted = true;
            }
            Some("changed") => {
                if self.st.fog["deepfog"] == true || v["params"]["deepfog"] == true {
                    self.fog_wanted = true;
                }
                if let Some(c) = v["params"]["cwd"].as_str() {
                    self.st.cwd = Some(c.to_string());
                }
            }
            _ => {
                let Some(method) = v["id"].as_u64().and_then(|id| self.asked.remove(&id)) else { return };
                let r = &v["result"];
                match method {
                    "agents" if r.is_object() => {
                        self.st.agents = r["agents"].as_array().cloned().unwrap_or_default();
                        self.at = Instant::now();
                    }
                    "subscribe" => self.st.cwd = r["cwd"].as_str().map(str::to_string),
                    "fog" => {
                        self.fog_asking = false;
                        if r.is_object() {
                            self.st.fog = r.clone();
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn restore() {
    let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
}

/// `kiri --status`: the session's socket is `socket`, or `KIRI_SOCKET`, or
/// the one for the working directory (`server::find_session`). Returns when the session
/// ends or `q` is typed; an error if there is no session.
pub fn run(socket: Option<PathBuf>) -> io::Result<()> {
    let sock = match socket {
        Some(s) => s,
        None => {
            let cwd = std::env::current_dir()?;
            server::find_session(&cwd).ok_or_else(|| io::Error::other(format!("no kiri --listen session for {}", cwd.display())))?
        }
    };
    let stream = server::connect(&sock).map_err(|e| io::Error::other(format!("{}: {e}", sock.display())))?;
    let (tx, rx) = mpsc::channel::<Msg>();
    let mut live = Live::new(stream.try_clone()?);
    {
        let tx = tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    if tx.send(Msg::Line(v)).is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send(Msg::Gone);
        });
    }
    live.start()?;
    terminal::enable_raw_mode()?;
    let mut out = io::BufWriter::with_capacity(1 << 14, io::stdout());
    execute!(out, EnterAlternateScreen)?;
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        hook(info);
    }));
    thread::spawn(move || {
        while let Ok(ev) = event::read() {
            if tx.send(Msg::Term(ev)).is_err() {
                break;
            }
        }
    });
    let pal = Highlights::default().palette(truecolor_default());
    let mut term = Terminal::default();
    let res = (|| -> io::Result<Option<&'static str>> {
        loop {
            live.ask_fog()?;
            let (w, h) = terminal::size()?;
            term.draw(&mut out, &live.st.frame(w as usize, h as usize, &pal, live.at.elapsed().as_secs_f64()))?;
            execute!(out, Hide)?;
            let wait = live.fog_due().unwrap_or(Duration::from_secs(1)).min(Duration::from_secs(1));
            let first = match rx.recv_timeout(wait) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            };
            for m in std::iter::once(first).chain(rx.try_iter()) {
                match m {
                    Msg::Line(v) => live.take(v),
                    Msg::Gone => return Ok(Some("the session ended")),
                    Msg::Term(Event::Key(k)) if k.kind != KeyEventKind::Release => {
                        let ctrl_c = k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL);
                        if k.code == KeyCode::Char('q') || ctrl_c {
                            return Ok(None);
                        }
                    }
                    Msg::Term(Event::Resize(..)) => term.invalidate(),
                    Msg::Term(_) => {}
                }
            }
        }
    })();
    restore();
    if let Ok(Some(why)) = res {
        eprintln!("kiri: {why}");
    }
    res.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kiri-status-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The session for a directory: the closest above it whose socket
    /// answers, the newest of equals.
    #[test]
    fn finds_the_session() {
        let d = dir("find");
        let (sessions, top, sub) = (d.join("sessions"), d.join("top"), d.join("top/sub/deeper"));
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        let listen = |name: &str| std::os::unix::net::UnixListener::bind(d.join(name)).unwrap();
        let (_a, _b, _c) = (listen("a.sock"), listen("b.sock"), listen("c.sock"));
        let write = |file: &str, cwd: &std::path::Path, sock: &str, started: u64| {
            let info = json!({"socket": d.join(sock), "cwd": cwd, "pid": 1, "started": started});
            std::fs::write(sessions.join(file), info.to_string()).unwrap();
        };
        write("1.json", &top, "a.sock", 10);
        write("2.json", &top, "b.sock", 20);
        assert_eq!(server::find_session_in(&sessions, &sub), Some(d.join("b.sock")), "the newest");
        // Closer wins over newer; a session whose socket is gone is skipped.
        write("3.json", &top.join("sub"), "c.sock", 5);
        write("4.json", &sub, "gone.sock", 30);
        assert_eq!(server::find_session_in(&sessions, &sub), Some(d.join("c.sock")));
        // Not under any session's directory.
        assert_eq!(server::find_session_in(&sessions, &d), None);
        assert_eq!(server::find_session_in(&d.join("none"), &sub), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// What it asks: `hello` as a viewer, `subscribe`, `agents`, `fog`;
    /// then the fog again when `agents_changed` comes, at once without a
    /// fog and every `FOG_EVERY` within one.
    #[test]
    fn asks_and_takes() {
        let mut l = Live::new(Vec::new());
        l.start().unwrap();
        let sent: Vec<Value> = String::from_utf8(std::mem::take(&mut l.out)).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect();
        let methods: Vec<&str> = sent.iter().map(|v| v["method"].as_str().unwrap()).collect();
        assert_eq!(methods, ["hello", "subscribe", "agents", "fog"]);
        assert_eq!(sent[0]["params"], json!({"name": "kiri status", "role": "viewer"}));
        l.take(json!({"id": 2, "result": {"cwd": "/w"}}));
        l.take(json!({"id": 3, "result": {"agents": [{"connection": 4, "role": "agent", "name": "a"}]}}));
        l.take(json!({"id": 4, "result": {"deepfog": true, "files": [], "members": 2}}));
        assert_eq!((l.st.cwd.as_deref(), l.st.agents.len(), &l.st.fog["members"]), (Some("/w"), 1, &json!(2)));
        assert_eq!(l.fog_due(), None, "nothing new");
        l.take(json!({"method": "agents_changed", "params": {"agents": []}}));
        assert!(l.st.agents.is_empty());
        let due = l.fog_due().unwrap();
        assert!(due > Duration::ZERO && due <= FOG_EVERY, "in a fog, not at once: {due:?}");
        l.ask_fog().unwrap();
        assert!(l.out.is_empty());
        l.fog_last = Some(Instant::now() - FOG_EVERY);
        l.ask_fog().unwrap();
        assert!(String::from_utf8_lossy(&l.out).contains("\"fog\""));
        assert_eq!(l.fog_due(), None, "asking");
        // An unknown answer, or one to nothing asked, changes nothing.
        l.take(json!({"id": 99, "result": {"agents": []}}));
        l.take(json!({"id": 5, "result": {"deepfog": false, "files": []}}));
        assert_eq!((l.st.fog["deepfog"].clone(), l.fog_due()), (json!(false), None));
        l.take(json!({"method": "changed", "params": {"deepfog": false, "cwd": "/w"}}));
        assert_eq!(l.fog_due(), None, "a change outside a fog asks nothing");
        l.take(json!({"method": "changed", "params": {"deepfog": true}}));
        assert_eq!(l.fog_due(), Some(Duration::ZERO), "the fog came: at once");
    }

    /// Through a real socket and hub: the cell is a viewer (not counted),
    /// hears of an agent that comes and joins the fog, and draws it.
    #[test]
    fn reads_a_session() {
        let path = std::env::temp_dir().join(format!("kiri-status-{}.sock", std::process::id()));
        let (tx, rx) = mpsc::channel::<server::Request>();
        server::spawn_listener(path.clone(), tx, |r| r).unwrap();
        let (count_tx, count_rx) = mpsc::channel::<usize>();
        thread::spawn(move || {
            let mut ed = crate::editor::Editor::new();
            let mut hub = server::Hub::default();
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if let Ok(req) = rx.recv_timeout(Duration::from_millis(20)) {
                    hub.handle(&mut ed, req);
                }
                hub.notify(&ed);
                if count_tx.send(ed.agents).is_err() {
                    break;
                }
            }
        });
        let stream = server::connect(&path).unwrap();
        let mut live = Live::new(stream.try_clone().unwrap());
        let (ltx, lrx) = mpsc::channel::<Value>();
        thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if ltx.send(serde_json::from_str(&line).unwrap()).is_err() {
                    break;
                }
            }
        });
        live.start().unwrap();
        let pump = |live: &mut Live<_>, done: &dyn Fn(&Status) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !done(&live.st) && Instant::now() < deadline {
                if let Ok(v) = lrx.recv_timeout(Duration::from_millis(50)) {
                    live.take(v);
                }
                live.fog_last = None;
                live.ask_fog().unwrap();
            }
            done(&live.st)
        };
        assert!(pump(&mut live, &|s| s.cwd.is_some() && s.agents.len() == 1 && s.fog["deepfog"] == false));
        assert_eq!((live.st.agents[0]["role"].as_str(), live.st.agents[0]["name"].as_str()), (Some("viewer"), Some("kiri status")));
        let mut agent = server::connect(&path).unwrap();
        writeln!(agent, r#"{{"id": 1, "method": "hello", "params": {{"name": "w1"}}}}"#).unwrap();
        writeln!(agent, r#"{{"id": 2, "method": "fog", "params": {{"join": true}}}}"#).unwrap();
        assert!(pump(&mut live, &|s| s.agents.iter().any(|a| a["name"] == "w1") && s.fog["members"] == 1));
        let deadline = Instant::now() + Duration::from_secs(5);
        while count_rx.recv_timeout(Duration::from_millis(100)) != Ok(1) {
            assert!(Instant::now() < deadline, "the agents' count is not 1");
        }
        let pal = Highlights::default().palette(false);
        let f = live.st.frame(40, 6, &pal, 0.0);
        assert_eq!(f.row_text(0).trim_end(), "agents 1  [fog 1]");
        assert!(f.row_text(1).starts_with(" - w1 "), "{}", f.row_text(1));
        drop(count_rx);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn fits() {
        assert_eq!(fit("worker-12345", 8), "worker-…");
        assert_eq!(fit_left("src/builtin/status.rs", 10), "…status.rs");
        assert_eq!(fit_left("日本語のファイル.md", 8), "…イル.md");
        assert_eq!(fit("abc", 3), "abc");
        assert_eq!((ago(5.4), ago(61.0), ago(7300.0)), ("5s".to_string(), "1m".to_string(), "2h".to_string()));
        assert_eq!(pad("ab", 4), "ab  ");
    }

    /// A lookout's row, and a ghost's from a kiri of before #188 (#102).
    #[test]
    fn lookouts() {
        assert!(is_lookout(&json!({"role": "lookout"})) && is_lookout(&json!({"role": "ghost"})));
        assert!(!is_lookout(&json!({"role": "agent"})) && !is_lookout(&json!({})));
    }
}
