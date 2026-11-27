//! Programs to talk to (a shell, a REPL, `ssh`, `top`, Claude Code) in a
//! Ghostty split above kiri (#91). The split only shows them: kiri keeps
//! the focus, and what is written in the input line (`builtin::inputline`)
//! or sent with `:GhosttyRun` goes there through Ghostty's AppleScript. The
//! split scrolls with the mouse, or from the input line with Vim's keys for
//! scrolling (#114, `INPUT_KEYS`).
//!
//! Nothing is read or run before the first command. Then one thread runs
//! `osascript` (the script on its standard input), one script at a time;
//! keys typed while one runs go together in the next, so that the
//! pass-through mode keeps up. The scripts are made by plain functions
//! (`open_script`, `send_script`, `log_script`) that the tests check; the
//! tests run a stand-in for `osascript`, never the real one.
//!
//! The splits (this one and the grid's, #103) belong to the tab page they
//! were opened in (#119): in any other, kiri's terminal is zoomed to the
//! whole Ghostty window (`toggle_split_zoom`), and back there it is not.
//! Only "is the current tab page the owner" is looked at, when a key or an
//! Ex command is done (`follow_tab`), not each way of going to a tab page.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::buffer::{Buffer, Pos};
use crate::builtin::grid::{self, Step};
use crate::builtin::inputline::{self, Owner};
use crate::editor::{Editor, Mode, Waker};
use crate::key::{Builtin, Key};

/// What the thread is told to do.
#[derive(Debug)]
pub(crate) enum Job {
    /// Split kiri's terminal (the one on tty `tty`) and send to the new one;
    /// `sock` is this kiri's socket, for the split's `KIRI_SOCKET` (#108).
    Open { tty: String, sock: Option<PathBuf> },
    Send(Vec<Act>),
    /// Write the scrollback to a file and say where.
    Log,
    /// Close the split (its input line was closed, or kiri quits).
    Close,
    /// A script of the grid (#103, `builtin::grid`), and what it is for.
    Grid(String, Step),
}

/// One thing sent to the terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Text, as pasted (`input text`).
    Text(String),
    /// A key in Ghostty's name, with its modifiers (`send key`).
    Key(String, &'static str),
    /// One of Ghostty's actions on the terminal (`perform action`): the
    /// scrolling of #114.
    Action(String),
}

#[derive(Debug)]
enum Done {
    Opened(String),
    Sent,
    /// The terminal things went to is not there any more.
    Gone,
    Log(String),
    Failed { err: String, open: bool },
    Closed,
    Grid(Step, Result<String, String>),
}

/// The words of the error a script stops with when the terminal it looks
/// for is not one of Ghostty's.
pub(crate) const GONE: &str = "kiri: no such terminal in Ghostty";

/// The state: empty at start; `TERM_PROGRAM` and the tty are read at the
/// first command.
pub struct Ghostty {
    /// `TERM_PROGRAM`, once read.
    pub term: Option<String>,
    /// The tty of kiri's terminal, once read.
    pub tty: Option<String>,
    /// What runs the scripts (a stand-in in the tests).
    pub osascript: PathBuf,
    /// Ghostty's `id` of the terminal things go to, once it is known.
    pub target: Option<String>,
    /// A split was asked for and has not failed (its id may not be back);
    /// or this kiri is a cell's input line (#103), sending to `target`.
    pub(crate) open: bool,
    thread: Option<(Sender<Job>, Receiver<Done>)>,
    /// The grid of cells (#103).
    pub grid: grid::Grid,
    /// The tab page the splits belong to, and kiri's zoom (#119).
    pub(crate) zoom: Zoom,
}

/// Whose the splits are and whether kiri's terminal is zoomed (#119).
/// Ghostty's AppleScript cannot tell whether a terminal is zoomed, so this
/// is what kiri asked for; when the person zoomed by hand it is the other
/// way, which the size kiri's terminal gets shows (`resized`).
#[derive(Default)]
pub(crate) struct Zoom {
    /// A window of the tab page that owns the splits (tab pages have no id).
    /// When it closes, the current tab page becomes the owner.
    pub(crate) owner: Option<usize>,
    /// kiri's terminal is zoomed.
    pub(crate) on: bool,
    /// A toggle was sent and its resize not seen: zoomed after it, and the
    /// size before.
    sent: Option<(bool, (usize, usize))>,
}

impl Default for Ghostty {
    fn default() -> Self {
        // The unit tests never run the real one, whatever terminal they run in.
        let osascript = if cfg!(test) { "kiri-tests-run-no-osascript" } else { "osascript" };
        Ghostty { term: None, tty: None, osascript: osascript.into(), target: None, open: false, thread: None, grid: Default::default(), zoom: Zoom::default() }
    }
}

/// `s` as an AppleScript string: `\` and `"` escaped, line breaks and tabs
/// as `\n` `\r` `\t`, other control characters joined on as `character id`.
pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\" & (character id {}) & \"", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Lines that set `t` to Ghostty's terminal whose `prop` is `value`, or
/// stop the script with `GONE`.
pub(crate) fn find(prop: &str, value: &str) -> String {
    // One Apple Event (`whose`), not one per terminal: going through them
    // all took twice as long with a grid open (#103).
    format!("\ttry\n\t\tset t to first terminal whose {prop} is {v}\n\ton error\n\t\terror {gone}\n\tend try\n", v = quote(value), gone = quote(GONE))
}

/// What a new split is made with, after `split … direction …`: when this
/// kiri listens on `sock`, `KIRI_SOCKET` in the split's environment (#108),
/// so that what runs there (Claude Code's bridge and hooks, `kiri
/// --status`, the ghost) works with this kiri rather than looking for one
/// by directory.
pub(crate) fn configured(sock: Option<&Path>) -> String {
    match sock {
        Some(s) => format!(" with configuration {{environment variables:{{{}}}}}", quote(&format!("KIRI_SOCKET={}", s.display()))),
        None => String::new(),
    }
}

/// Split the terminal on `tty` (kiri's) upwards, give the focus back to
/// it, and print the new terminal's id.
pub fn open_script(tty: &str, sock: Option<&Path>) -> String {
    format!("tell application \"Ghostty\"\n{}\tset made to split t direction up{}\n\tfocus t\n\treturn id of made\nend tell\n", find("tty", tty), configured(sock))
}

/// Send `acts` to the terminal `id`.
pub fn send_script(id: &str, acts: &[Act]) -> String {
    send_all_script(&[(id.to_string(), acts.to_vec())])
}

/// Send to several terminals: to each id its acts.
pub fn send_all_script(to: &[(String, Vec<Act>)]) -> String {
    let mut s = String::from("tell application \"Ghostty\"\n");
    for (id, acts) in to {
        s.push_str(&find("id", id));
        for a in acts {
            match a {
                Act::Text(t) => s.push_str(&format!("\tinput text {} to t\n", quote(t))),
                Act::Key(k, "") => s.push_str(&format!("\tsend key {} to t\n", quote(k))),
                Act::Key(k, m) => s.push_str(&format!("\tsend key {} modifiers {} to t\n", quote(k), quote(m))),
                Act::Action(a) => s.push_str(&format!("\tperform action {} on t\n", quote(a))),
            }
        }
    }
    s.push_str("end tell\n");
    s
}

