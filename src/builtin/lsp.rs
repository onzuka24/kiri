//! The LSP client (#143): language servers give the diagnostics, the way to
//! a definition and the references.
//!
//! #10's third kind: a Cargo feature (`lsp`) left out of the default build,
//! and off even when built. With 'lsp' on, a buffer whose 'filetype' has a
//! server in 'lspservers' starts the server the first time one is shown
//! (only with a screen, #52), or when a key asks the server something. One
//! server runs for each command and project root (the nearest directory
//! with `.git`, else the file's directory).
//!
//! Each server has two threads: one writes to its standard input, one
//! reads its standard output (`Content-Length` frames of JSON-RPC). The
//! editor never waits for a server while a screen is there: what is read
//! comes back through a channel and `Editor::waker`, and the screen's loop
//! takes it (`take`). The text goes as a whole (`didChange` with the full
//! text): the editor hands the writer a copy of the rope (O(1)) after each
//! batch of events, and the writer sends the newest one when nothing came
//! for `DEBOUNCE`, or before any other message.
//!
//! Positions: the client offers `utf-8` and `utf-16` and takes what the
//! server picks; columns are turned from and to characters with the line
//! at hand.
//!
//! The diagnostics of a file are kept by its path (`Lsp::diags`), and an
//! open buffer has a copy (`Buffer::diags`) for the sign column, `]d` and
//! the message of the cursor line. As the quickfix entries, they do not
//! follow edits: the server sends them again.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use ropey::Rope;
use serde_json::{json, Value};

use super::quickfix::Entry;
use crate::popup::{Owner, Popup};
use super::{file_url, url_path};
use crate::buffer::Pos;
use crate::editor::{same_file, Editor, Mode, Waker};
use crate::key::{Builtin, Key};

/// How long the writer waits for more changes before it sends the text.
const DEBOUNCE: Duration = Duration::from_millis(150);
/// How long a request waits for its answer without a screen.
const WAIT: Duration = Duration::from_secs(10);
/// The errors of an answer that are not worth a message.
const CONTENT_MODIFIED: i64 = -32801;
const REQUEST_CANCELLED: i64 = -32800;

// ---- positions --------------------------------------------------------------

/// What a column of the protocol counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enc {
    Utf8,
    Utf16,
    Utf32,
}

impl Enc {
    /// The `positionEncoding` a server picked (UTF-16 when it said none).
    fn of(name: Option<&str>) -> Enc {
        match name {
            Some("utf-8") => Enc::Utf8,
            Some("utf-32") => Enc::Utf32,
            _ => Enc::Utf16,
        }
    }

    fn len(self, c: char) -> usize {
        match self {
            Enc::Utf8 => c.len_utf8(),
            Enc::Utf16 => c.len_utf16(),
            Enc::Utf32 => 1,
        }
    }
}

/// The column of character `col` of `line`, in units of `enc`.
fn to_units(line: &str, col: usize, enc: Enc) -> usize {
    line.chars().take(col).map(|c| enc.len(c)).sum()
}

/// The character of `line` that holds unit `units` of `enc` (the end of
/// the line if it is past it).
fn to_chars(line: &str, units: usize, enc: Enc) -> usize {
    let mut n = 0;
    for (i, c) in line.chars().enumerate() {
        n += enc.len(c);
        if n > units {
            return i;
        }
    }
    line.chars().count()
}

/// The byte column (from 1) of the character at `units` of `line`, as a
/// quickfix entry has it.
fn byte_col(line: &str, units: usize, enc: Enc) -> usize {
    line.chars().take(to_chars(line, units, enc)).map(char::len_utf8).sum::<usize>() + 1
}

// ---- diagnostics ------------------------------------------------------------

/// One diagnostic, where it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diag {
    /// From 0.
    pub line: usize,
    /// The column in units of `enc`.
    pub unit: usize,
    pub enc: Enc,
    /// `E` (an error), `W` (a warning), `I` (information) or `H` (a hint),
    /// as the sign column shows it.
    pub kind: char,
    pub message: String,
    /// Who found it (`rustc`, `rust-analyzer`), if the server says.
    pub source: String,
    /// As the server sent it: given back with a request for code actions.
    pub raw: Value,
}

impl Diag {
    /// Its column in characters of `line`.
    fn col(&self, line: &str) -> usize {
        to_chars(line, self.unit, self.enc)
    }

    /// As the message line shows it: the kind, the first line of the
    /// message and who found it.
    fn echo(&self) -> String {
        let word = match self.kind {
            'E' => "error",
            'W' => "warning",
            'I' => "info",
            _ => "hint",
        };
        let first = self.message.lines().next().unwrap_or("");
        let src = if self.source.is_empty() { String::new() } else { format!(" [{}]", self.source) };
        format!("{word}: {first}{src}")
    }
}

/// The more severe first.
fn severity(kind: char) -> usize {
    "EWIH".find(kind).unwrap_or(4)
}

/// The diagnostics of a `publishDiagnostics`, in order of place.
fn diags_of(list: &[Value], enc: Enc) -> Vec<Diag> {
    let mut v: Vec<Diag> = list
        .iter()
        .filter_map(|d| {
            let s = &d["range"]["start"];
            Some(Diag {
                line: s["line"].as_u64()? as usize,
                unit: s["character"].as_u64()? as usize,
                enc,
                kind: match d["severity"].as_u64() {
                    Some(2) => 'W',
                    Some(3) => 'I',
                    Some(4) => 'H',
                    _ => 'E',
                },
                message: d["message"].as_str().unwrap_or("").to_string(),
                source: d["source"].as_str().unwrap_or("").to_string(),
                raw: d.clone(),
            })
        })
        .collect();
    v.sort_by_key(|d| (d.line, d.unit, severity(d.kind)));
    v
}

// ---- 'lspservers' -----------------------------------------------------------

/// The items of 'lspservers': `{filetype}:{command}`, split at the commas
/// (`\,` is a comma of a command).
pub fn servers(v: &str) -> Result<Vec<(String, String)>, String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut it = v.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some(',') => cur.push(','),
                Some(c) => {
                    cur.push('\\');
                    cur.push(c);
                }
                None => cur.push('\\'),
            },
            ',' => items.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    items.push(cur);
    items
        .into_iter()
        .filter(|i| !i.is_empty())
        .map(|i| match i.split_once(':') {
            Some((ft, cmd)) if !ft.is_empty() && !cmd.trim().is_empty() => Ok((ft.to_string(), cmd.trim().to_string())),
            _ => Err(format!("{i}: not {{filetype}}:{{command}}")),
        })
        .collect()
}

/// A server's name: the file name of its program (`rust-analyzer`).
fn server_name(cmd: &str) -> String {
    let w = cmd.split_whitespace().next().unwrap_or("");
    Path::new(w).file_name().map_or_else(|| w.to_string(), |n| n.to_string_lossy().into_owned())
}

/// The `languageId` of a 'filetype' (the same name, but a few).
fn language_id(ft: &str) -> &str {
    match ft {
        "sh" | "bash" | "zsh" => "shellscript",
        ft => ft,
    }
}

/// The project a file is in: the nearest directory with `.git`, else the
/// file's directory.
fn root_of(path: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new("/"));
    dir.ancestors().find(|d| d.join(".git").exists()).unwrap_or(dir).to_path_buf()
}

// ---- the threads ------------------------------------------------------------

/// From a server's reader to the editor.
enum In {
    /// The answer to `initialize` came: the server is ready.
    Ready(Enc),
    /// An answer, or its error's code and message.
    Reply(i64, Result<Value, (i64, String)>),
    Diagnostics(String, Vec<Value>),
    /// `window/showMessage`: its type (1 an error ... 4 a log) and text.
    Show(u64, String),
    /// What the server is busy with (`$/progress`), empty when done, and
    /// whether some work is still going on.
    Progress(String, bool),
    /// `workspace/applyEdit`: a change the server asks kiri to make (a code
    /// action's command), answered when it is made.
    ApplyEdit(Value, Value),
    /// Its output ended: it stopped.
    Exit,
}

/// To a server's writer.
enum Out {
    /// From the reader: `initialize` was answered.
    Ready(Enc),
    Open { uri: String, lang: String, version: i64, text: Rope, empty: bool },
    Change { uri: String, version: i64, text: Rope, empty: bool },
    Save(String),
    Close(String),
    /// A request: `params`, with the document and, from `places` (line,
    /// column in characters, the line's text), its `position` (one) or
    /// `range` (two), which the writer counts in the server's units.
    Request { id: i64, method: &'static str, uri: Option<String>, places: Vec<(usize, usize, String)>, params: Value },
    /// The answer to a request of the server.
    Reply(Value, Result<Value, (i64, String)>),
    Stop,
}

/// A buffer's text as a file holds it.
fn whole(text: &Rope, empty: bool) -> String {
    if empty {
        return String::new();
    }
    let mut s = text.to_string();
    s.push('\n');
    s
}

fn frame(w: &mut impl Write, v: &Value) -> bool {
    let s = v.to_string();
    write!(w, "Content-Length: {}\r\n\r\n{s}", s.len()).and_then(|_| w.flush()).is_ok()
}

struct Writer {
    w: ChildStdin,
    /// Set when the server is ready; until then, what comes waits in
    /// `queue` (but the answers to the server's requests).
    enc: Option<Enc>,
    queue: Vec<Out>,
    /// The newest text of each document not sent yet.
    changes: Vec<(String, i64, Rope, bool)>,
}

impl Writer {
    fn send(&mut self, v: Value) -> bool {
        frame(&mut self.w, &v)
    }