/// Zoom kiri's terminal (on tty `tty`) to the whole window, or back: the
/// other splits are hidden meanwhile, and what runs in them goes on (#119).
pub fn zoom_script(tty: &str) -> String {
    format!("tell application \"Ghostty\"\n{}\tperform action \"toggle_split_zoom\" on t\nend tell\n", find("tty", tty))
}

/// Close the terminal `id` (the split).
pub fn close_script(id: &str) -> String {
    format!("tell application \"Ghostty\"\n{}\tclose t\nend tell\n", find("id", id))
}

/// Have Ghostty write the scrollback of terminal `id` to a file and print
/// its path. Ghostty gives the path on the clipboard only, so the clipboard
/// is kept aside and put back.
pub fn log_script(id: &str) -> String {
    format!(
        "set saved to missing value\n\
         try\n\
         \tset saved to the clipboard\n\
         end try\n\
         set the clipboard to \"\"\n\
         tell application \"Ghostty\"\n\
         {}\
         \tperform action \"write_scrollback_file:copy\" on t\n\
         end tell\n\
         set p to \"\"\n\
         repeat 50 times\n\
         \ttry\n\
         \t\tset p to (the clipboard as text)\n\
         \tend try\n\
         \tif p is not \"\" then exit repeat\n\
         \tdelay 0.1\n\
         end repeat\n\
         if saved is missing value then\n\
         \tset the clipboard to \"\"\n\
         else\n\
         \tset the clipboard to saved\n\
         end if\n\
         return p\n",
        find("id", id)
    )
}

/// What sending `text` as a line is: the line half typed in the terminal
/// cleared (`Ctrl-U`), the text pasted in one go, then Enter as a key (a
/// shell does not run the line breaks of a paste).
pub fn line(text: &str) -> Vec<Act> {
    let mut v = vec![Act::Key("u".into(), "control")];
    if !text.is_empty() {
        v.push(Act::Text(text.into()));
    }
    v.push(Act::Key("enter".into(), ""));
    v
}

/// A key typed in the pass-through mode: text as text, the rest as keys.
pub fn key_act(k: Key) -> Option<Act> {
    let key = |name: &str, m| Some(Act::Key(name.into(), m));
    match k {
        Key::Char(c) => Some(Act::Text(c.to_string())),
        // `<C-\>` comes from the terminal as `<C-4>`.
        Key::Ctrl('4') => key("\\", "control"),
        Key::Ctrl(c) => key(&c.to_string(), "control"),
        Key::Esc => key("escape", ""),
        Key::Enter => key("enter", ""),
        Key::Backspace => key("backspace", ""),
        Key::Delete => key("delete", ""),
        Key::Tab => key("tab", ""),
        Key::BackTab => key("tab", "shift"),
        Key::Up => key("arrow_up", ""),
        Key::Down => key("arrow_down", ""),
        Key::Left => key("arrow_left", ""),
        Key::Right => key("arrow_right", ""),
        Key::Home => key("home", ""),
        Key::End => key("end", ""),
        Key::PageUp => key("page_up", ""),
        Key::PageDown => key("page_down", ""),
        Key::Plug | Key::Builtin(_) => None,
    }
}

/// The lines `<C-y>` and `<C-e>` scroll the split with no count.
const SCROLL_LINES: usize = 3;

/// The Ghostty action of a scrolling key (#114), `n` times (its count, 0
/// with none; the top and the bottom take none). Positive is down.
pub fn scroll_act(b: Builtin, n: usize) -> Option<Act> {
    let k = n.max(1);
    let a = match b {
        Builtin::GhosttyScrollHalfUp => format!("scroll_page_fractional:-{}", k as f64 / 2.0),
        Builtin::GhosttyScrollHalfDown => format!("scroll_page_fractional:{}", k as f64 / 2.0),
        Builtin::GhosttyScrollPageUp if k == 1 => "scroll_page_up".into(),
        Builtin::GhosttyScrollPageDown if k == 1 => "scroll_page_down".into(),
        Builtin::GhosttyScrollPageUp => format!("scroll_page_fractional:-{k}"),
        Builtin::GhosttyScrollPageDown => format!("scroll_page_fractional:{k}"),
        Builtin::GhosttyScrollLineUp => format!("scroll_page_lines:-{}", if n == 0 { SCROLL_LINES } else { n }),
        Builtin::GhosttyScrollLineDown => format!("scroll_page_lines:{}", if n == 0 { SCROLL_LINES } else { n }),
        Builtin::GhosttyScrollTop => "scroll_to_top".into(),
        Builtin::GhosttyScrollBottom => "scroll_to_bottom".into(),
        _ => return None,
    };
    Some(Act::Action(a))
}

/// The keys of the input line in Normal mode (`builtin::inputline`, made as
/// `:nnoremap <buffer>`): they scroll the split above instead (#114). The
/// input line is a few rows high: scrolling it is of no use. A count goes
/// before the `<Plug>` name, as ever; after an operator they are motions
/// (no Normal mode mapping applies there). `:nunmap <buffer>` removes
/// them, from a `FileType kiriinput` autocommand (#129).
pub const INPUT_KEYS: &[(&str, &str)] = &[
    ("<C-u>", "<Plug>(kiri-ghostty-scroll-half-up)"),
    ("<C-d>", "<Plug>(kiri-ghostty-scroll-half-down)"),
    ("<C-b>", "<Plug>(kiri-ghostty-scroll-page-up)"),
    ("<C-f>", "<Plug>(kiri-ghostty-scroll-page-down)"),
    ("<C-y>", "<Plug>(kiri-ghostty-scroll-line-up)"),
    ("<C-e>", "<Plug>(kiri-ghostty-scroll-line-down)"),
    ("gg", "<Plug>(kiri-ghostty-scroll-top)"),
    ("G", "<Plug>(kiri-ghostty-scroll-bottom)"),
];

/// Scroll the split: one action sent (several sent while one script runs
/// go in the next, as the keys of the pass-through mode do).
fn scroll(ed: &mut Editor, b: Builtin, n: usize) -> Result<(), String> {
    if !ed.ghostty.open {
        return Err("no Ghostty split yet: :Ghostty opens one".into());
    }
    if let Some(a) = scroll_act(b, n) {
        submit(ed, Job::Send(vec![a]));
    }
    Ok(())
}