    fn notify(&mut self, method: &str, params: Value) -> bool {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn flush(&mut self) -> bool {
        for (uri, version, text, empty) in std::mem::take(&mut self.changes) {
            let p = json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": whole(&text, empty)}]});
            if !self.notify("textDocument/didChange", p) {
                return false;
            }
        }
        true
    }

    /// False when the server is gone, or told to stop.
    fn take(&mut self, m: Out) -> bool {
        match m {
            Out::Reply(id, res) => {
                let v = match res {
                    Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
                    Err((code, msg)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}}),
                };
                self.send(v)
            }
            Out::Ready(enc) => {
                self.enc = Some(enc);
                if !self.notify("initialized", json!({})) {
                    return false;
                }
                std::mem::take(&mut self.queue).into_iter().all(|m| self.take(m))
            }
            Out::Stop if self.enc.is_none() => false,
            m if self.enc.is_none() => {
                self.queue.push(m);
                true
            }
            Out::Change { uri, version, text, empty } => {
                match self.changes.iter_mut().find(|c| c.0 == uri) {
                    Some(c) => *c = (uri, version, text, empty),
                    None => self.changes.push((uri, version, text, empty)),
                }
                true
            }
            m => {
                if !self.flush() {
                    return false;
                }
                match m {
                    Out::Open { uri, lang, version, text, empty } => {
                        self.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": lang, "version": version, "text": whole(&text, empty)}}))
                    }
                    Out::Save(uri) => self.notify("textDocument/didSave", json!({"textDocument": {"uri": uri}})),
                    Out::Close(uri) => self.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}})),
                    Out::Request { id, method, uri, places, mut params } => {
                        let enc = self.enc.unwrap_or(Enc::Utf16);
                        let pos = |(l, c, t): &(usize, usize, String)| json!({"line": l, "character": to_units(t, *c, enc)});
                        if !params.is_object() {
                            params = json!({});
                        }
                        if let Some(u) = uri {
                            params["textDocument"] = json!({"uri": u});
                        }
                        match places.as_slice() {
                            [a] => params["position"] = pos(a),
                            [a, b] => params["range"] = json!({"start": pos(a), "end": pos(b)}),
                            _ => {}
                        }
                        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
                    }
                    Out::Stop => {
                        let _ = self.send(json!({"jsonrpc": "2.0", "id": -1, "method": "shutdown"}));
                        let _ = self.send(json!({"jsonrpc": "2.0", "method": "exit"}));
                        false
                    }
                    Out::Reply(..) | Out::Ready(_) | Out::Change { .. } => true,
                }
            }
        }
    }
}

fn write_loop(w: ChildStdin, rx: Receiver<Out>, init: Value) {
    let mut wr = Writer { w, enc: None, queue: Vec::new(), changes: Vec::new() };
    if !wr.send(json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": init})) {
        return;
    }
    loop {
        let m = if wr.changes.is_empty() {
            rx.recv().ok()
        } else {
            match rx.recv_timeout(DEBOUNCE) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => {
                    if !wr.flush() {
                        return;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => None,
            }
        };
        // The editor dropped the server: stop it.
        if !wr.take(m.unwrap_or(Out::Stop)) {
            return;
        }
    }
}

/// One message of the server; None at the end of its output.
fn read_msg(r: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut len = None;
        loop {
            let mut l = String::new();
            if r.read_line(&mut l).ok()? == 0 {
                return None;
            }
            let l = l.trim_end();
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse::<usize>().ok();
                }
            }
        }
        let Some(n) = len else { continue };
        let mut buf = vec![0; n];
        r.read_exact(&mut buf).ok()?;
        return Some(serde_json::from_slice(&buf).unwrap_or(Value::Null));
    }
}

struct Reader {
    key: usize,
    to_ed: Sender<(usize, In)>,
    to_w: Sender<Out>,
    wake: Option<Waker>,
    /// The workspace folders, for `workspace/workspaceFolders`.
    folders: Value,
    /// The titles of the progress going on, by token.
    titles: HashMap<String, String>,
}

impl Reader {
    fn tell(&self, m: In) -> bool {
        let ok = self.to_ed.send((self.key, m)).is_ok();
        if let Some(w) = &self.wake {
            w();
        }
        ok
    }

    fn take(&mut self, v: Value) -> bool {
        match (v["method"].as_str(), v.get("id")) {
            (None, Some(id)) => {
                let id = id.as_i64().unwrap_or(-1);
                let res = match v.get("error") {
                    Some(e) => Err((e["code"].as_i64().unwrap_or(0), e["message"].as_str().unwrap_or("error").to_string())),
                    None => Ok(v["result"].clone()),
                };
                if id != 0 {
                    return self.tell(In::Reply(id, res));
                }
                match res {
                    Ok(r) => {
                        let enc = Enc::of(r["capabilities"]["positionEncoding"].as_str());
                        let _ = self.to_w.send(Out::Ready(enc));
                        self.tell(In::Ready(enc))
                    }
                    Err((_, e)) => {
                        self.tell(In::Show(1, format!("initialize: {e}")));
                        false
                    }
                }
            }
            // A change to make: the editor makes it and answers.
            (Some("workspace/applyEdit"), Some(id)) => self.tell(In::ApplyEdit(id.clone(), v["params"]["edit"].clone())),
            // A request of the server: what a client that keeps no settings
            // answers.
            (Some(m), Some(id)) => {
                let res = match m {
                    "workspace/configuration" => Ok(Value::Array(vec![Value::Null; v["params"]["items"].as_array().map_or(0, Vec::len)])),
                    "workspace/workspaceFolders" => Ok(self.folders.clone()),
                    "client/registerCapability"
                    | "client/unregisterCapability"
                    | "window/workDoneProgress/create"
                    | "window/showMessageRequest"
                    | "workspace/diagnostic/refresh"
                    | "workspace/semanticTokens/refresh"
                    | "workspace/inlayHint/refresh"
                    | "workspace/codeLens/refresh" => Ok(Value::Null),
                    _ => Err((-32601, format!("{m} is not supported"))),
                };
                let _ = self.to_w.send(Out::Reply(id.clone(), res));
                true
            }
            (Some("textDocument/publishDiagnostics"), None) => {
                let p = &v["params"];
                self.tell(In::Diagnostics(p["uri"].as_str().unwrap_or("").to_string(), p["diagnostics"].as_array().cloned().unwrap_or_default()))
            }
            (Some("window/showMessage"), None) => {
                let p = &v["params"];
                self.tell(In::Show(p["type"].as_u64().unwrap_or(4), p["message"].as_str().unwrap_or("").to_string()))
            }
            (Some("$/progress"), None) => {
                let p = &v["params"];
                let (token, val) = (p["token"].to_string(), &p["value"]);
                let text = match val["kind"].as_str() {
                    Some("begin") => {
                        let t = val["title"].as_str().unwrap_or("").to_string();
                        let s = progress(&t, val);
                        self.titles.insert(token, t);
                        s
                    }
                    Some("report") => progress(self.titles.get(&token).map_or("", String::as_str), val),
                    _ => {
                        self.titles.remove(&token);
                        String::new()
                    }
                };
                let busy = !self.titles.is_empty();
                self.tell(In::Progress(text, busy))
            }
            _ => true,
        }
    }
}

fn progress(title: &str, v: &Value) -> String {
    let mut s = title.to_string();
    if let Some(m) = v["message"].as_str() {
        s.push(' ');
        s.push_str(m);
    }
    if let Some(p) = v["percentage"].as_u64() {
        s.push_str(&format!(" {p}%"));
    }
    s.trim().to_string()
}

fn read_loop(out: impl Read, mut rd: Reader) {
    let mut r = BufReader::new(out);
    while let Some(v) = read_msg(&mut r) {
        if !rd.take(v) {
            break;
        }
    }
    rd.tell(In::Exit);
}

/// What kiri can do, as `initialize` tells it.
fn capabilities() -> Value {
    json!({
        "general": {"positionEncodings": ["utf-8", "utf-16"]},
        "textDocument": {
            "synchronization": {"didSave": true},
            "publishDiagnostics": {},
            "definition": {"linkSupport": true},
            "typeDefinition": {"linkSupport": true},
            "implementation": {"linkSupport": true},
            "references": {},
            "hover": {"contentFormat": ["markdown", "plaintext"]},
            "rename": {},
            "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
            "codeAction": {
                "codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports"]}},
                "dataSupport": true,
                "resolveSupport": {"properties": ["edit"]},
            },
        },
        "window": {"workDoneProgress": true, "showMessage": {}},
        "workspace": {"configuration": true, "workspaceFolders": true, "applyEdit": true, "workspaceEdit": {"documentChanges": true}, "executeCommand": {}},
    })
}

// ---- the editor's side ------------------------------------------------------

struct Server {
    key: usize,
    name: String,
    root: PathBuf,
    out: Sender<Out>,
    /// None until the server answered `initialize`.
    enc: Option<Enc>,
    child: Option<Child>,
    progress: String,
    /// Some work it reported (`$/progress`) is going on: reading the
    /// project, `cargo check`.
    busy: bool,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// A buffer a server has open.
struct Doc {
    server: usize,
    uri: String,
    /// The real path.
    path: PathBuf,
    /// `Buffer::version` when the text was last given.
    seen: u64,
    /// The protocol's version: up by one each time (an undo takes the
    /// buffer's back).
    version: i64,
    /// The server sent diagnostics after the text it has now.
    fresh: bool,
}

/// What an answer is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    /// To a place: the one, or the list of them in quickfix.
    Goto,
    /// The references, in quickfix.
    References,
    /// The places, for the RPC's `lsp_result` (`Lsp::results`).
    Rpc,
    /// The hover's text, for the RPC's `lsp_result`.
    RpcHover,
    /// The hover, in a popup.
    Hover,
    /// A `WorkspaceEdit` to make.
    Rename,
    /// The code actions, in a popup to choose from.
    Actions,
    /// A code action with its edit filled in (`codeAction/resolve`): done.
    Resolve,
    /// A command run (`workspace/executeCommand`): nothing to do with it.
    Command,
    /// The symbols of the document, in a popup.
    Symbols,
}

impl Pending {
    /// It shows something where the person is, or moves the cursor: not
    /// worth doing if they went on to another mode meanwhile.
    fn shows(self) -> bool {
        matches!(self, Pending::Goto | Pending::References | Pending::Hover | Pending::Actions | Pending::Symbols)
    }
}

/// What the readers send the editor, with the key of their server.
type Chan = (Sender<(usize, In)>, Receiver<(usize, In)>);

/// The language servers and what goes with them (`Editor::lsp`). Nothing
/// until a buffer needs a server.
#[derive(Default)]
pub struct Lsp {
    chan: Option<Chan>,
    servers: Vec<Server>,
    next_key: usize,
    /// By `Buffer::id`.
    docs: HashMap<usize, Doc>,
    /// The requests not answered, by id: the server and what for.
    pending: HashMap<i64, (usize, Pending)>,
    /// The answers to the RPC's `lsp_request` not fetched yet, by id: the
    /// places (`place_json`), or what went wrong.
    results: HashMap<i64, Result<Value, String>>,
    next_id: i64,
    /// The diagnostics of each file (open or not), and the server's key.
    diags: HashMap<PathBuf, (usize, Vec<Diag>)>,
    /// The servers that would not start or stopped by themselves, with
    /// their root: not started again before `:lsp restart`.
    failed: Vec<(String, PathBuf)>,
    /// Servers `:lsp disable` turned off, by name.
    off: Vec<String>,
    /// Buffers that are not for a server (or whose server stopped), with
    /// the 'filetype' they had then: not looked at again until it changes.
    skip: HashMap<usize, String>,
    /// 'lspservers' when `skip` was made.
    skip_for: String,
    /// `New Name:` is being asked on the command line (`grn`), for this
    /// buffer (`Buffer::id`) and place.
    ask: Option<(usize, Pos)>,
}

impl Lsp {
    fn server(&self, key: usize) -> Option<&Server> {
        self.servers.iter().find(|s| s.key == key)
    }

    fn send(&self, key: usize, m: Out) {
        if let Some(s) = self.server(key) {
            let _ = s.out.send(m);
        }
    }

    fn enc(&self, key: usize) -> Enc {
        self.server(key).and_then(|s| s.enc).unwrap_or(Enc::Utf16)
    }

    fn name(&self, key: usize) -> String {
        self.server(key).map_or_else(|| "lsp".to_string(), |s| s.name.clone())
    }
}

/// Start the server `cmd` for `root`.
fn start(ed: &mut Editor, name: &str, cmd: &str, root: &Path) -> Result<usize, String> {
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let mut child = Command::new(words[0])
        .args(&words[1..])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(format!("{name}: no pipes"));
    };
    let to_ed = ed.lsp.chan.get_or_insert_with(mpsc::channel).0.clone();
    let (to_w, rx) = mpsc::channel();
    let uri = file_url(root);
    let folder = root.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let folders = json!([{"uri": uri, "name": folder}]);
    let init = json!({
        "processId": std::process::id(),
        "clientInfo": {"name": "kiri", "version": env!("CARGO_PKG_VERSION")},
        "rootUri": uri,
        "rootPath": root,
        "workspaceFolders": folders,
        "capabilities": capabilities(),
    });
    std::thread::spawn(move || write_loop(stdin, rx, init));
    let key = ed.lsp.next_key;
    ed.lsp.next_key += 1;
    let rd = Reader { key, to_ed, to_w: to_w.clone(), wake: ed.waker.clone(), folders, titles: HashMap::new() };
    std::thread::spawn(move || read_loop(stdout, rd));
    ed.lsp.servers.push(Server { key, name: name.to_string(), root: root.to_path_buf(), out: to_w, enc: None, child: Some(child), progress: String::new(), busy: false });
    Ok(key)
}

/// Give buffer `i` to its server (started if it is not running). False
/// when the buffer is not for a server; an error when its server would not
/// start. Either way the buffer is not looked at again by `after`.
fn attach(ed: &mut Editor, i: usize) -> Result<bool, String> {
    let (id, ft) = (ed.bufs[i].id, ed.bufs[i].opt.filetype.clone());
    if ed.lsp.docs.contains_key(&id) {
        return Ok(true);
    }
    let res = attach_new(ed, i);
    if !matches!(res, Ok(true)) {
        ed.lsp.skip.insert(id, ft);
    }
    res
}

fn attach_new(ed: &mut Editor, i: usize) -> Result<bool, String> {
    let b = &ed.bufs[i];
    let Some(path) = b.path.as_deref() else { return Ok(false) };
    let specs = servers(&ed.set.lspservers).unwrap_or_default();
    let Some((ft, cmd)) = specs.into_iter().find(|(f, _)| *f == b.opt.filetype) else { return Ok(false) };
    let name = server_name(&cmd);
    if ed.lsp.off.contains(&name) {
        return Ok(false);
    }
    let path = std::fs::canonicalize(path).or_else(|_| std::path::absolute(path)).unwrap_or_else(|_| path.to_path_buf());
    let root = root_of(&path);
    let key = match ed.lsp.servers.iter().find(|s| s.name == name && s.root == root) {
        Some(s) => s.key,
        None if ed.lsp.failed.contains(&(name.clone(), root.clone())) => return Err(format!("{name} is not running (:lsp restart)")),
        None => match start(ed, &name, &cmd, &root) {
            Ok(k) => k,
            Err(e) => {
                ed.lsp.failed.push((name, root));
                return Err(e);
            }
        },
    };
    let b = &ed.bufs[i];
    let uri = file_url(&path);
    let (id, seen) = (b.id, b.version);
    ed.lsp.send(key, Out::Open { uri: uri.clone(), lang: language_id(&ft).to_string(), version: 1, text: b.text.clone(), empty: b.empty });
    ed.lsp.docs.insert(id, Doc { server: key, uri, path: path.clone(), seen, version: 1, fresh: false });
    let d = ed.lsp.diags.get(&path).map(|d| d.1.clone()).unwrap_or_default();
    if !d.is_empty() {
        ed.bufs[i].diags = d;
        ed.sync_layout();
    }
    Ok(true)
}

/// Give the servers the texts that changed; close the buffers that went.
fn sync(ed: &mut Editor) {
    let (bufs, lsp) = (&ed.bufs, &mut ed.lsp);
    let Lsp { docs, servers, .. } = lsp;
    let tell = |key: usize, m: Out| {
        if let Some(s) = servers.iter().find(|s| s.key == key) {
            let _ = s.out.send(m);
        }
    };
    docs.retain(|id, d| {
        let Some(b) = bufs.iter().find(|b| b.id == *id) else {
            tell(d.server, Out::Close(d.uri.clone()));
            return false;
        };
        if b.version != d.seen {
            d.seen = b.version;
            d.version += 1;
            d.fresh = false;
            tell(d.server, Out::Change { uri: d.uri.clone(), version: d.version, text: b.text.clone(), empty: b.empty });
        }
        true
    });
}

/// After a batch of events (the screen's loop): with 'lsp', the buffers
/// shown get their servers and the servers the changes; 'lsp' turned off
/// stops them all.
pub fn after(ed: &mut Editor) {
    if !ed.set.lsp {
        if !ed.lsp.servers.is_empty() {
            let keys: Vec<usize> = ed.lsp.servers.iter().map(|s| s.key).collect();
            keys.into_iter().for_each(|k| stop_server(ed, k));
            ed.lsp.skip.clear();
        }
        return;
    }
    if ed.lsp.skip_for != ed.set.lspservers {
        ed.lsp.skip.clear();
        ed.lsp.skip_for = ed.set.lspservers.clone();
    }
    if ed.has_screen {
        for i in 0..ed.bufs.len() {
            let b = &ed.bufs[i];
            if ed.lsp.docs.contains_key(&b.id) || ed.lsp.skip.get(&b.id) == Some(&b.opt.filetype) {
                continue;
            }
            if let Err(e) = attach(ed, i) {
                ed.msg = Some((e, true));
            }
        }
    }
    sync(ed);
}

/// Buffer `i` was written: its server hears it (`didSave`), after the text.
pub fn written(ed: &mut Editor, i: usize) {
    let id = ed.bufs[i].id;
    if !ed.lsp.docs.contains_key(&id) {
        return;
    }
    sync(ed);
    if let Some(d) = ed.lsp.docs.get(&id) {
        ed.lsp.send(d.server, Out::Save(d.uri.clone()));
    }
}

/// Take what the servers sent (the screen's loop, woken by a reader).
pub fn take(ed: &mut Editor) {
    while let Some((key, m)) = ed.lsp.chan.as_ref().and_then(|c| c.1.try_recv().ok()) {
        handle(ed, key, m, true);
    }
}

/// Wait up to `d` for something from the servers and take it, and what
/// came with it. False if nothing came.
#[cfg(test)]
fn wait(ed: &mut Editor, d: Duration) -> bool {
    let Some(m) = ed.lsp.chan.as_ref().and_then(|c| c.1.recv_timeout(d).ok()) else { return false };
    handle(ed, m.0, m.1, false);
    while let Some((key, m)) = ed.lsp.chan.as_ref().and_then(|c| c.1.try_recv().ok()) {
        handle(ed, key, m, false);
    }
    true
}

/// `bg`: from the screen's loop, not inside a key.
fn handle(ed: &mut Editor, key: usize, m: In, bg: bool) {
    match m {
        In::Ready(enc) => {
            if let Some(s) = ed.lsp.servers.iter_mut().find(|s| s.key == key) {
                s.enc = Some(enc);
            }
        }
        In::Progress(t, busy) => {
            if let Some(s) = ed.lsp.servers.iter_mut().find(|s| s.key == key) {
                s.progress = t;
                s.busy = busy;
            }
        }
        In::Show(kind, text) if kind <= 2 => {
            let name = ed.lsp.name(key);
            ed.msg = Some((format!("{name}: {text}"), kind == 1));
        }
        In::Show(..) => {}
        In::Diagnostics(uri, list) => diagnostics(ed, key, &uri, &list),
        In::Reply(id, res) => {
            let Some((server, what)) = ed.lsp.pending.remove(&id) else { return };
            if matches!(what, Pending::Rpc | Pending::RpcHover) {
                let enc = ed.lsp.enc(server);
                let r = res.map(|v| if what == Pending::RpcHover { json!({"hover": hover_text(&v)}) } else { json!({"locations": places_json(ed, &locations(&v), enc)}) });
                let r = r.map_err(|(_, e)| e);
                ed.lsp.results.insert(id, r);
                return;
            }
            match res {
                // The text changed while the server was at it, or it gave
                // up: nothing to say (Neovim says nothing either).
                Err((CONTENT_MODIFIED | REQUEST_CANCELLED, _)) => {}
                Err((_, e)) => ed.msg = Some((format!("{}: {e}", ed.lsp.name(server)), true)),
                // What the person is no longer waiting for.
                Ok(_) if bg && ed.mode != Mode::Normal && what.shows() => {}
                Ok(v) => {
                    let enc = ed.lsp.enc(server);
                    if let Err(e) = answer(ed, server, what, &v, enc) {
                        ed.msg = Some((e, true));
                    }
                    if bg {
                        ed.finish_key();
                    }
                }
            }
        }
        In::ApplyEdit(id, edit) => {
            let enc = ed.lsp.enc(key);
            let r = match apply_edit(ed, &edit, enc) {
                Ok(_) => json!({"applied": true}),
                Err(e) => json!({"applied": false, "failureReason": e}),
            };
            ed.lsp.send(key, Out::Reply(id, Ok(r)));
        }
        In::Exit => {
            // One stopped on purpose is gone already.
            let Some(pos) = ed.lsp.servers.iter().position(|s| s.key == key) else { return };
            let s = ed.lsp.servers.remove(pos);
            ed.lsp.failed.push((s.name.clone(), s.root.clone()));
            forget(ed, key);
            ed.msg = Some((format!("{}: the language server stopped (:lsp restart)", s.name), true));
        }
    }
}