/// Run `script` with `prg` and give what it printed.
pub(crate) fn osascript(prg: &Path, script: &str) -> Result<String, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(prg)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{}: {e}", prg.display()))?;
    // osascript reads the whole script before it prints anything.
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(script.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// kiri's words for what went wrong in a script.
pub(crate) fn failure(err: &str) -> String {
    if err.contains("-1743") {
        "Ghostty: kiri may not control Ghostty; allow it in System Settings > Privacy & Security > Automation".into()
    } else {
        format!("Ghostty: {err}")
    }
}

/// What runs the scripts on the thread: the real `osascript` stays up as
/// one JavaScript for Automation process that runs each script it is sent
/// (`RESIDENT`), as starting `osascript` for each took about 70 of the
/// 120 ms a move between the grid's cells took (#103); a stand-in (the
/// tests) is started for each script.
struct Runner {
    prg: PathBuf,
    resident: Option<Resident>,
}

struct Resident {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: std::io::BufReader<std::process::ChildStdout>,
}

/// Reads scripts ended by a NUL on its standard input, runs each as
/// AppleScript, and answers each with one line of JSON: its result, or its
/// error with the number (-1743: not allowed to control Ghostty).
const RESIDENT: &str = r#"ObjC.import('Foundation');
function run() {
  var app = Application.currentApplication(); app.includeStandardAdditions = true;
  var input = $.NSFileHandle.fileHandleWithStandardInput, out = $.NSFileHandle.fileHandleWithStandardOutput, buf = '';
  while (true) {
    var data = input.availableData;
    if (data.length == 0) break;
    buf += $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
    var i;
    while ((i = buf.indexOf('\u0000')) >= 0) {
      var src = buf.slice(0, i), res;
      buf = buf.slice(i + 1);
      try { var r = app.runScript(src, {in: 'AppleScript'}); res = {ok: true, out: r === undefined || r === null ? '' : String(r)}; }
      catch (e) { res = {ok: false, err: String(e.message) + ' (' + e.errorNumber + ')'}; }
      out.writeData($(JSON.stringify(res) + '\n').dataUsingEncoding($.NSUTF8StringEncoding));
    }
  }
}"#;

impl Runner {
    fn new(prg: PathBuf) -> Runner {
        Runner { prg, resident: None }
    }

    fn run(&mut self, script: &str) -> Result<String, String> {
        if self.prg != Path::new("osascript") {
            return osascript(&self.prg, script);
        }
        if self.resident.is_none() {
            self.resident = Resident::start();
        }
        let Some(r) = &mut self.resident else { return osascript(&self.prg, script) };
        match r.run(script) {
            Some(res) => res,
            // It died: once more by itself, and a new one next time.
            None => {
                self.resident = None;
                osascript(&self.prg, script)
            }
        }
    }
}

impl Resident {
    fn start() -> Option<Resident> {
        use std::process::{Command, Stdio};
        let mut child = Command::new("osascript").args(["-l", "JavaScript", "-e", RESIDENT]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let stdin = child.stdin.take()?;
        let stdout = std::io::BufReader::new(child.stdout.take()?);
        Some(Resident { child, stdin, stdout })
    }

    /// None when the process is gone.
    fn run(&mut self, script: &str) -> Option<Result<String, String>> {
        use std::io::{BufRead, Write};
        self.stdin.write_all(script.replace('\0', "").as_bytes()).ok()?;
        self.stdin.write_all(b"\0").ok()?;
        self.stdin.flush().ok()?;
        let mut line = String::new();
        if self.stdout.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let v: serde_json::Value = serde_json::from_str(&line).ok()?;
        Some(if v["ok"].as_bool() == Some(true) {
            Ok(v["out"].as_str().unwrap_or("").trim_end().to_string())
        } else {
            Err(v["err"].as_str().unwrap_or("error").to_string())
        })
    }
}

impl Drop for Resident {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn work(r: &mut Runner, target: &mut Option<String>, job: Job) -> Done {
    match job {
        Job::Open { tty, sock } => match r.run(&open_script(&tty, sock.as_deref())) {
            Ok(id) if !id.is_empty() => {
                *target = Some(id.clone());
                Done::Opened(id)
            }
            Ok(_) => Done::Failed { err: "Ghostty: the split gave no id".into(), open: true },
            Err(e) if e.contains(GONE) => Done::Failed { err: format!("Ghostty: kiri's terminal ({tty}) is not one of Ghostty's (inside tmux, or over ssh?)"), open: true },
            Err(e) => Done::Failed { err: failure(&e), open: true },
        },
        // No split: opening it failed, and that was said.
        Job::Send(_) | Job::Log if target.is_none() => Done::Sent,
        Job::Send(acts) => match r.run(&send_script(target.as_deref().unwrap_or_default(), &acts)) {
            Ok(_) => Done::Sent,
            Err(e) if e.contains(GONE) => {
                *target = None;
                Done::Gone
            }
            Err(e) => Done::Failed { err: failure(&e), open: false },
        },
        // Closed by hand already: nothing to do.
        Job::Close => {
            if let Some(id) = target.take() {
                let _ = r.run(&close_script(&id));
            }
            Done::Closed
        }
        Job::Grid(script, step) => Done::Grid(step, r.run(&script)),
        Job::Log => match r.run(&log_script(target.as_deref().unwrap_or_default())) {
            Ok(p) if !p.is_empty() => Done::Log(p),
            Ok(_) => Done::Failed { err: "Ghostty: no scrollback file came back".into(), open: false },
            Err(e) if e.contains(GONE) => {
                *target = None;
                Done::Gone
            }
            Err(e) => Done::Failed { err: failure(&e), open: false },
        },
    }
}

fn start(prg: PathBuf, wake: Option<Waker>, mut target: Option<String>) -> (Sender<Job>, Receiver<Done>) {
    let (jobs, rx) = mpsc::channel::<Job>();
    let (tx, done) = mpsc::channel();
    std::thread::spawn(move || {
        let mut runner = Runner::new(prg);
        while let Ok(mut job) = rx.recv() {
            // What was sent while the last script ran goes in one script.
            let mut next = None;
            if let Job::Send(acts) = &mut job {
                while let Ok(j) = rx.try_recv() {
                    match j {
                        Job::Send(more) => acts.extend(more),
                        other => {
                            next = Some(other);
                            break;
                        }
                    }
                }
            }
            for job in std::iter::once(job).chain(next) {
                if tx.send(work(&mut runner, &mut target, job)).is_err() {
                    return;
                }
                if let Some(w) = &wake {
                    w();
                }
            }
        }
    });
    (jobs, done)
}

/// The tty of kiri's terminal.
pub(crate) fn own_tty() -> Option<String> {
    extern "C" {
        fn ttyname(fd: std::ffi::c_int) -> *const std::ffi::c_char;
    }
    (0..3).find_map(|fd| {
        // SAFETY: null, or a C string that lives until the next call.
        let p = unsafe { ttyname(fd) };
        (!p.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned())
    })
}

/// Hand `job` to the thread (made now if it is not there). Without a
/// screen (`--embed`, the tests) wait for it to be done.
pub(crate) fn submit(ed: &mut Editor, job: Job) {
    let wake = ed.waker.clone();
    let prg = ed.ghostty.osascript.clone();
    let target = ed.ghostty.target.clone();
    let (jobs, _) = ed.ghostty.thread.get_or_insert_with(|| start(prg, wake, target));
    let _ = jobs.send(job);
    if ed.waker.is_none() {
        if let Some(d) = ed.ghostty.thread.as_ref().and_then(|(_, rx)| rx.recv().ok()) {
            done(ed, d);
        }
    }
}

/// Take what the thread has done (the screen's loop, when woken).
pub fn take(ed: &mut Editor) {
    let finished: Vec<Done> = match &ed.ghostty.thread {
        Some((_, rx)) => rx.try_iter().collect(),
        None => return,
    };
    for d in finished {
        done(ed, d);
    }
}

fn done(ed: &mut Editor, d: Done) {
    match d {
        Done::Opened(id) => ed.ghostty.target = Some(id),
        Done::Sent | Done::Closed => {}
        Done::Gone => {
            (ed.ghostty.target, ed.ghostty.open) = (None, false);
            ed.input_line.passthrough = None;
            ed.msg = Some(("the Ghostty split is gone; :Ghostty opens a new one".into(), true));
        }
        Done::Grid(step, res) => grid::done(ed, step, res),
        Done::Log(p) => {
            if let Err(e) = show_log(ed, Path::new(&p)) {
                ed.msg = Some((e, true));
            }
        }
        Done::Failed { err, open } => {
            if open {
                ed.ghostty.open = false;
            }
            ed.input_line.passthrough = None;
            ed.msg = Some((err, true));
        }
    }
}

/// The scrollback Ghostty wrote: a buffer with no file in a split above,
/// the cursor on its last line (the newest). The file is removed.
fn show_log(ed: &mut Editor, p: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("Ghostty: {}: {e}", p.display()))?;
    let _ = std::fs::remove_file(p);
    let mut b = Buffer::from_text(text.trim_end());
    b.scratch_name = Some("[ghostty log]".into());
    let b = ed.adopt(b);
    ed.bufs.push(b);
    let bi = ed.bufs.len() - 1;
    if let Err(e) = ed.split_window(false, Some(bi), None) {
        ed.bufs.pop();
        return Err(e);
    }
    if ed.cur == bi {
        let last = ed.buf().last_line();
        ed.bufm().cursor = Pos::new(last, 0);
        ed.scroll_to_cursor();
    }
    Ok(())
}

/// Ready to send: kiri runs in Ghostty and its tty is known.
pub(crate) fn ready(ed: &mut Editor) -> Result<String, String> {
    let g = &mut ed.ghostty;
    let term = g.term.get_or_insert_with(|| std::env::var("TERM_PROGRAM").unwrap_or_default());
    if !term.eq_ignore_ascii_case("ghostty") {
        let what = if term.is_empty() { "not set".to_string() } else { term.clone() };
        return Err(format!("kiri is not running in Ghostty (TERM_PROGRAM is {what}): there is no split to open"));
    }
    if g.tty.is_none() {
        g.tty = own_tty();
    }
    g.tty.clone().ok_or_else(|| "Ghostty: kiri's terminal has no tty".into())
}

/// The tab page that has the window `id`.
fn tab_of(ed: &Editor, id: usize) -> Option<usize> {
    if ed.wins.iter().any(|w| w.id == id) {
        return Some(ed.tab);
    }
    ed.tabs.iter().position(|t| t.wins.iter().any(|w| w.id == id))
}

/// Toggle the zoom of kiri's terminal. `check`: see whether its size goes
/// the way asked (`resized`).
fn toggle(ed: &mut Editor, check: bool) {
    let Some(tty) = ed.ghostty.tty.clone() else { return };
    let z = &mut ed.ghostty.zoom;
    z.on = !z.on;
    z.sent = check.then_some((z.on, ed.screen));
    submit(ed, Job::Grid(zoom_script(&tty), Step::Zoom));
}

/// The current tab page owns the splits now, and they are shown: before a
/// split opens or the focus goes to one, from whatever tab page.
pub(crate) fn own(ed: &mut Editor) {
    ed.ghostty.zoom.owner = Some(ed.win);
    if ed.ghostty.zoom.on {
        toggle(ed, true);
    }
}

/// The splits are shown again, before they close.
pub(crate) fn unzoom(ed: &mut Editor) {
    if ed.ghostty.zoom.on {
        toggle(ed, false);
    }
}

/// At the end of a key or an Ex command (not inside `:normal`): kiri's
/// terminal zoomed when there are splits and the current tab page is not
/// theirs, else not. Nothing at all with no split and no zoom.
pub fn follow_tab(ed: &mut Editor) {
    let g = &ed.ghostty;
    // An input line's kiri: its tab page commands are the editing kiri's.
    if g.grid.peer.is_some() {
        return;
    }
    let shown = g.open || g.grid.table.is_some();
    if !shown && !g.zoom.on {
        return;
    }
    let away = shown
        && match g.zoom.owner.and_then(|id| tab_of(ed, id)) {
            Some(t) => t != ed.tab,
            None => {
                ed.ghostty.zoom.owner = Some(ed.win);
                false
            }
        };
    if away != ed.ghostty.zoom.on {
        toggle(ed, shown);
    }
}

/// kiri's terminal got a new size. After a toggle, it grows when zoomed and
/// shrinks when not; the other way, the person had zoomed or unzoomed by
/// hand (Ghostty's own key), and the toggle is sent once more.
pub fn resized(ed: &mut Editor) {
    let Some((on, (w, h))) = ed.ghostty.zoom.sent.take() else { return };
    let (nw, nh) = ed.screen;
    if (nw, nh) == (w, h) || (nw * nh > w * h) == on {
        return;
    }
    if let Some(tty) = ed.ghostty.tty.clone() {
        submit(ed, Job::Grid(zoom_script(&tty), Step::Zoom));
    }
}

/// Open a new split (`always`) or make sure there is one.
fn split(ed: &mut Editor, always: bool) -> Result<(), String> {
    let tty = ready(ed)?;
    if always || !ed.ghostty.open {
        own(ed);
        ed.ghostty.open = true;
        let sock = ed.socket.clone();
        submit(ed, Job::Open { tty, sock });
    }
    Ok(())
}

/// `:Ghostty`, `<Plug>(kiri-ghostty-open)`: the split and the input line,
/// or to the input line when they are open.
pub fn open(ed: &mut Editor) -> Result<(), String> {
    split(ed, false)?;
    inputline::open(ed, Owner::Ghostty)?;
    // From another tab page: the split is this one's now (#119).
    own(ed);
    Ok(())
}

/// Listen if this kiri does not yet (`:Listen`, #108), for what is about
/// to be started in Ghostty's splits to work with it.
pub(crate) fn listen(ed: &mut Editor) -> Result<(), String> {
    if ed.socket.is_none() && ed.listener.is_some() {
        ed.listen(None)?;
    }
    Ok(())
}

/// Ghostty's focus to kiri's own terminal (a file was opened in it from a
/// split, #108). Nothing outside Ghostty.
pub fn focus_self(ed: &mut Editor) {
    if let Ok(tty) = ready(ed) {
        let s = format!("tell application \"Ghostty\"\n{}\tfocus t\nend tell\n", find("tty", &tty));
        submit(ed, Job::Grid(s, grid::Step::Focus));
    }
}

/// `:Agent {command}` (#166): an AI agent in a new split (typed into its
/// shell, so that it gets the PATH of the shell), told its kind
/// (`KIRI_AGENT`), and the input line; without a command, the first of
/// 'gridagents'. `:Claude` is `:Agent claude`. kiri listens first, for the
/// agent's kiri tools to use this session.
pub fn agent(ed: &mut Editor, cmd: &str) -> Result<(), String> {
    let cmd = match cmd.trim() {
        "" => grid::agents(&ed.set.gridagents).map_err(|e| format!("gridagents: {e}"))?.swap_remove(0),
        c => c.to_string(),
    };
    ready(ed)?;
    listen(ed)?;
    split(ed, true)?;
    let typed = grid::agent_line(&cmd, None);
    // With `:ClaudeCode` running, Claude Code connects to it by itself (#17).
    #[cfg(feature = "claude")]
    let typed = if grid::agent_name(&cmd) == Some("claude") { crate::builtin::claude::command(ed, &typed) } else { typed };
    submit(ed, Job::Send(line(&typed)));
    inputline::open(ed, Owner::Ghostty)?;
    own(ed);
    Ok(())
}

/// Send `text` as a line (several lines in one paste), opening the split
/// if there is none.
pub fn run(ed: &mut Editor, text: &str) -> Result<(), String> {
    split(ed, false)?;
    submit(ed, Job::Send(line(text)));
    Ok(())
}

/// The input line was closed: the split goes too (asked for, 2026-11-24:
/// the two are one panel).
pub fn close(ed: &mut Editor) {
    if !ed.ghostty.open {
        return;
    }
    (ed.ghostty.open, ed.ghostty.target) = (false, None);
    ed.input_line.passthrough = None;
    unzoom(ed);
    submit(ed, Job::Close);
}

/// On quit: close the split and the grid's cells (#103) and wait for it
/// (a little), as the thread ends with kiri.
pub fn quit(ed: &mut Editor) {
    let mut jobs = Vec::new();
    // Shown again first (#119).
    if std::mem::take(&mut ed.ghostty.zoom.on) {
        if let Some(tty) = &ed.ghostty.tty {
            jobs.push(Job::Grid(zoom_script(tty), Step::Zoom));
        }
    }
    if std::mem::take(&mut ed.ghostty.open) {
        jobs.push(Job::Close);
    }
    if let Some(s) = grid::closing(ed) {
        jobs.push(Job::Grid(s, Step::Close));
    }
    if jobs.is_empty() {
        return;
    }
    // A cell's input line that never sent anything has no thread yet.
    let (prg, target) = (ed.ghostty.osascript.clone(), ed.ghostty.target.clone());
    let (tx, done) = ed.ghostty.thread.get_or_insert_with(|| start(prg, None, target));
    let mut left = 0;
    for j in jobs {
        left += usize::from(tx.send(j).is_ok());
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while left > 0 {
        let Some(wait) = until.checked_duration_since(std::time::Instant::now()) else { break };
        match done.recv_timeout(wait) {
            Ok(Done::Closed | Done::Grid(Step::Close | Step::Zoom, _)) => left -= 1,
            Err(_) => break,
            Ok(_) => {}
        }
    }
}

/// `<Plug>(kiri-ghostty-interrupt)`: `Ctrl-C`.
pub fn interrupt(ed: &mut Editor) -> Result<(), String> {
    if !ed.ghostty.open {
        return Err("no Ghostty split yet: :Ghostty opens one".into());
    }
    submit(ed, Job::Send(vec![Act::Key("c".into(), "control")]));
    Ok(())
}

/// A key of the pass-through mode.
pub fn send_key(ed: &mut Editor, k: Key) {
    if let Some(a) = key_act(k) {
        submit(ed, Job::Send(vec![a]));
    }
}

/// `:GhosttyLog`: the scrollback of the split in a buffer.
pub fn log(ed: &mut Editor) -> Result<(), String> {
    if !ed.ghostty.open {
        return Err("no Ghostty split yet: :Ghostty opens one".into());
    }
    submit(ed, Job::Log);
    if ed.waker.is_some() {
        ed.info("Ghostty: reading the scrollback…");
    }
    Ok(())
}

/// The Ex commands. `:GhosttyRun` sends the lines of its range (the cursor
/// line without one).
pub fn ex(ed: &mut Editor, name: &str, range: Option<(usize, usize)>, arg: &str) -> Option<Result<(), String>> {
    let res = match name {
        "Ghostty" | "Claude" | "GhosttyLog" | "GhosttyGridClose" if !arg.is_empty() => Err(format!("{name}: takes no argument")),
        "GhosttyGridClose" => grid::close(ed),
        "Ghostty" => open(ed),
        "Agent" => agent(ed, arg),
        "Claude" => agent(ed, "claude"),
        "GhosttyLog" => log(ed),
        "GhosttyRun" => {
            let l = ed.buf().cursor.line;
            let (a, z) = range.unwrap_or((l, l));
            let text: Vec<String> = (a..=z.min(ed.buf().last_line())).map(|i| ed.buf().line_string(i)).collect();
            run(ed, &text.join("\n"))
        }
        _ => return None,
    };
    Some(res)
}

/// The `<Plug>(kiri-ghostty-…)` keys, in Normal and Visual mode. In Visual
/// mode `run` sends what is selected.
pub fn key(ed: &mut Editor, key: Key) -> bool {
    if let Some(b) = match key {
        Key::Builtin(b) if scroll_act(b, 0).is_some() => Some(b),
        _ => None,
    } {
        // The count, before the `<Plug>` name or the key.
        let n = ed.pending.iter().map_while(|k| if let Key::Char(c) = k { c.to_digit(10) } else { None }).fold(0usize, |a, d| a.saturating_mul(10).saturating_add(d as usize));
        ed.pending.clear();
        if let Err(e) = scroll(ed, b, n) {
            ed.error(e);
        }
        return true;
    }
    let Key::Builtin(b) = key else { return false };
    if !matches!(b, Builtin::GhosttyOpen | Builtin::GhosttyRun | Builtin::GhosttyInterrupt | Builtin::GhosttyPassthrough | Builtin::GridAgents | Builtin::GridShell) {
        return false;
    }
    ed.pending.clear();
    let visual = matches!(ed.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock);
    let text = if visual {
        let t = ed.range_reg(ed.visual_range(false)).text;
        ed.exit_visual();
        t.strip_suffix('\n').map(str::to_string).unwrap_or(t)
    } else {
        ed.buf().line_string(ed.buf().cursor.line)
    };
    let res = match b {
        Builtin::GhosttyOpen => open(ed),
        Builtin::GhosttyRun => run(ed, &text),
        Builtin::GhosttyInterrupt => interrupt(ed),
        Builtin::GridAgents => grid::open(ed, true),
        Builtin::GridShell => grid::open(ed, false),
        _ => split(ed, false).map(|_| inputline::pass_through(ed, Owner::Ghostty)),
    };
    if let Err(e) = res {
        ed.error(e);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An editor whose `osascript` is a stand-in: it appends each script to
    /// `log` (after a `----` line) and prints `term-1`; it fails as Ghostty
    /// does when the file `gone` is there, and prints the path of `scroll`
    /// for the scrollback.
    fn editor(dir: &Path) -> Editor {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        let fake = dir.join("osascript");
        let d = dir.display();
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\ns=$(cat)\nprintf -- '----\\n%s\\n' \"$s\" >> '{d}/log'\n\
                 if [ -e '{d}/gone' ]; then echo \"execution error: {GONE} (-2700)\" >&2; exit 1; fi\n\
                 case \"$s\" in *write_scrollback_file*) echo '{d}/scroll' ;; *) echo term-1 ;; esac\n"
            ),
        )
        .unwrap();
        let mut perm = std::fs::metadata(&fake).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
        std::fs::set_permissions(&fake, perm).unwrap();
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.ghostty.term = Some("ghostty".into());
        e.ghostty.tty = Some("/dev/ttys999".into());
        e.ghostty.osascript = fake;
        e
    }

    fn sent(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("log")).unwrap_or_default()
    }

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kiri-ghostty-{name}-{}", std::process::id()))
    }

    /// The resident runner (#103), with scripts that do not touch Ghostty:
    /// results of several lines, errors with their numbers, nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn resident() {
        if std::process::Command::new("osascript").arg("-e").arg("1").output().is_err() {
            return;
        }
        let mut r = Runner::new("osascript".into());
        assert_eq!(r.run("return \"a\" & (character id 10) & \"b\""), Ok("a\nb".into()));
        assert!(r.resident.is_some());
        assert_eq!(r.run(&format!("error {} number 5", quote(GONE))), Err(format!("{GONE} (5)")));
        assert_eq!(r.run("return"), Ok(String::new()));
        // It died: the script runs by itself, and a new one is started.
        if let Some(res) = &mut r.resident {
            let _ = res.child.kill();
            let _ = res.child.wait();
        }
        assert_eq!(r.run("return 2"), Ok("2".into()));
        assert_eq!(r.run("return 3"), Ok("3".into()));
        assert!(r.resident.is_some());
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("echo hi"), "\"echo hi\"");
        assert_eq!(quote(r#"say "a\b""#), r#""say \"a\\b\"""#);
        assert_eq!(quote("a\nb\tc\rd"), r#""a\nb\tc\rd""#);
        assert_eq!(quote("x\u{1b}[0m"), "\"x\" & (character id 27) & \"[0m\"");
        assert_eq!(quote("日本語 $HOME `x`"), "\"日本語 $HOME `x`\"");
        assert_eq!(quote(""), "\"\"");
    }

    #[test]
    fn scripts() {
        let s = open_script("/dev/ttys003", None);
        assert!(s.starts_with("tell application \"Ghostty\"\n\ttry\n\t\tset t to first terminal whose tty is \"/dev/ttys003\"\n\ton error\n\t\terror \"kiri: no such terminal in Ghostty\"\n\tend try\n"), "{s}");
        assert!(s.ends_with(&format!("\t\terror \"{GONE}\"\n\tend try\n\tset made to split t direction up\n\tfocus t\n\treturn id of made\nend tell\n")), "{s}");
        // A kiri that listens gives the split its socket (#108).
        let s = open_script("/dev/ttys003", Some(Path::new("/tmp/k \"1\".sock")));
        assert!(s.contains("\tset made to split t direction up with configuration {environment variables:{\"KIRI_SOCKET=/tmp/k \\\"1\\\".sock\"}}\n"), "{s}");
        let s = send_script("A-1", &line("echo \"$HOME\""));
        assert!(s.contains("\t\tset t to first terminal whose id is \"A-1\"\n"), "{s}");
        assert!(s.ends_with("\tsend key \"u\" modifiers \"control\" to t\n\tinput text \"echo \\\"$HOME\\\"\" to t\n\tsend key \"enter\" to t\nend tell\n"), "{s}");
        // An empty line is Enter alone.
        assert_eq!(line(""), vec![Act::Key("u".into(), "control"), Act::Key("enter".into(), "")]);
        let s = log_script("A-1");
        assert!(s.contains("\tperform action \"write_scrollback_file:copy\" on t\nend tell\n"), "{s}");
        assert!(s.starts_with("set saved to missing value\n") && s.ends_with("\tset the clipboard to saved\nend if\nreturn p\n"), "{s}");
        assert_eq!(key_act(Key::Ctrl('c')), Some(Act::Key("c".into(), "control")));
        assert_eq!(key_act(Key::Ctrl('4')), Some(Act::Key("\\".into(), "control")));
        assert_eq!(key_act(Key::Char('"')), Some(Act::Text("\"".into())));
        assert_eq!(key_act(Key::BackTab), Some(Act::Key("tab".into(), "shift")));
        assert_eq!(key_act(Key::Up), Some(Act::Key("arrow_up".into(), "")));
        // Scrolling (#114).
        assert!(send_script("A-1", &[Act::Action("scroll_to_top".into())]).ends_with("\tperform action \"scroll_to_top\" on t\nend tell\n"));
        assert_eq!(scroll_act(Builtin::GhosttyScrollHalfDown, 0), Some(Act::Action("scroll_page_fractional:0.5".into())));
        assert_eq!(scroll_act(Builtin::GhosttyScrollTop, 7), Some(Act::Action("scroll_to_top".into())));
        assert_eq!(scroll_act(Builtin::GhosttyRun, 0), None);
    }

    /// In another terminal: a message, no window, nothing run.
    #[test]
    fn not_ghostty() {
        let dir = tmp("not");
        let mut e = editor(&dir);
        e.ghostty.term = Some("Apple_Terminal".into());
        assert_eq!(e.exec_ex("Ghostty"), Err("kiri is not running in Ghostty (TERM_PROGRAM is Apple_Terminal): there is no split to open".into()));
        e.ghostty.term = Some(String::new());
        assert!(e.exec_ex("GhosttyRun").unwrap_err().contains("TERM_PROGRAM is not set"));
        assert_eq!(e.wins.len(), 1);
        assert_eq!(sent(&dir), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `:Ghostty`: the split, then the input line across the top; `<CR>`
    /// sends what is written, Insert mode goes on, `<C-p>` brings it back.
    #[test]
    fn open_and_send() {
        let dir = tmp("open");
        let mut e = editor(&dir);
        e.resize(40, 12);
        assert_eq!(e.exec_ex("Ghostty"), Ok(()));
        assert_eq!(e.ghostty.target.as_deref(), Some("term-1"));
        assert!(sent(&dir).contains("\t\tset t to first terminal whose tty is \"/dev/ttys999\"\n"));
        assert_eq!((e.wins.len(), e.buf().display_name()), (2, "[ghostty input]".to_string()));
        assert_eq!(e.rects().iter().find(|r| r.0 == e.win).map(|r| (r.1.y, r.1.h)), Some((0, 4)));
        e.feed_str("iecho \"hi\"<CR>");
        assert!(sent(&dir).ends_with("\tsend key \"u\" modifiers \"control\" to t\n\tinput text \"echo \\\"hi\\\"\" to t\n\tsend key \"enter\" to t\nend tell\n"), "{}", sent(&dir));
        assert_eq!((e.buf().text.to_string(), e.mode), (String::new(), Mode::Insert));
        e.feed_str("ls<CR><C-p>");
        assert_eq!(e.buf().text.to_string(), "ls");
        e.feed_str("<C-p><Esc>");
        assert_eq!(e.buf().text.to_string(), "echo \"hi\"");
        e.feed_str("<C-n><C-n>");
        assert_eq!(e.buf().text.to_string(), "");
        // It is never a buffer not written.
        e.feed_str("iabc<Esc>:");
        assert!(!e.buf().modified());
        e.feed_str("<Esc>");
        // Again: to the input line, no second split.
        e.feed_str("<C-w>j");
        assert_eq!(e.exec_ex("Ghostty"), Ok(()));
        assert_eq!((e.wins.len(), e.buf().display_name()), (2, "[ghostty input]".to_string()));
        assert_eq!(sent(&dir).matches("split t direction up").count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `:GhosttyRun` and `<Plug>(kiri-ghostty-run)`: the line, the range,
    /// the selection; the split is opened when there is none.
    #[test]
    fn run_lines() {
        let dir = tmp("run");
        let mut e = editor(&dir);
        e.feed_str("ione<CR>two<CR>three<Esc>gg");
        assert_eq!(e.exec_ex("GhosttyRun"), Ok(()));
        assert!(sent(&dir).contains("split t direction up"));
        assert!(sent(&dir).ends_with("\tinput text \"one\" to t\n\tsend key \"enter\" to t\nend tell\n"));
        assert_eq!(e.exec_ex("2,3GhosttyRun"), Ok(()));
        assert!(sent(&dir).ends_with("\tinput text \"two\\nthree\" to t\n\tsend key \"enter\" to t\nend tell\n"));
        e.run_ex("nmap <Space>r <Plug>(kiri-ghostty-run)");
        e.run_ex("xmap <Space>r <Plug>(kiri-ghostty-run)");
        e.feed_str("j<Space>r");
        assert!(sent(&dir).ends_with("\tinput text \"two\" to t\n\tsend key \"enter\" to t\nend tell\n"));
        e.feed_str("Vj<Space>r");
        assert!(sent(&dir).ends_with("\tinput text \"two\\nthree\" to t\n\tsend key \"enter\" to t\nend tell\n"));
        assert_eq!(e.mode, Mode::Normal);
        e.feed_str("gg0lvl<Space>r");
        assert!(sent(&dir).ends_with("\tinput text \"ne\" to t\n\tsend key \"enter\" to t\nend tell\n"), "{}", sent(&dir));
        assert_eq!(sent(&dir).matches("split t direction up").count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The pass-through mode: each key on, `<C-\><C-n>` back (not sent).
    #[test]
    fn pass_through() {
        let dir = tmp("pass");
        let mut e = editor(&dir);
        e.run_ex("nmap <Space>p <Plug>(kiri-ghostty-passthrough)");
        e.run_ex("nmap <Space>c <Plug>(kiri-ghostty-interrupt)");
        e.feed_str("<Space>c");
        assert!(e.beeped);
        e.feed_str("<Space>pa<Tab><C-c><Esc>");
        assert_eq!(e.input_line.passthrough, Some(Owner::Ghostty));
        e.feed_str("<C-\\><C-n>x");
        assert_eq!(e.input_line.passthrough, None);
        let s = sent(&dir);
        assert!(s.contains("\tinput text \"a\" to t\n") && s.contains("\tsend key \"tab\" to t\n") && s.contains("\tsend key \"c\" modifiers \"control\" to t\n") && s.contains("\tsend key \"escape\" to t\n"), "{s}");
        assert!(!s.contains("\"n\" modifiers") && !s.contains("\"\\\\\" modifiers") && !s.contains("\"x\""), "{s}");
        e.feed_str("<Space>c");
        assert!(!e.beeped);
        assert!(sent(&dir).ends_with("\tsend key \"c\" modifiers \"control\" to t\nend tell\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Scrolling the split (#114): Vim's keys in the input line, with their
    /// counts; elsewhere they are what they always are; the `<Plug>` names
    /// from any buffer.
    #[test]
    fn scrolls() {
        let dir = tmp("scroll");
        let mut e = editor(&dir);
        e.resize(40, 12);
        let actions = |dir: &Path| sent(dir).lines().filter_map(|l| l.strip_prefix("\tperform action \"")?.strip_suffix("\" on t").map(str::to_string)).collect::<Vec<_>>();
        e.run_ex("nmap <Space>u <Plug>(kiri-ghostty-scroll-half-up)");
        e.feed_str("<Space>u");
        assert!(e.beeped);
        assert_eq!(sent(&dir), "");
        e.feed_str(":Ghostty<CR>iabc<Esc>");
        e.feed_str("<C-u>3<C-d><C-b>2<C-f><C-y>5<C-e>ggG");
        assert_eq!(actions(&dir), ["scroll_page_fractional:-0.5", "scroll_page_fractional:1.5", "scroll_page_up", "scroll_page_fractional:2", "scroll_page_lines:-3", "scroll_page_lines:5", "scroll_to_top", "scroll_to_bottom"]);
        assert!(!e.beeped);
        // The input line is as it was; the count went with the key.
        assert_eq!((e.buf().text.to_string(), e.buf().cursor.col), ("abc".to_string(), 2));
        e.feed_str("03<C-d>x");
        assert_eq!(e.buf().text.to_string(), "bc");
        // After an operator, `G` is the motion.
        e.feed_str("dG");
        assert_eq!((e.buf().text.to_string(), actions(&dir).len()), (String::new(), 9));
        // In another buffer: the keys as ever; the `<Plug>` names scroll.
        e.feed_str("<C-w>jione<CR>two<CR>three<Esc>ggjG");
        assert_eq!(e.buf().cursor.line, 2);
        // `<C-e>` scrolls this window, the cursor going with its top.
        e.feed_str("gg<C-e>");
        let line = e.buf().cursor.line;
        assert!(line > 0 && actions(&dir).len() == 9, "{line}");
        e.feed_str("2<Space>u");
        assert_eq!(actions(&dir).last().map(String::as_str), Some("scroll_page_fractional:-1"));
        assert_eq!(e.buf().cursor.line, line);
        // The keys are the input line's mappings (#129), which
        // `:nunmap <buffer>` takes away.
        e.feed_str("<C-w>k");
        assert_eq!(e.buf().opt.filetype, "kiriinput");
        e.feed_str(":nmap <buffer> g<CR>");
        assert_eq!(e.msg.as_ref().map(|m| m.0.as_str()), Some("n  gg          *@<Plug>(kiri-ghostty-scroll-top)"));
        e.feed_str(":nunmap <buffer> G<CR>iab<Esc>ocd<Esc>ggG");
        assert_eq!((actions(&dir).len(), e.buf().cursor.line), (11, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Other keys for the input line, from the kirirc (#129): a mapping of
    /// that buffer only.
    #[test]
    fn input_keys() {
        let dir = tmp("input-keys");
        let mut e = editor(&dir);
        e.resize(40, 12);
        e.run_ex("autocmd FileType kiriinput nmap <buffer> j <Plug>(kiri-ghostty-scroll-line-down)");
        e.run_ex("autocmd FileType kiriinput nunmap <buffer> <C-e>");
        e.feed_str("ione<CR>two<Esc>gg:Ghostty<CR>j<C-e>");
        assert!(sent(&dir).ends_with("\tperform action \"scroll_page_lines:3\" on t\nend tell\n"), "{}", sent(&dir));
        assert_eq!(sent(&dir).matches("perform action").count(), 1);
        e.feed_str("<C-w>jj");
        assert_eq!((e.buf().cursor.line, sent(&dir).matches("perform action").count()), (1, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `:GhosttyLog`: what Ghostty wrote, in a buffer with no file.
    #[test]
    fn scrollback() {
        let dir = tmp("log");
        let mut e = editor(&dir);
        assert_eq!(e.exec_ex("GhosttyLog"), Err("no Ghostty split yet: :Ghostty opens one".into()));
        std::fs::write(dir.join("scroll"), "$ ls\na b\n$ \n").unwrap();
        assert_eq!(e.exec_ex("GhosttyRun"), Ok(()));
        assert_eq!(e.exec_ex("GhosttyLog"), Ok(()));
        assert_eq!((e.buf().display_name(), e.buf().text.to_string(), e.buf().cursor.line), ("[ghostty log]".to_string(), "$ ls\na b\n$".to_string(), 2));
        assert!(!e.buf().modified() && e.buf().path.is_none());
        assert!(!dir.join("scroll").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The input line closed: the split closes too, whichever way the
    /// window went; a split opened by `:GhosttyRun` alone stays.
    #[test]
    fn closes_with_the_input_line() {
        let dir = tmp("closes");
        let mut e = editor(&dir);
        let closes = |dir: &Path| sent(dir).matches("\tclose t\n").count();
        for (n, how) in [(1, ":q<CR>"), (2, "<C-w>c"), (3, "<C-w>j:only<CR>"), (4, ":enew<CR>")] {
            e.feed_str(":Ghostty<CR>");
            assert!(e.ghostty.open);
            e.feed_str(how);
            assert_eq!(closes(&dir), n, "{how}");
            assert!(!e.ghostty.open, "{how}");
            assert!(sent(&dir).ends_with("\t\tset t to first terminal whose id is \"term-1\"\n\ton error\n\t\terror \"kiri: no such terminal in Ghostty\"\n\tend try\n\tclose t\nend tell\n"), "{how}");
            e.feed_str(":only<CR>");
        }
        // Moving between the windows does not close it.
        e.feed_str(":Ghostty<CR><C-w>j<C-w>k");
        assert!(e.ghostty.open);
        assert_eq!(closes(&dir), 4);
        e.feed_str(":q<CR>");
        assert_eq!(closes(&dir), 5);
        // `:GhosttyRun` with no input line: the split stays until quit.
        e.feed_str(":GhosttyRun<CR>ix<Esc>");
        assert!(e.ghostty.open);
        assert_eq!(closes(&dir), 5);
        quit(&mut e);
        assert_eq!(closes(&dir), 6);
        quit(&mut e);
        assert_eq!(closes(&dir), 6);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The split closed by hand: said once, and `:Ghostty` opens a new one.
    #[test]
    fn gone() {
        let dir = tmp("gone");
        let mut e = editor(&dir);
        assert_eq!(e.exec_ex("GhosttyRun"), Ok(()));
        std::fs::write(dir.join("gone"), "").unwrap();
        assert_eq!(e.exec_ex("GhosttyRun"), Ok(()));
        assert_eq!(e.msg, Some(("the Ghostty split is gone; :Ghostty opens a new one".into(), true)));
        assert_eq!(e.ghostty.target, None);
        std::fs::remove_file(dir.join("gone")).unwrap();
        assert_eq!(e.exec_ex("Claude"), Ok(()));
        let s = sent(&dir);
        assert_eq!(s.matches("split t direction up").count(), 2);
        assert!(s.ends_with("\tinput text \"KIRI_AGENT=claude claude\" to t\n\tsend key \"enter\" to t\nend tell\n"), "{s}");
        assert_eq!(e.ghostty.target.as_deref(), Some("term-1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The split belongs to its tab page (#119): in another, kiri's terminal
    /// is zoomed, back there it is not. Not for going there and back inside
    /// `:normal`; nothing at all with no split.
    #[test]
    fn tab_pages() {
        let dir = tmp("tabs");
        let mut e = editor(&dir);
        e.resize(40, 12);
        let zoom = zoom_script("/dev/ttys999");
        let zooms = |d: &Path| sent(d).matches("toggle_split_zoom").count();
        e.feed_str(":tabnew<CR>gT:tabonly<CR>");
        assert_eq!(sent(&dir), "");
        e.feed_str(":Claude<CR>");
        assert_eq!(zooms(&dir), 0);
        e.feed_str(":tabnew<CR>");
        assert_eq!((zooms(&dir), e.ghostty.zoom.on), (1, true));
        assert!(sent(&dir).ends_with(&zoom), "{}", sent(&dir));
        assert!(zoom.contains("\t\tset t to first terminal whose tty is \"/dev/ttys999\"\n") && zoom.ends_with("\tperform action \"toggle_split_zoom\" on t\nend tell\n"), "{zoom}");
        e.feed_str("gT");
        assert_eq!((zooms(&dir), e.ghostty.zoom.on), (2, false));
        e.feed_str(":normal! gtgT<CR>");
        assert_eq!(zooms(&dir), 2);
        e.feed_str(":normal! gt<CR>");
        assert_eq!((zooms(&dir), e.tab), (3, 1));
        // kiri's terminal shrank instead: the person had zoomed it by hand,
        // so once more; it is looked at once.
        e.resize(40, 10);
        assert_eq!((zooms(&dir), e.ghostty.zoom.on), (4, true));
        e.resize(40, 12);
        assert_eq!(zooms(&dir), 4);
        // Back, and it shrank as asked: nothing more.
        e.feed_str("gT");
        e.resize(40, 8);
        assert_eq!((zooms(&dir), e.ghostty.zoom.on), (5, false));
        // `:Ghostty` in another tab page: the split is that one's, shown.
        e.feed_str("gt");
        assert_eq!(zooms(&dir), 6);
        e.feed_str(":Ghostty<CR>");
        assert_eq!((zooms(&dir), e.ghostty.zoom.on, e.buf().display_name()), (7, false, "[ghostty input]".to_string()));
        assert_eq!(sent(&dir).matches("split t direction up").count(), 1);
        e.feed_str("gT");
        assert_eq!(zooms(&dir), 8);
        // The tab page that owns it closed (the input line is still in this
        // one): this one owns it.
        e.feed_str(":tabclose 2<CR>");
        assert_eq!((e.tabs.len(), zooms(&dir), e.ghostty.zoom.on, e.ghostty.open), (1, 9, false, true));
        // Its input line closed while away: shown again, then closed.
        e.feed_str(":tabnew<CR>");
        assert_eq!(zooms(&dir), 10);
        e.feed_str(":tabclose 1<CR>");
        assert!(!e.ghostty.open);
        assert!(sent(&dir).ends_with(&format!("{zoom}----\n{}", close_script("term-1"))), "{}", sent(&dir));
        assert_eq!((zooms(&dir), e.ghostty.zoom.on), (11, false));
        e.feed_str(":tabnew<CR>gT");
        assert_eq!(zooms(&dir), 11);
        // Quitting away from it: shown again first.
        e.feed_str(":tabonly<CR>:GhosttyRun<CR>:tabnew<CR>");
        assert_eq!((zooms(&dir), e.ghostty.zoom.on), (12, true));
        quit(&mut e);
        assert!(sent(&dir).ends_with(&format!("{zoom}----\n{}", close_script("term-1"))), "{}", sent(&dir));
        assert_eq!(zooms(&dir), 13);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