/// The diagnostics of a file came.
fn diagnostics(ed: &mut Editor, key: usize, uri: &str, list: &[Value]) {
    let path = url_path(uri);
    let list = diags_of(list, ed.lsp.enc(key));
    let mut changed = false;
    for (id, d) in &mut ed.lsp.docs {
        if d.path == path {
            d.fresh = true;
            if let Some(b) = ed.bufs.iter_mut().find(|b| b.id == *id) {
                changed |= b.diags.is_empty() != list.is_empty();
                b.diags = list.clone();
            }
        }
    }
    if list.is_empty() {
        ed.lsp.diags.remove(&path);
    } else {
        ed.lsp.diags.insert(path, (key, list));
    }
    // The sign column came or went.
    if changed {
        ed.sync_layout();
    }
}

/// What a stopped server had: its buffers (looked at again only when their
/// 'filetype' changes), diagnostics and requests.
fn forget(ed: &mut Editor, key: usize) {
    let ids: Vec<usize> = ed.lsp.docs.iter().filter(|(_, d)| d.server == key).map(|(id, _)| *id).collect();
    for id in ids {
        ed.lsp.docs.remove(&id);
        if let Some(b) = ed.bufs.iter_mut().find(|b| b.id == id) {
            b.diags.clear();
            ed.lsp.skip.insert(id, b.opt.filetype.clone());
        }
    }
    ed.lsp.diags.retain(|_, d| d.0 != key);
    let gone: Vec<i64> = ed.lsp.pending.iter().filter(|(_, p)| p.0 == key && matches!(p.1, Pending::Rpc | Pending::RpcHover)).map(|(id, _)| *id).collect();
    for id in gone {
        ed.lsp.results.insert(id, Err("the language server stopped".into()));
    }
    ed.lsp.pending.retain(|_, p| p.0 != key);
    ed.sync_layout();
}

/// Wait (without a screen) at most a few seconds: a server busy reading
/// the project at first may need them.
fn reap(mut c: Child) {
    std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            if let Ok(Some(_)) = c.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = c.kill();
        let _ = c.wait();
    });
}

fn stop_server(ed: &mut Editor, key: usize) {
    let Some(pos) = ed.lsp.servers.iter().position(|s| s.key == key) else { return };
    let mut s = ed.lsp.servers.remove(pos);
    let _ = s.out.send(Out::Stop);
    if let Some(c) = s.child.take() {
        reap(c);
    }
    forget(ed, key);
}

/// kiri ends: the servers are told to stop, and stopped if they have not
/// within a second.
pub fn quit(ed: &mut Editor) {
    let mut children = Vec::new();
    for s in &mut ed.lsp.servers {
        let _ = s.out.send(Out::Stop);
        children.extend(s.child.take());
    }
    let end = Instant::now() + Duration::from_secs(1);
    while !children.is_empty() && Instant::now() < end {
        children.retain_mut(|c| !matches!(c.try_wait(), Ok(Some(_))));
        std::thread::sleep(Duration::from_millis(10));
    }
    for mut c in children {
        let _ = c.kill();
        let _ = c.wait();
    }
    ed.lsp.servers.clear();
}

// ---- asking a server --------------------------------------------------------

/// The current buffer, given to its server: an error if 'lsp' is off or
/// the buffer has no server.
fn here(ed: &mut Editor) -> Result<(), String> {
    if !ed.set.lsp {
        return Err("The language servers are off (:lsp enable)".into());
    }
    let i = ed.cur;
    // Asked for: a server that is not running is tried again.
    ed.lsp.skip.remove(&ed.bufs[i].id);
    if !attach(ed, i)? {
        let b = ed.buf();
        return Err(match b.path {
            None => "No language server for a buffer without a file".into(),
            Some(_) => format!("No language server for filetype \"{}\" ('lspservers')", b.opt.filetype),
        });
    }
    sync(ed);
    Ok(())
}

/// Ask the server of the current buffer `method` at the cursor. Without a
/// screen, waits for the answer.
fn request(ed: &mut Editor, method: &'static str, what: Pending) -> Result<(), String> {
    let params = if what == Pending::References { json!({"context": {"includeDeclaration": true}}) } else { Value::Null };
    ask(ed, method, what, None, params)
}

/// Ask the server of the current buffer `method` about the document, at
/// `at` (the cursor if None; one place, or two for a range, the end not in
/// it; none for the whole document), with `params`.
fn ask(ed: &mut Editor, method: &'static str, what: Pending, at: Option<&[Pos]>, params: Value) -> Result<(), String> {
    here(ed)?;
    let b = ed.buf();
    let place = |p: &Pos| (p.line, p.col, b.line_string(p.line));
    let places = match at {
        None => vec![place(&b.cursor)],
        Some(at) => at.iter().map(place).collect(),
    };
    let d = &ed.lsp.docs[&b.id];
    let (server, uri) = (d.server, d.uri.clone());
    call(ed, server, method, Some(uri), places, params, what).map(|_| ())
}

/// Send a request to `server`. Without a screen, waits for the answer (but
/// the RPC's own, which never waits). Its id.
fn call(ed: &mut Editor, server: usize, method: &'static str, uri: Option<String>, places: Vec<(usize, usize, String)>, params: Value, what: Pending) -> Result<i64, String> {
    ed.lsp.next_id += 1;
    let id = ed.lsp.next_id;
    ed.lsp.send(server, Out::Request { id, method, uri, places, params });
    ed.lsp.pending.insert(id, (server, what));
    if ed.waker.is_none() && !matches!(what, Pending::Rpc | Pending::RpcHover) {
        wait_for(ed, id)?;
    }
    Ok(id)
}

fn wait_for(ed: &mut Editor, id: i64) -> Result<(), String> {
    let end = Instant::now() + WAIT;
    while ed.lsp.pending.contains_key(&id) {
        let left = end.saturating_duration_since(Instant::now());
        match ed.lsp.chan.as_ref().map(|c| c.1.recv_timeout(left)) {
            Some(Ok((key, m))) => handle(ed, key, m, false),
            _ => {
                ed.lsp.pending.remove(&id);
                return Err("The language server did not answer".into());
            }
        }
    }
    Ok(())
}

/// The places of an answer: a `Location`, a list of them or of
/// `LocationLink`s, or null. (path, line, column in units)
fn locations(v: &Value) -> Vec<(PathBuf, usize, usize)> {
    let one = |l: &Value| {
        let uri = l.get("targetUri").or_else(|| l.get("uri"))?.as_str()?;
        let s = &l.get("targetSelectionRange").or_else(|| l.get("range"))?["start"];
        Some((url_path(uri), s["line"].as_u64()? as usize, s["character"].as_u64()? as usize))
    };
    match v {
        Value::Array(a) => a.iter().filter_map(one).collect(),
        Value::Null => Vec::new(),
        v => one(v).into_iter().collect(),
    }
}

fn answer(ed: &mut Editor, server: usize, what: Pending, v: &Value, enc: Enc) -> Result<(), String> {
    match what {
        Pending::Goto | Pending::References => {
            let locs = locations(v);
            match (what, locs.len()) {
                (Pending::Goto, 0) => ed.info("No locations found"),
                (_, 0) => ed.info("No references found"),
                (Pending::Goto, 1) => {
                    let (p, l, u) = &locs[0];
                    goto(ed, p, *l, *u, enc)?;
                }
                _ => {
                    let entries = entries(ed, &locs, enc);
                    ed.qf_set(entries);
                    ed.qf_open(None)?;
                }
            }
        }
        Pending::Hover => hover(ed, v),
        Pending::Rename if v.is_null() => ed.info("Nothing to rename"),
        Pending::Rename => {
            let n = apply_edit(ed, v, enc)?;
            ed.info(format!("{n} file{} changed", if n == 1 { "" } else { "s" }));
        }
        Pending::Actions => actions(ed, server, v),
        Pending::Resolve => run_action(ed, server, v)?,
        Pending::Symbols => symbols(ed, v, enc),
        Pending::Command | Pending::Rpc | Pending::RpcHover => {}
    }
    Ok(())
}

// ---- changes the servers give -------------------------------------------------

/// Make a `WorkspaceEdit`: each file's edits as one undo step of its
/// buffer (opened in the background if it is not open; written by no one).
/// Where every edit goes is found before any goes in. How many files
/// changed.
fn apply_edit(ed: &mut Editor, edit: &Value, enc: Enc) -> Result<usize, String> {
    let mut files: Vec<(PathBuf, Vec<Value>)> = Vec::new();
    if let Some(dc) = edit.get("documentChanges").and_then(Value::as_array) {
        for c in dc {
            if let Some(k) = c.get("kind").and_then(Value::as_str) {
                return Err(format!("The change would {k} a file: kiri makes only changes to text"));
            }
            files.push((url_path(c["textDocument"]["uri"].as_str().unwrap_or("")), c["edits"].as_array().cloned().unwrap_or_default()));
        }
    } else if let Some(ch) = edit.get("changes").and_then(Value::as_object) {
        for (uri, edits) in ch {
            files.push((url_path(uri), edits.as_array().cloned().unwrap_or_default()));
        }
    }
    let mut plan = Vec::new();
    for (p, edits) in files.into_iter().filter(|f| !f.1.is_empty()) {
        let i = ed.open_background(&p)?;
        let b = &ed.bufs[i];
        let at = |pos: &Value| {
            let l = pos["line"].as_u64().unwrap_or(0) as usize;
            if l > b.last_line() {
                return b.text.len_chars();
            }
            let c = to_chars(&b.line_string(l), pos["character"].as_u64().unwrap_or(0) as usize, enc);
            b.pos_to_idx(Pos::new(l, c))
        };
        let spans: Vec<(usize, usize, String)> = edits.iter().map(|e| (at(&e["range"]["start"]), at(&e["range"]["end"]), e["newText"].as_str().unwrap_or("").to_string())).collect();
        // LSP forbids overlapping edits; a server that sends them gets none
        // made, in any file, rather than a text made on another's text.
        let ranges: Vec<(usize, usize)> = spans.iter().map(|s| (s.0, s.1)).collect();
        if ranges.iter().any(|r| r.1 < r.0) || crate::rpc::overlap(&ranges, &crate::rpc::text_order(&ranges)) {
            return Err(format!("The server's edits to {} overlap", p.display()));
        }
        plan.push((i, spans));
    }
    let n = plan.len();
    for (i, spans) in plan {
        crate::rpc::apply_edits(ed, i, spans, false);
    }
    Ok(n)
}

// ---- hover, renaming, code actions, symbols -----------------------------------

/// The widest line of the hover: longer ones are wrapped at blanks.
const HOVER_WIDTH: usize = 78;

/// The text of a hover: its `MarkupContent`, `MarkedString` or list of them.
fn hover_text(v: &Value) -> String {
    let one = |m: &Value| match m {
        Value::String(s) => s.clone(),
        m => m["value"].as_str().unwrap_or("").to_string(),
    };
    match &v["contents"] {
        Value::Array(a) => a.iter().map(one).collect::<Vec<_>>().join("\n---\n"),
        c => one(c),
    }
}

/// Markdown as the lines of a popup: the fences of the code blocks and the
/// blank lines at the ends and in a row left out, the long lines wrapped.
fn hover_lines(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in text.lines().map(str::trim_end) {
        if l.trim_start().starts_with("```") || (l.is_empty() && out.last().is_none_or(String::is_empty)) {
            continue;
        }
        if l.chars().count() <= HOVER_WIDTH {
            out.push(l.to_string());
            continue;
        }
        let mut cur = String::new();
        for w in l.split(' ') {
            if !cur.is_empty() && cur.chars().count() + 1 + w.chars().count() > HOVER_WIDTH {
                out.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
        out.push(cur);
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

/// `K`: what the server says of the name under the cursor, in a popup.
fn hover(ed: &mut Editor, v: &Value) {
    let lines = hover_lines(&hover_text(v));
    if lines.is_empty() {
        return ed.info("No information available");
    }
    let mut p = Popup::new("Hover", Owner::Hover, lines);
    p.tail = false;
    ed.open_popup(p);
}

/// `grn`: the new name, asked on the command line (the name under the
/// cursor to start from).
fn rename(ed: &mut Editor) -> Result<(), String> {
    here(ed)?;
    let b = ed.buf();
    let line: Vec<char> = b.line_string(b.cursor.line).chars().collect();
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let col = b.cursor.col.min(line.len());
    let s = line[..col].iter().rposition(|c| !word(c)).map_or(0, |i| i + 1);
    let e = line[col..].iter().position(|c| !word(c)).map_or(line.len(), |i| col + i);
    let name: String = line[s..e.max(s)].iter().collect();
    ed.lsp.ask = Some((b.id, b.cursor));
    ed.enter_cmdline(crate::editor::CmdKind::Prompt, name);
    Ok(())
}

/// The question on the command line, while one of these is asked.
pub(crate) fn prompt(ed: &Editor) -> Option<&'static str> {
    ed.lsp.ask.map(|_| "New Name: ")
}

/// The command line was answered: true if it was this question. An empty
/// answer does nothing.
pub(crate) fn answered(ed: &mut Editor, text: &str) -> bool {
    let Some((id, at)) = ed.lsp.ask.take() else { return false };
    let name = text.trim();
    if name.is_empty() {
        return true;
    }
    if ed.buf().id != id {
        ed.error("The buffer changed: nothing renamed");
        return true;
    }
    ed.bufm().cursor = at;
    if let Err(e) = ask(ed, "textDocument/rename", Pending::Rename, None, json!({"newName": name})) {
        ed.error(e);
    }
    true
}

/// The command line was left without an answer.
pub(crate) fn cancel(ed: &mut Editor) {
    ed.lsp.ask = None;
}

/// `gra`: the code actions at the cursor or for the lines selected, with
/// the diagnostics of those lines.
fn code_action(ed: &mut Editor) -> Result<(), String> {
    let (s, e) = if matches!(ed.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock) {
        let (s, e) = ed.visual_bounds();
        let lines = ed.mode == Mode::VisualLine;
        ed.exit_visual();
        let b = ed.buf();
        if lines {
            (Pos::new(s.line, 0), Pos::new(e.line, b.line_len(e.line)))
        } else {
            (s, Pos::new(e.line, (e.col + 1).min(b.line_len(e.line))))
        }
    } else {
        let c = ed.buf().cursor;
        (c, c)
    };
    let raw: Vec<Value> = ed.buf().diags.iter().filter(|d| (s.line..=e.line).contains(&d.line)).map(|d| d.raw.clone()).collect();
    ask(ed, "textDocument/codeAction", Pending::Actions, Some(&[s, e]), json!({"context": {"diagnostics": raw, "triggerKind": 1}}))
}

fn actions(ed: &mut Editor, server: usize, v: &Value) {
    let list: Vec<Value> = v.as_array().map(|a| a.iter().filter(|a| a.get("disabled").is_none()).cloned().collect()).unwrap_or_default();
    if list.is_empty() {
        return ed.info("No code actions available");
    }
    let items = list.iter().map(|a| a["title"].as_str().unwrap_or("?").to_string()).collect();
    let mut p = Popup::new("Code actions", Owner::LspActions(server, list), items);
    p.tail = false;
    ed.open_popup(p);
}

/// A code action chosen: its edit, then its command; one without either
/// is first filled in by the server (`codeAction/resolve`). A `Command`
/// is run as it is.
fn run_action(ed: &mut Editor, server: usize, a: &Value) -> Result<(), String> {
    let command = |ed: &mut Editor, c: &Value| {
        let params = json!({"command": c["command"], "arguments": c.get("arguments").cloned().unwrap_or(json!([]))});
        call(ed, server, "workspace/executeCommand", None, Vec::new(), params, Pending::Command).map(|_| ())
    };
    if a["command"].is_string() {
        return command(ed, a);
    }
    if a.get("edit").is_none() && a.get("command").is_none() {
        if a.get("data").is_some() {
            call(ed, server, "codeAction/resolve", None, Vec::new(), a.clone(), Pending::Resolve)?;
        }
        return Ok(());
    }
    if let Some(edit) = a.get("edit") {
        apply_edit(ed, edit, ed.lsp.enc(server))?;
    }
    if let Some(c) = a.get("command").filter(|c| c.is_object()) {
        command(ed, c)?;
    }
    Ok(())
}

/// The name of a `SymbolKind`.
fn symbol_kind(k: u64) -> &'static str {
    const KINDS: [&str; 26] = [
        "file", "module", "namespace", "package", "class", "method", "property", "field", "constructor", "enum", "interface", "function", "variable", "constant", "string", "number", "boolean", "array", "object", "key", "null", "enum member", "struct", "event", "operator", "type parameter",
    ];
    KINDS.get((k as usize).wrapping_sub(1)).copied().unwrap_or("symbol")
}

/// `gO`: the symbols of the document (nested ones indented), in a popup to
/// narrow down; `<CR>` goes to one.
fn symbols(ed: &mut Editor, v: &Value, enc: Enc) {
    fn walk(list: &[Value], depth: usize, items: &mut Vec<String>, places: &mut Vec<(usize, usize)>) {
        for s in list {
            let r = s.get("selectionRange").unwrap_or(&s["location"]["range"]);
            let (l, u) = (r["start"]["line"].as_u64().unwrap_or(0) as usize, r["start"]["character"].as_u64().unwrap_or(0) as usize);
            items.push(format!("{}{}  {}  {}", "  ".repeat(depth), s["name"].as_str().unwrap_or("?"), symbol_kind(s["kind"].as_u64().unwrap_or(0)), l + 1));
            places.push((l, u));
            if let Some(c) = s["children"].as_array() {
                walk(c, depth + 1, items, places);
            }
        }
    }
    let (mut items, mut places) = (Vec::new(), Vec::new());
    walk(v.as_array().map_or(&[][..], Vec::as_slice), 0, &mut items, &mut places);
    if items.is_empty() {
        return ed.info("No symbols found");
    }
    let mut p = Popup::new("Symbols", Owner::LspSymbols(ed.buf().id, enc, places), items);
    p.tail = false;
    ed.open_popup(p);
}

/// `<CR>` on item `i` of a popup of these.
pub(crate) fn chosen(ed: &mut Editor, owner: Owner, i: usize) {
    let res = match owner {
        Owner::LspActions(server, list) => run_action(ed, server, &list[i]),
        Owner::LspSymbols(id, enc, places) => match ed.bufs.iter().position(|b| b.id == id) {
            Some(bi) => {
                if bi == ed.cur {
                    ed.set_pcmark();
                } else {
                    ed.switch_buffer(bi);
                }
                let (l, u) = places[i];
                let b = ed.bufm();
                let l = l.min(b.last_line());
                let col = to_chars(&b.line_string(l), u, enc).min(b.line_len(l).saturating_sub(1));
                b.cursor = Pos::new(l, col);
                Ok(())
            }
            None => Err("The buffer of the symbols is gone".into()),
        },
        _ => Ok(()),
    };
    if let Err(e) = res {
        ed.error(e);
    }
    ed.finish_key();
}

/// To a place: a jump (`CTRL-O` comes back).
fn goto(ed: &mut Editor, path: &Path, line: usize, unit: usize, enc: Enc) -> Result<(), String> {
    match ed.bufs.iter().position(|b| b.path.as_deref().is_some_and(|q| same_file(q, path))) {
        Some(i) if i == ed.cur => ed.set_pcmark(),
        Some(i) => ed.switch_buffer(i),
        None => ed.open(path)?,
    }
    let b = ed.bufm();
    let l = line.min(b.last_line());
    let col = to_chars(&b.line_string(l), unit, enc).min(b.line_len(l).saturating_sub(1));
    b.cursor = Pos::new(l, col);
    Ok(())
}

/// Line `l` of `p`: from its buffer if it is open, else from the file
/// (read once into `files`).
fn line_of(ed: &Editor, files: &mut HashMap<PathBuf, Vec<String>>, p: &Path, l: usize) -> String {
    if let Some(b) = ed.bufs.iter().find(|b| b.path.as_deref().is_some_and(|q| same_file(q, p))) {
        return if l <= b.last_line() { b.line_string(l) } else { String::new() };
    }
    let lines = files.entry(p.to_path_buf()).or_insert_with(|| std::fs::read_to_string(p).map(|s| s.lines().map(String::from).collect()).unwrap_or_default());
    lines.get(l).cloned().unwrap_or_default()
}

/// Quickfix entries of places: their lines as the text.
fn entries(ed: &Editor, locs: &[(PathBuf, usize, usize)], enc: Enc) -> Vec<Entry> {
    let mut files = HashMap::new();
    locs.iter()
        .map(|(p, l, u)| {
            let text = line_of(ed, &mut files, p, *l);
            Entry { path: Some(p.clone()), line: l + 1, col: byte_col(&text, *u, enc), text: text.trim().to_string(), valid: true, ..Default::default() }
        })
        .collect()
}

/// Places as the RPC gives them: the path, the line and the column (from
/// 0, in characters) and the line's text.
fn places_json(ed: &Editor, locs: &[(PathBuf, usize, usize)], enc: Enc) -> Vec<Value> {
    let mut files = HashMap::new();
    locs.iter()
        .map(|(p, l, u)| {
            let text = line_of(ed, &mut files, p, *l);
            json!({"path": p, "line": l, "col": to_chars(&text, *u, enc), "text": text.trim()})
        })
        .collect()
}

/// `<Plug>(kiri-lsp-definition)`, and `CTRL-]` outside the help.
pub fn definition(ed: &mut Editor) -> Result<(), String> {
    request(ed, "textDocument/definition", Pending::Goto)
}

// ---- the diagnostics' keys --------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Next,
    Prev,
    First,
    Last,
}

/// `]d` `[d` `]D` `[D`: to a diagnostic of this buffer (round the end, as
/// Neovim), a jump; its message on the message line.
fn jump(ed: &mut Editor, step: Step, count: usize) {
    let b = ed.buf();
    let at: Vec<(Pos, usize)> = b
        .diags
        .iter()
        .enumerate()
        .filter(|(_, d)| d.line <= b.last_line())
        .map(|(i, d)| (Pos::new(d.line, d.col(&b.line_string(d.line)).min(b.line_len(d.line).saturating_sub(1))), i))
        .collect();
    if at.is_empty() {
        ed.info("No more valid diagnostics to move to");
        return;
    }
    let pick = match step {
        Step::First => 0,
        Step::Last => at.len() - 1,
        Step::Next | Step::Prev => {
            let (mut p, mut idx) = (b.cursor, 0);
            for _ in 0..count.max(1) {
                idx = if step == Step::Next { at.iter().position(|(q, _)| *q > p).unwrap_or(0) } else { at.iter().rposition(|(q, _)| *q < p).unwrap_or(at.len() - 1) };
                p = at[idx].0;
            }
            idx
        }
    };
    let (pos, i) = at[pick];
    let text = b.diags[i].echo();
    ed.set_pcmark();
    ed.bufm().cursor = pos;
    ed.info(text);
}

/// With 'lsp', the cursor resting in Normal mode on a line with a
/// diagnostic shows it on the message line (the most severe), unless
/// another message is showing. Only with a screen (#52).
pub(crate) fn echo(ed: &mut Editor) {
    if !ed.set.lsp || !ed.has_screen || ed.msg.is_some() || ed.mode != Mode::Normal || !ed.pending.is_empty() {
        return;
    }
    let b = ed.buf();
    let Some(d) = b.diags.iter().filter(|d| d.line == b.cursor.line).min_by_key(|d| severity(d.kind)) else { return };
    let t = d.echo();
    ed.info(t);
}

/// `<Plug>(kiri-lsp-diagnostics)`: the diagnostics of every file in the
/// quickfix list, its window opened.
fn to_quickfix(ed: &mut Editor) -> Result<(), String> {
    let mut paths: Vec<&PathBuf> = ed.lsp.diags.keys().collect();
    paths.sort();
    let mut files = HashMap::new();
    let mut list = Vec::new();
    for p in paths {
        for d in &ed.lsp.diags[p].1 {
            let text = line_of(ed, &mut files, p, d.line);
            let kind = match d.kind {
                'E' => 'e',
                'W' => 'w',
                'I' => 'i',
                _ => 'n',
            };
            let src = if d.source.is_empty() { String::new() } else { format!(" [{}]", d.source) };
            list.push(Entry { path: Some(p.clone()), line: d.line + 1, col: byte_col(&text, d.unit, d.enc), kind, text: format!("{}{src}", d.message.replace('\n', " ")), valid: true, ..Default::default() });
        }
    }
    if list.is_empty() {
        ed.info("No diagnostics");
        return Ok(());
    }
    ed.qf_set(list);
    ed.qf_open(None)
}

/// The count typed before a key.
fn count(ed: &Editor) -> usize {
    let s: String = ed.pending.iter().map_while(|k| if let Key::Char(c @ '0'..='9') = k { Some(*c) } else { None }).collect();
    s.parse().unwrap_or(1)
}

/// The `<Plug>(kiri-lsp-…)` keys.
pub fn key(ed: &mut Editor, key: Key) -> bool {
    let Key::Builtin(b) = key else { return false };
    let n = count(ed);
    let step = |ed: &mut Editor, s: Step| {
        jump(ed, s, n);
        Ok(())
    };
    let res = match b {
        Builtin::LspDefinition => definition(ed),
        Builtin::LspTypeDefinition => request(ed, "textDocument/typeDefinition", Pending::Goto),
        Builtin::LspImplementation => request(ed, "textDocument/implementation", Pending::Goto),
        Builtin::LspReferences => request(ed, "textDocument/references", Pending::References),
        Builtin::LspDiagnosticNext => step(ed, Step::Next),
        Builtin::LspDiagnosticPrev => step(ed, Step::Prev),
        Builtin::LspDiagnosticFirst => step(ed, Step::First),
        Builtin::LspDiagnosticLast => step(ed, Step::Last),
        Builtin::LspDiagnostics => to_quickfix(ed),
        Builtin::LspHover => request(ed, "textDocument/hover", Pending::Hover),
        Builtin::LspRename => rename(ed),
        Builtin::LspCodeAction => code_action(ed),
        Builtin::LspSymbols => ask(ed, "textDocument/documentSymbol", Pending::Symbols, Some(&[]), Value::Null),
        _ => return false,
    };
    ed.pending.clear();
    if let Err(e) = res {
        ed.error(e);
    }
    true
}

// ---- the RPC and Claude Code ------------------------------------------------

/// A severity as a word.
fn severity_word(kind: char) -> &'static str {
    match kind {
        'E' => "error",
        'W' => "warning",
        'I' => "info",
        _ => "hint",
    }
}

/// The diagnostics of every file (or of `want`), in order of path and
/// place: the path, the line and the column (from 0, in characters).
pub(crate) fn listed(ed: &Editor, want: Option<&Path>) -> Vec<(PathBuf, usize, usize, Diag)> {
    let mut paths: Vec<&PathBuf> = ed.lsp.diags.keys().filter(|p| want.is_none_or(|w| same_file(w, p))).collect();
    paths.sort();
    let mut files = HashMap::new();
    let mut out = Vec::new();
    for p in paths {
        for d in &ed.lsp.diags[p].1 {
            let col = d.col(&line_of(ed, &mut files, p, d.line));
            out.push((p.clone(), d.line, col, d.clone()));
        }
    }
    out
}

/// The diagnostics as LSP gives them (#17's `getDiagnostics`), by file:
/// the columns in characters.
#[cfg(any(feature = "claude", test))]
pub(crate) fn for_claude(ed: &Editor, want: Option<&Path>) -> Vec<(PathBuf, Value)> {
    listed(ed, want)
        .into_iter()
        .map(|(p, l, c, d)| {
            let severity = 1 + severity(d.kind).min(3);
            let at = json!({"line": l, "character": c});
            (p, json!({"message": d.message, "severity": severity, "range": {"start": at, "end": at}, "source": d.source}))
        })
        .collect()
}

/// The buffer the RPC names by `path` (opened in the background if it is
/// not open), given to its server.
fn rpc_doc(ed: &mut Editor, p: &Value) -> Result<usize, (i64, String)> {
    let path = p.get("path").and_then(Value::as_str).ok_or((400, "path is required".to_string()))?;
    let i = ed.open_background(Path::new(path)).map_err(|e| (400, e))?;
    match attach(ed, i) {
        Ok(true) => Ok(i),
        Ok(false) => Err((400, format!("no language server for {path} (filetype \"{}\" is not in 'lspservers')", ed.bufs[i].opt.filetype))),
        Err(e) => Err((503, e)),
    }
}

/// The RPC (#143): `lsp_diagnostics` (the diagnostics now, and whether
/// the servers are done with the latest text), `lsp_request` (ask a
/// server about a place; answers an id at once) and `lsp_result` (its
/// answer, once it came). None waits: an agent asks again (with a screen,
/// the editor's thread must not stop; the bridge does the waiting).
pub fn rpc(ed: &mut Editor, method: &str, p: &Value) -> Result<Value, (i64, String)> {
    // Without a screen nothing else takes what the servers sent.
    take(ed);
    if !ed.set.lsp {
        return Err((400, "the language servers are off in this kiri ('lsp'; :lsp enable turns them on)".into()));
    }
    match method {
        "lsp_diagnostics" => {
            let want = match p.get("path") {
                Some(_) => {
                    let i = rpc_doc(ed, p)?;
                    Some(ed.lsp.docs[&ed.bufs[i].id].path.clone())
                }
                None => None,
            };
            sync(ed);
            let lsp = &ed.lsp;
            let docs_ready = lsp.docs.values().filter(|d| want.as_ref().is_none_or(|w| *w == d.path)).all(|d| d.fresh);
            let servers_ready = lsp.servers.iter().all(|s| s.enc.is_some() && !s.busy);
            let list: Vec<Value> = listed(ed, want.as_deref())
                .into_iter()
                .map(|(path, line, col, d)| json!({"path": path, "line": line, "col": col, "severity": severity_word(d.kind), "message": d.message, "source": d.source}))
                .collect();
            let servers: Vec<Value> = ed.lsp.servers.iter().map(|s| json!({"name": s.name, "root": s.root, "ready": s.enc.is_some(), "busy": s.busy, "progress": s.progress})).collect();
            Ok(json!({"diagnostics": list, "ready": docs_ready && servers_ready, "servers": servers}))
        }
        "lsp_request" => {
            let i = rpc_doc(ed, p)?;
            let what = p.get("what").and_then(Value::as_str).unwrap_or("definition");
            let method = match what {
                "definition" => "textDocument/definition",
                "type_definition" => "textDocument/typeDefinition",
                "implementation" => "textDocument/implementation",
                "references" => "textDocument/references",
                "hover" => "textDocument/hover",
                w => return Err((400, format!("what: {w} is not definition, type_definition, implementation, references or hover"))),
            };
            let num = |k: &str| p.get(k).and_then(Value::as_u64).map(|n| n as usize).ok_or((400, format!("{k} is required")));
            let (line, col) = (num("line")?, num("col")?);
            let b = &ed.bufs[i];
            if line > b.last_line() || col > b.line_len(line) {
                return Err((400, format!("line {line}, col {col} is outside the buffer ({} lines)", b.line_count())));
            }
            let text = b.line_string(line);
            sync(ed);
            let d = &ed.lsp.docs[&ed.bufs[i].id];
            let (server, uri) = (d.server, d.uri.clone());
            let context = if what == "references" { json!({"context": {"includeDeclaration": true}}) } else { Value::Null };
            let pending = if what == "hover" { Pending::RpcHover } else { Pending::Rpc };
            let id = call(ed, server, method, Some(uri), vec![(line, col, text)], context, pending).map_err(|e| (502, e))?;
            Ok(json!({"id": id}))
        }
        _ => {
            let id = p.get("id").and_then(Value::as_i64).ok_or((400, "id is required".to_string()))?;
            let busy = ed.lsp.servers.iter().any(|s| s.busy || s.enc.is_none());
            match ed.lsp.results.remove(&id) {
                Some(Ok(mut v)) => {
                    v["done"] = json!(true);
                    v["busy"] = json!(busy);
                    Ok(v)
                }
                Some(Err(e)) => Err((502, e)),
                None if ed.lsp.pending.contains_key(&id) => Ok(json!({"done": false, "busy": busy})),
                None => Err((404, format!("no request {id}"))),
            }
        }
    }
}

// ---- :lsp -------------------------------------------------------------------

/// `:lsp [enable|disable|restart|stop] [name ...]` (Neovim 0.12's names);
/// without a subcommand, what is running.
pub fn ex(ed: &mut Editor, name: &str, arg: &str) -> Option<Result<(), String>> {
    let is = |full: &str, min: usize| name.len() >= min && full.starts_with(name);
    if !is("lsp", 3) {
        return None;
    }
    let mut words = arg.split_whitespace();
    let sub = words.next();
    let names: Vec<String> = words.map(String::from).collect();
    Some(match sub {
        None => {
            status(ed);
            Ok(())
        }
        Some("enable") => enable(ed, &names),
        Some("disable") => {
            if names.is_empty() {
                ed.set.lsp = false;
                after(ed);
            } else {
                ed.lsp.off.extend(names.iter().cloned());
                stop(ed, &names);
            }
            Ok(())
        }
        Some("stop") => {
            let names = targets(ed, names);
            stop(ed, &names);
            Ok(())
        }
        Some("restart") => {
            let names = targets(ed, names);
            stop(ed, &names);
            ed.lsp.failed.retain(|(n, _)| !names.contains(n));
            ed.lsp.skip.clear();
            attach_here(ed)
        }
        Some(s) => Err(format!("Invalid subcommand '{s}'")),
    })
}

/// The servers a subcommand without names is for: the current buffer's.
fn targets(ed: &Editor, names: Vec<String>) -> Vec<String> {
    if !names.is_empty() {
        return names;
    }
    let ft = &ed.buf().opt.filetype;
    servers(&ed.set.lspservers).unwrap_or_default().into_iter().filter(|(f, _)| f == ft).map(|(_, c)| server_name(&c)).collect()
}

fn stop(ed: &mut Editor, names: &[String]) {
    let keys: Vec<usize> = ed.lsp.servers.iter().filter(|s| names.contains(&s.name)).map(|s| s.key).collect();
    keys.into_iter().for_each(|k| stop_server(ed, k));
}

fn enable(ed: &mut Editor, names: &[String]) -> Result<(), String> {
    if names.is_empty() {
        ed.lsp.off.clear();
        ed.lsp.failed.clear();
    } else {
        ed.lsp.off.retain(|n| !names.contains(n));
        ed.lsp.failed.retain(|(n, _)| !names.contains(n));
    }
    ed.set.lsp = true;
    ed.lsp.skip.clear();
    attach_here(ed)
}

/// The current buffer to its server now (the others when the screen's loop
/// comes to `after`).
fn attach_here(ed: &mut Editor) -> Result<(), String> {
    if !ed.set.lsp {
        return Err("The language servers are off (:lsp enable)".into());
    }
    attach(ed, ed.cur).map(|_| ())
}

/// `:lsp`: the servers, their roots and what they are doing.
fn status(ed: &mut Editor) {
    let mut lines = Vec::new();
    if !ed.set.lsp {
        lines.push("The language servers are off ('lsp')".to_string());
    }
    for s in &ed.lsp.servers {
        let n = ed.lsp.docs.values().filter(|d| d.server == s.key).count();
        let state = if s.enc.is_none() { "starting" } else { "running" };
        let busy = if s.progress.is_empty() { String::new() } else { format!(", {}", s.progress) };
        lines.push(format!("{}  {}  {state}, {n} file{}{busy}", s.name, s.root.display(), if n == 1 { "" } else { "s" }));
    }
    for (n, r) in &ed.lsp.failed {
        lines.push(format!("{n}  {}  stopped (:lsp restart)", r.display()));
    }
    if lines.is_empty() {
        lines.push("No language server is running".into());
    }
    if lines.len() > 1 {
        lines.push("Press ENTER to continue".into());
    }
    ed.info(lines.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns() {
        let l = "aé🦀b";
        assert_eq!(to_units(l, 3, Enc::Utf8), 1 + 2 + 4);
        assert_eq!(to_units(l, 3, Enc::Utf16), 1 + 1 + 2);
        assert_eq!(to_units(l, 3, Enc::Utf32), 3);
        for enc in [Enc::Utf8, Enc::Utf16, Enc::Utf32] {
            for c in 0..=4 {
                assert_eq!(to_chars(l, to_units(l, c, enc), enc), c, "{enc:?} {c}");
            }
        }
        // Inside a character: that character.
        assert_eq!(to_chars(l, 4, Enc::Utf8), 2);
        assert_eq!(to_chars(l, 99, Enc::Utf16), 4);
        assert_eq!(byte_col(l, 4, Enc::Utf16), 8);
    }

    #[test]
    fn lspservers() {
        assert_eq!(servers("rust:rust-analyzer").unwrap(), [("rust".to_string(), "rust-analyzer".to_string())]);
        let v = servers("python:pyright-langserver --stdio,sh:x --a\\,b,").unwrap();
        assert_eq!(v[0], ("python".into(), "pyright-langserver --stdio".into()));
        assert_eq!(v[1], ("sh".into(), "x --a,b".into()));
        assert!(servers("").unwrap().is_empty());
        assert!(servers("rust").is_err());
        assert!(servers(":x").is_err());
        assert!(servers("rust: ").is_err());
        assert_eq!(server_name("/usr/local/bin/rust-analyzer --x"), "rust-analyzer");
    }

    #[test]
    fn answers() {
        let loc = json!({"uri": "file:///a%20b/c.rs", "range": {"start": {"line": 2, "character": 3}, "end": {"line": 2, "character": 5}}});
        assert_eq!(locations(&loc), [(PathBuf::from("/a b/c.rs"), 2, 3)]);
        let link = json!([{"targetUri": "file:///d.rs", "targetRange": {"start": {"line": 0, "character": 0}}, "targetSelectionRange": {"start": {"line": 4, "character": 1}}}]);
        assert_eq!(locations(&link), [(PathBuf::from("/d.rs"), 4, 1)]);
        assert!(locations(&Value::Null).is_empty());
        let d = diags_of(&[json!({"range": {"start": {"line": 1, "character": 0}}, "severity": 2, "message": "w"}), json!({"range": {"start": {"line": 1, "character": 0}}, "message": "e\nmore", "source": "rustc"})], Enc::Utf8);
        assert_eq!(d.iter().map(|d| d.kind).collect::<String>(), "EW");
        assert_eq!(d[0].echo(), "error: e [rustc]");
    }

    // ---- with a server --------------------------------------------------

    /// A project in a directory of its own, `a.rs` in it.
    fn project(tag: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kiri-lsp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join("a.rs"), text).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    /// An editor with the test server (`tests/fake_lsp.py`) for Rust,
    /// `args` given to it, and `a.rs` of `dir` open.
    fn editor(dir: &Path, args: &str) -> Editor {
        let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_lsp.py");
        let log = dir.join("log");
        let mut e = Editor::new();
        let cmd = format!("python3 {fake} --log {} {args}", log.display()).trim().replace(' ', "\\ ");
        e.exec_ex(&format!("set lsp lspservers=rust:{cmd}")).unwrap();
        e.open(&dir.join("a.rs")).unwrap();
        e
    }

    /// Take what comes until `ok`, for 5 seconds at most.
    fn until(e: &mut Editor, ok: impl Fn(&Editor) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok(e) {
            assert!(Instant::now() < end, "not in time; message {:?}", e.msg);
            wait(e, Duration::from_millis(100));
        }
    }

    fn log(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("log")).unwrap_or_default()
    }

    #[test]
    fn diagnostics_signs_and_keys() {
        for (tag, args) in [("utf8", ""), ("utf16", "--enc utf-16")] {
            let dir = project(tag, "fn main() {\n    let é = \"🦀\"; BROKEN;\n    ODD\n}\n");
            let mut e = editor(&dir, args);
            e.has_screen = true;
            after(&mut e);
            until(&mut e, |e| e.buf().diags.len() == 2);
            let b = e.buf();
            assert_eq!(crate::window::sign_at(b, 1), Some('E'));
            assert_eq!(crate::window::sign_at(b, 2), Some('W'));
            assert!(crate::window::shows_signs(b, &e.set));
            // `]d` to the column of the error, in characters.
            let col = b.line_string(1).chars().position(|c| c == 'B').unwrap();
            e.feed_str("]d");
            assert_eq!(e.buf().cursor, Pos::new(1, col), "{tag}");
            assert_eq!(e.msg.as_ref().unwrap().0, "error: broken here [fake]");
            e.feed_str("]d");
            assert_eq!(e.buf().cursor, Pos::new(2, 4));
            // Round the end; `[D` to the first, `]D` to the last.
            e.feed_str("]d");
            assert_eq!(e.buf().cursor.line, 1);
            e.feed_str("2[d");
            assert_eq!(e.buf().cursor.line, 1);
            e.feed_str("]D");
            assert_eq!(e.buf().cursor.line, 2);
            e.feed_str("<C-o>");
            assert_eq!(e.buf().cursor.line, 1, "a jump");
            // Fixed and written: the server hears the text, then the save.
            e.feed_str(":2d<CR>:w<CR>");
            until(&mut e, |e| e.buf().diags.len() == 1);
            // The diagnostics come after didChange already: wait for the
            // save to reach the server too (on a slow machine it comes later).
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut l = log(&dir);
            while !l.contains("textDocument/didSave") && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(20));
                l = log(&dir);
            }
            let (c, s) = (l.find("textDocument/didChange").unwrap(), l.find("textDocument/didSave").unwrap());
            assert!(c < s, "{l}");
            // In quickfix.
            e.exec_ex("nmap Q <Plug>(kiri-lsp-diagnostics)").unwrap();
            e.feed_str("Q");
            assert_eq!(e.qf.entries.len(), 1);
            assert_eq!((e.qf.entries[0].line, e.qf.entries[0].col, e.qf.entries[0].kind), (2, 5, 'w'));
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn going_to_places() {
        let text = "fn target() {}\ntype Thing = u8;\nimpl Thing {}\nimpl Thing {}\nfn main() { let ü = 1; target(); let t: Thing = 0; }\n";
        let dir = project("goto", text);
        let mut e = editor(&dir, "--enc utf-16");
        // `CTRL-]` outside the help: the definition, a jump.
        e.feed_str("5G0/target<CR><C-]>");
        assert_eq!(e.buf().cursor, Pos::new(0, 3), "{:?}", e.msg);
        e.feed_str("<C-o>");
        assert_eq!(e.buf().cursor.line, 4);
        // `grt`: a `LocationLink`.
        e.feed_str("5G$FTgrt");
        assert_eq!(e.buf().cursor, Pos::new(1, 5));
        // `gri`: two places, in quickfix.
        e.feed_str("5G$FTgri");
        assert_eq!(e.qf.entries.iter().map(|q| q.line).collect::<Vec<_>>(), [3, 4]);
        assert!(e.qf_here());
        assert_eq!(e.qf.entries[0].text, "impl Thing {}");
        // `grr`: every place of the word.
        e.exec_ex("cclose").unwrap();
        e.feed_str("1G0wgrr");
        assert_eq!(e.qf.entries.iter().map(|q| (q.line, q.col)).collect::<Vec<_>>(), [(1, 4), (5, 25)]);
        // The server asked kiri something and had an answer.
        assert!(log(&dir).contains("answer [null]"), "{}", log(&dir));
        // `:lsp`, `:lsp stop`, `:lsp restart` (for the current buffer's
        // server: not the quickfix list's).
        e.exec_ex("cclose").unwrap();
        e.exec_ex("lsp").unwrap();
        assert!(e.msg.as_ref().unwrap().0.starts_with("python3  "), "{:?}", e.msg);
        e.exec_ex("lsp stop").unwrap();
        assert!(e.lsp.servers.is_empty());
        e.exec_ex("lsp").unwrap();
        assert_eq!(e.msg.as_ref().unwrap().0, "No language server is running");
        e.exec_ex("lsp restart").unwrap();
        assert_eq!(e.lsp.servers.len(), 1);
        assert!(e.exec_ex("lsp what").is_err());
        // Off: nothing runs, the keys say so.
        e.exec_ex("set nolsp").unwrap();
        after(&mut e);
        assert!(e.lsp.servers.is_empty());
        e.feed_str("grr");
        assert!(e.msg.as_ref().unwrap().0.contains(":lsp enable"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hover_rename_actions_symbols() {
        let text = "fn target() {}\nimpl Thing {\n    fn method() {}\n}\nfn main() { target(); BROKEN }\n";
        let dir = project("stage2", text);
        std::fs::write(dir.join("b.rs"), "fn other() { target(); }\n").unwrap();
        let mut e = editor(&dir, "--enc utf-16");
        // `K`: a popup without the code fences, long lines wrapped; a key
        // that does not move in it closes it and does what it does.
        e.feed_str("1G0wK");
        let items = e.popup.as_ref().expect("a hover").items.clone();
        assert_eq!(items[0], "fn target");
        assert!(items.iter().all(|l| !l.starts_with("```") && l.chars().count() <= HOVER_WIDTH), "{items:?}");
        assert!(items.len() >= 6, "{items:?}");
        e.feed_str("<Down>j");
        assert!(e.popup.is_none());
        assert_eq!(e.buf().cursor.line, 1);
        // `gO`: the symbols, nested ones indented; narrowed, and gone to.
        e.feed_str("gO");
        let items = e.popup.as_ref().expect("symbols").items.clone();
        assert_eq!(items, ["target  function  1", "Thing  struct  2", "  method  function  3", "main  function  5"]);
        e.feed_str("meth<CR>");
        assert_eq!(e.buf().cursor, Pos::new(2, 7));
        // `grn`: asked on the command line, the name under the cursor to
        // start from; renamed in both files, the other opened in the
        // background (not written), one undo step each.
        e.feed_str("1G0wgrn");
        assert_eq!((e.mode, e.cmdline.as_str()), (Mode::Command, "target"));
        assert_eq!(crate::builtin::lsp::prompt(&e), Some("New Name: "));
        e.feed_str("<C-u>aim<CR>");
        assert_eq!(e.msg.as_ref().unwrap().0, "2 files changed");
        assert_eq!(e.buf().line_string(4), "fn main() { aim(); BROKEN }");
        let b = e.bufs.iter().find(|b| b.path.as_ref().is_some_and(|p| p.ends_with("b.rs"))).unwrap();
        assert_eq!((b.text.to_string().as_str(), b.modified()), ("fn other() { aim(); }", true));
        e.feed_str("u");
        assert_eq!(e.buf().line_string(0), "fn target() {}");
        // Left without an answer: nothing.
        e.feed_str("grn<Esc>");
        assert_eq!(crate::builtin::lsp::prompt(&e), None);
        // `gra`: the fix of the line's diagnostic (given in the context),
        // a command and one filled in later; the disabled one is not listed.
        e.feed_str("5G0gra");
        assert_eq!(e.popup.as_ref().expect("actions").items, ["Fix BROKEN", "Add a note", "Resolve me"]);
        e.feed_str("<CR>");
        assert_eq!(e.buf().line_string(4), "fn main() { target(); FIXED }");
        // The command: the server has kiri put a note at the top.
        e.feed_str("1G0gra");
        assert_eq!(e.popup.as_ref().unwrap().items, ["Add a note", "Resolve me"]);
        e.feed_str("<CR>");
        assert_eq!(e.buf().line_string(0), "// note");
        e.feed_str("gra<C-n><CR>");
        assert_eq!(e.buf().line_string(0), "// resolved");
        assert!(log(&dir).contains("answer {\"applied\": true}"), "{}", log(&dir));
        // In Visual mode: the lines selected.
        e.feed_str("3GVjgra<Esc>");
        assert!(log(&dir).contains("range 2-3"), "{}", log(&dir));
        assert_eq!(e.mode, Mode::Normal);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Call the RPC until `done` says yes, for 5 seconds at most.
    fn poll(e: &mut Editor, method: &str, p: &Value, done: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let r = rpc(e, method, p).unwrap();
            if done(&r) {
                return r;
            }
            assert!(Instant::now() < end, "not in time: {r}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn rpc_for_agents() {
        let dir = project("rpc", "fn target() {}\nfn main() { target(); BROKEN }\n");
        let mut e = editor(&dir, "--enc utf-16");
        let path = dir.join("a.rs").display().to_string();
        let p = json!({"path": path});
        e.set.lsp = false;
        assert_eq!(rpc(&mut e, "lsp_diagnostics", &p).unwrap_err().0, 400);
        e.set.lsp = true;
        // Ready once the server sent diagnostics for the text it has.
        let r = poll(&mut e, "lsp_diagnostics", &p, |r| r["ready"] == true);
        assert_eq!(r["diagnostics"], json!([{"path": path, "line": 1, "col": 22, "severity": "error", "message": "broken here\nsecond line", "source": "fake"}]));
        // Changed: not ready until the server saw it.
        e.exec_ex("2s/BROKEN/ODD/").unwrap();
        assert_eq!(rpc(&mut e, "lsp_diagnostics", &p).unwrap()["ready"], false);
        let r = poll(&mut e, "lsp_diagnostics", &json!({}), |r| r["ready"] == true);
        assert_eq!(r["diagnostics"][0]["severity"], "warning");
        assert_eq!(r["servers"][0]["name"], "python3");
        // As #17's getDiagnostics has them.
        let c = for_claude(&e, Some(&dir.join("a.rs")));
        assert_eq!(c[0].1["severity"], 2);
        assert_eq!(c[0].1["range"]["start"], json!({"line": 1, "character": 22}));
        // A request answers an id; its answer is fetched once.
        let q = json!({"path": path, "line": 0, "col": 3, "what": "references"});
        let id = rpc(&mut e, "lsp_request", &q).unwrap()["id"].as_i64().unwrap();
        let r = poll(&mut e, "lsp_result", &json!({"id": id}), |r| r["done"] == true);
        assert_eq!(r["locations"], json!([{"path": path, "line": 0, "col": 3, "text": "fn target() {}"}, {"path": path, "line": 1, "col": 12, "text": "fn main() { target(); ODD }"}]));
        assert_eq!(rpc(&mut e, "lsp_result", &json!({"id": id})).unwrap_err().0, 404);
        // The hover's text.
        let id = rpc(&mut e, "lsp_request", &json!({"path": path, "line": 0, "col": 3, "what": "hover"})).unwrap()["id"].as_i64().unwrap();
        let r = poll(&mut e, "lsp_result", &json!({"id": id}), |r| r["done"] == true);
        assert!(r["hover"].as_str().unwrap().starts_with("```rust\nfn target\n```"), "{r}");
        // Nothing is rounded: a place outside the buffer is refused.
        assert_eq!(rpc(&mut e, "lsp_request", &json!({"path": path, "line": 9, "col": 0})).unwrap_err().0, 400);
        assert_eq!(rpc(&mut e, "lsp_request", &json!({"path": path, "line": 0, "col": 0, "what": "rename"})).unwrap_err().0, 400);
        // A file of a type without a server.
        std::fs::write(dir.join("b.txt"), "x\n").unwrap();
        let r = rpc(&mut e, "lsp_diagnostics", &json!({"path": dir.join("b.txt")}));
        assert!(r.unwrap_err().1.contains("'lspservers'"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_server() {
        let dir = project("none", "fn main() {}\n");
        let mut e = Editor::new();
        e.exec_ex("set lsp lspservers=rust:kiri-no-such-server").unwrap();
        e.open(&dir.join("a.rs")).unwrap();
        e.feed_str("grr");
        assert!(e.msg.as_ref().unwrap().0.starts_with("kiri-no-such-server: "), "{:?}", e.msg);
        e.feed_str("grr");
        assert!(e.msg.as_ref().unwrap().0.contains(":lsp restart"), "{:?}", e.msg);
        // Another file type has none.
        e.exec_ex("set ft=python").unwrap();
        e.feed_str("grr");
        assert!(e.msg.as_ref().unwrap().0.contains("\"python\""), "{:?}", e.msg);
        assert!(e.exec_ex("set lspservers=rust").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
