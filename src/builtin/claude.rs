//! Claude Code's IDE integration (#17): what claudecode.nvim does for
//! Neovim. Claude Code (the CLI, in another terminal) connects to kiri over
//! a WebSocket (`builtin::claudews`, which also writes the lock file it
//! finds kiri by) and speaks MCP (JSON-RPC 2.0) to it: it asks for the
//! selection and the open files, opens files, and shows the changes it
//! proposes as a diff the person accepts or rejects in kiri. kiri tells it
//! where the cursor and the selection are (`selection_changed`) and sends
//! references to lines (`at_mentioned`: a file and a range of lines, not
//! their text, since Claude reads the file itself).
//!
//! Nothing runs before `:ClaudeCode`: then the server's threads start, and
//! what they receive is taken by `take` (the screen's loop, when woken; or
//! before a key when there is no screen). `after` runs after each message
//! of the screen's loop: it sends the selection when it changed, and sees
//! whether the person closed a diff's tab page (a rejection).

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::buffer::{Buffer, Pos};
use crate::builtin::claudews::{Event, Server};
use crate::editor::{same_file, Editor, Mode};
use crate::key::{Builtin, Key};

/// How long, after a diff was accepted, kiri waits for Claude Code to write
/// the file to show it in the file's buffer.
const RELOAD_WAIT: Duration = Duration::from_secs(10);

/// The state: empty until `:ClaudeCode`.
#[derive(Default)]
pub struct Claude {
    server: Option<(Server, Receiver<Event>)>,
    /// Where the lock file goes (None: Claude Code's own `~/.claude/ide`).
    /// The tests' temporary directory, so that they never touch it.
    pub lock_dir: Option<PathBuf>,
    /// The connections whose handshake passed.
    clients: Vec<u64>,
    /// What decides whether the selection may have changed (buffer, its
    /// version, the mode, the anchor and the cursor), and what was sent.
    sent_key: Option<(usize, u64, Mode, Pos, Pos)>,
    sent: Option<Value>,
    /// The last selection that was not empty (`getLatestSelection`).
    latest: Option<Value>,
    /// The diffs waiting for the person's answer (`openDiff`).
    diffs: Vec<Diff>,
    /// Files whose diff was accepted, until Claude Code has written them.
    reloads: Vec<Reload>,
}

/// A diff of `openDiff`, shown in a tab page of its own.
struct Diff {
    conn: u64,
    /// The id of the request, answered when the person decides.
    id: Value,
    name: String,
    /// `Buffer::id` of the proposal (a buffer without a file) and of the
    /// original (the file's buffer; a buffer without a file for a new file,
    /// `scratch`).
    proposal: usize,
    original: usize,
    scratch: bool,
}

struct Reload {
    buf: usize,
    path: PathBuf,
    until: Instant,
}

type Res = Result<Value, (i64, String)>;

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// `file://` and the path, with what is not plain in a URL escaped.
fn file_url(p: &Path) -> String {
    let mut s = String::from("file://");
    for b in p.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// The path of a `file://` URL (or of a path).
#[cfg(feature = "quickfix")]
fn url_path(u: &str) -> PathBuf {
    let s = u.strip_prefix("file://").unwrap_or(u).as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let hex = s.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (s[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    PathBuf::from(String::from_utf8_lossy(&out).into_owned())
}

fn index(ed: &Editor, id: usize) -> Option<usize> {
    ed.bufs.iter().position(|b| b.id == id)
}

fn buffer_of(ed: &Editor, path: &Path) -> Option<usize> {
    ed.bufs.iter().position(|b| b.path.as_deref().is_some_and(|p| same_file(p, path)))
}

/// The tab page with a window on buffer `bi`.
fn tab_of(ed: &Editor, bi: usize) -> Option<usize> {
    if ed.cur == bi || ed.wins.iter().any(|w| w.id != ed.win && w.buf == bi) {
        return Some(ed.tab);
    }
    ed.tabs.iter().position(|t| t.wins.iter().any(|w| w.buf == bi))
}

/// The port Claude Code can connect to, when `:ClaudeCode` runs.
pub fn port(ed: &Editor) -> Option<u16> {
    ed.claude.server.as_ref().map(|(s, _)| s.port())
}

/// The command line that starts `prog` (Claude Code) in a shell: with the
/// server running, with what makes it connect by itself (`:Claude`, #91).
pub fn command(ed: &Editor, prog: &str) -> String {
    match port(ed) {
        Some(p) => format!("CLAUDE_CODE_SSE_PORT={p} ENABLE_IDE_INTEGRATION=true {prog}"),
        None => prog.to_string(),
    }
}

fn send(ed: &Editor, conn: u64, msg: &Value) {
    if let Some((s, _)) = &ed.claude.server {
        let _ = s.send(conn, msg);
    }
}

fn reply(ed: &Editor, conn: u64, id: &Value, res: Res) {
    let msg = match res {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
    };
    send(ed, conn, &msg);
}

fn notify(ed: &Editor, method: &str, params: Value) {
    if let Some((s, _)) = &ed.claude.server {
        s.broadcast(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }
}

/// A tool's result: one text.
fn text(s: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": s.into()}]})
}

/// A tool's result: JSON in a text.
fn data(v: Value) -> Value {
    text(v.to_string())
}

fn arg<'a>(a: &'a Value, k: &str) -> Result<&'a str, (i64, String)> {
    a.get(k).and_then(Value::as_str).ok_or_else(|| (-32602, format!("missing argument: {k}")))
}

fn fail(e: String) -> (i64, String) {
    (-32000, e)
}

// ---- starting and stopping ------------------------------------------------

/// `:ClaudeCode`: start the server, or stop it when it runs; `on` and
/// `off` only start or only stop it.
fn toggle(ed: &mut Editor, arg: &str) -> Result<(), String> {
    let on = match arg {
        "" => port(ed).is_none(),
        "on" => true,
        "off" => false,
        _ => return Err("ClaudeCode: on, off or nothing".into()),
    };
    match (port(ed), on) {
        (Some(p), false) => {
            stop(ed);
            ed.info(format!("kiri no longer waits for Claude Code (port {p})"));
            return Ok(());
        }
        (None, false) => {
            ed.info("kiri is not waiting for Claude Code");
            return Ok(());
        }
        (Some(p), true) => {
            ed.info(format!("Claude Code can connect: /ide in claude (port {p})"));
            return Ok(());
        }
        (None, true) => {}
    }
    let dir = std::env::current_dir().map_err(|e| e.to_string())?;
    let (server, rx) = Server::start(ed.claude.lock_dir.clone(), vec![dir], ed.waker.clone()).map_err(|e| format!("ClaudeCode: {e}"))?;
    let p = server.port();
    ed.claude.server = Some((server, rx));
    ed.info(format!("Claude Code can connect: /ide in claude (port {p})"));
    Ok(())
}

fn stop(ed: &mut Editor) {
    for d in std::mem::take(&mut ed.claude.diffs) {
        reject(ed, &d);
        close(ed, &d);
    }
    if let Some((mut s, _)) = ed.claude.server.take() {
        s.stop();
    }
    let c = &mut ed.claude;
    (c.clients, c.sent_key, c.sent, c.latest) = (Vec::new(), None, None, None);
}

/// kiri quits: the connections close and the lock file goes.
pub fn quit(ed: &mut Editor) {
    if ed.claude.server.is_some() {
        stop(ed);
    }
}

// ---- what comes from Claude Code ------------------------------------------

/// Take what the server received (the screen's loop when woken, or before
/// a key without a screen), and show the files Claude Code wrote after a
/// diff was accepted.
pub fn take(ed: &mut Editor) {
    let events: Vec<Event> = match &ed.claude.server {
        Some((_, rx)) => rx.try_iter().collect(),
        None => return,
    };
    for ev in events {
        match ev {
            Event::Connected(c) => {
                ed.claude.clients.push(c);
                // Everything is sent again to whoever comes.
                (ed.claude.sent_key, ed.claude.sent) = (None, None);
            }
            Event::Closed(c) => {
                ed.claude.clients.retain(|&x| x != c);
                // Its diffs can no longer be answered.
                let (gone, kept): (Vec<Diff>, Vec<Diff>) = std::mem::take(&mut ed.claude.diffs).into_iter().partition(|d| d.conn == c);
                ed.claude.diffs = kept;
                for d in gone {
                    close(ed, &d);
                }
            }
            Event::Message(c, m) => message(ed, c, m),
        }
    }
    reload(ed);
}

fn message(ed: &mut Editor, conn: u64, msg: Value) {
    // Notifications get no answer; nor do answers to kiri.
    let (Some(id), Some(method)) = (msg.get("id").filter(|i| !i.is_null()).cloned(), msg.get("method").and_then(Value::as_str)) else { return };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let res = match method {
        "initialize" => {
            let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2024-11-05");
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": true}, "logging": {}},
                "serverInfo": {"name": "kiri", "version": env!("CARGO_PKG_VERSION")},
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "prompts/list" => Ok(json!({"prompts": []})),
        "resources/list" => Ok(json!({"resources": []})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call(ed, conn, &id, name, &args) {
                Some(r) => r,
                None => return, // answered when the person decides
            }
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    reply(ed, conn, &id, res);
}

fn tools() -> Value {
    let tool = |name: &str, desc: &str, props: &[(&str, &str, &str)], required: &[&str]| {
        let p: serde_json::Map<String, Value> = props.iter().map(|&(n, t, d)| (n.to_string(), json!({"type": t, "description": d}))).collect();
        json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": p, "required": required}})
    };
    let file = ("filePath", "string", "Path of the file");
    json!([
        tool(
            "openFile",
            "Open a file in kiri, and select text in it",
            &[
                file,
                ("preview", "boolean", "Ignored"),
                ("startText", "string", "Text where the selection starts"),
                ("endText", "string", "Text where the selection ends"),
                ("selectToEndOfLine", "boolean", "Select to the end of the line"),
                ("makeFrontmost", "boolean", "Show it (default true); false opens it without showing it"),
            ],
            &["filePath"],
        ),
        tool(
            "openDiff",
            "Show a proposed change of a file as a diff; the answer comes when the person accepts or rejects it",
            &[
                ("old_file_path", "string", "Path of the file as it is"),
                ("new_file_path", "string", "Path of the file changed"),
                ("new_file_contents", "string", "The proposed contents"),
                ("tab_name", "string", "Name of the diff"),
            ],
            &["old_file_path", "new_file_path", "new_file_contents", "tab_name"],
        ),
        tool("getCurrentSelection", "The selection, or the cursor, in kiri's current window", &[], &[]),
        tool("getLatestSelection", "The last selection that was not empty", &[], &[]),
        tool("getOpenEditors", "The files open in kiri", &[], &[]),
        tool("getWorkspaceFolders", "kiri's working directory", &[], &[]),
        tool("getDiagnostics", "Problems found in the files (kiri's quickfix list)", &[("uri", "string", "file:// URL of one file")], &[]),
        tool("checkDocumentDirty", "Whether the buffer of a file has changes not written", &[file], &["filePath"]),
        tool("saveDocument", "Write the buffer of a file", &[file], &["filePath"]),
        tool("close_tab", "Close a diff by its name", &[("tab_name", "string", "Name of the diff")], &["tab_name"]),
        tool("closeAllDiffTabs", "Close every diff", &[], &[]),
    ])
}

/// A tool. None when the answer waits for the person (`openDiff`).
fn call(ed: &mut Editor, conn: u64, id: &Value, name: &str, a: &Value) -> Option<Res> {
    Some(match name {
        "openFile" => open_file(ed, a),
        "openDiff" => return open_diff(ed, conn, id, a).err().map(Err),
        "getCurrentSelection" => Ok(data(match selection(ed) {
            Some(mut s) => {
                if !s["selection"]["isEmpty"].as_bool().unwrap_or(true) {
                    ed.claude.latest = Some(s.clone());
                }
                s["success"] = json!(true);
                s
            }
            None => json!({"success": false, "message": "No active editor found"}),
        })),
        "getLatestSelection" => Ok(data(match ed.claude.latest.clone() {
            Some(mut s) => {
                s["success"] = json!(true);
                s
            }
            None => json!({"success": false, "message": "No selection available"}),
        })),
        "getOpenEditors" => {
            let tabs: Vec<Value> = ed
                .bufs
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    let p = absolute(b.path.as_deref()?);
                    Some(json!({
                        "uri": file_url(&p),
                        "isActive": i == ed.cur,
                        "label": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                        "languageId": b.opt.filetype,
                        "isDirty": b.modified(),
                    }))
                })
                .collect();
            Ok(data(json!({"tabs": tabs})))
        }
        "getWorkspaceFolders" => {
            let dir = std::env::current_dir().unwrap_or_default();
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            Ok(data(json!({
                "success": true,
                "folders": [{"name": name, "uri": file_url(&dir), "path": dir}],
                "rootPath": dir,
            })))
        }
        "getDiagnostics" => Ok(data(diagnostics(ed, a.get("uri").and_then(Value::as_str)))),
        "checkDocumentDirty" => arg(a, "filePath").map(|p| {
            data(match buffer_of(ed, Path::new(p)) {
                Some(i) => json!({"success": true, "filePath": p, "isDirty": ed.bufs[i].modified(), "isUntitled": false}),
                None => json!({"success": false, "message": format!("Document not open: {p}")}),
            })
        }),
        "saveDocument" => arg(a, "filePath").map(|p| data(save(ed, p))),
        "close_tab" => arg(a, "tab_name").map(|n| {
            if let Some(i) = ed.claude.diffs.iter().position(|d| d.name == n) {
                let d = ed.claude.diffs.remove(i);
                reject(ed, &d);
                close(ed, &d);
                // The person answered in Claude Code instead: after a yes
                // it writes the file, which the buffer is to show.
                if let Some(bi) = index(ed, d.original) {
                    watch(ed, bi);
                }
                ed.info("Claude Code closed its proposal (answered there)");
            }
            text("TAB_CLOSED")
        }),
        "closeAllDiffTabs" | "close_all_diff_tabs" => {
            let all = std::mem::take(&mut ed.claude.diffs);
            for d in &all {
                reject(ed, d);
                close(ed, d);
            }
            Ok(text(format!("CLOSED_{}_DIFF_TABS", all.len())))
        }
        _ => Err((-32602, format!("Unknown tool: {name}"))),
    })
}

fn open_file(ed: &mut Editor, a: &Value) -> Res {
    let path = PathBuf::from(crate::ex::expand_tilde(arg(a, "filePath")?));
    let done = text(format!("Opened file: {}", path.display()));
    if a.get("makeFrontmost").and_then(Value::as_bool) == Some(false) {
        ed.open_background(&path).map_err(fail)?;
        return Ok(done);
    }
    if ed.mode != Mode::Normal {
        ed.exec_key(Key::Esc);
    }
    // A buffer with changes stays (hidden), as with `:e`.
    ed.open(&path).map_err(fail)?;
    let some = |k: &str| a.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    if let Some(start) = some("startText") {
        let all = ed.buf().text.to_string();
        if let Some(sb) = all.find(start) {
            let b = ed.buf();
            let s = b.idx_to_pos(all[..sb].chars().count());
            let mut end = some("endText").and_then(|t| all[sb..].find(t).map(|e| b.idx_to_pos(all[..sb + e + t.len()].chars().count() - 1)));
            if a.get("selectToEndOfLine").and_then(Value::as_bool) == Some(true) {
                let l = end.unwrap_or(s).line;
                end = Some(Pos::new(l, b.line_len(l).saturating_sub(1)));
            }
            match end {
                Some(e) => {
                    ed.mode = Mode::Visual;
                    ed.vanchor = s;
                    ed.bufm().cursor = e;
                }
                None => ed.bufm().cursor = s,
            }
            ed.finish_key();
        }
    }
    Ok(done)
}

/// The selection (Visual mode) or the cursor (an empty selection) in the
/// current window, with lines and characters from 0, the end after the
/// last character. None for a buffer without a file.
fn selection(ed: &Editor) -> Option<Value> {
    let b = ed.buf();
    let path = absolute(b.path.as_deref()?);
    let (si, ei) = match ed.mode {
        Mode::Visual | Mode::VisualBlock => {
            let (s, e) = ed.visual_bounds();
            (b.pos_to_idx(s), (b.pos_to_idx(e) + 1).min(b.text.len_chars()))
        }
        Mode::VisualLine => {
            let (s, e) = ed.visual_bounds();
            (b.pos_to_idx(Pos::new(s.line, 0)), b.pos_to_idx(Pos::new(e.line, b.line_len(e.line))))
        }
        _ => {
            let i = b.pos_to_idx(b.cursor);
            (i, i)
        }
    };
    let (s, e) = (b.idx_to_pos(si), b.idx_to_pos(ei));
    Some(json!({
        "text": b.text.slice(si..ei).to_string(),
        "filePath": path,
        "fileUrl": file_url(&path),
        "selection": {
            "start": {"line": s.line, "character": s.col},
            "end": {"line": e.line, "character": e.col},
            "isEmpty": si == ei,
        },
    }))
}

/// The quickfix list's entries (#16) as diagnostics, by file.
#[cfg(feature = "quickfix")]
fn diagnostics(ed: &Editor, uri: Option<&str>) -> Value {
    let want = uri.map(url_path);
    let mut files: Vec<(PathBuf, Vec<Value>)> = Vec::new();
    for e in ed.qf.entries.iter().filter(|e| e.valid) {
        let Some(p) = e.path.as_deref().map(absolute) else { continue };
        if want.as_deref().is_some_and(|w| !same_file(w, &p)) {
            continue;
        }
        let severity = match e.kind.to_ascii_lowercase() {
            'w' => 2,
            'i' => 3,
            'n' | 'h' => 4,
            _ => 1,
        };
        let (l, c) = (e.line.saturating_sub(1), e.col.saturating_sub(1));
        let d = json!({"message": e.text, "severity": severity, "range": {"start": {"line": l, "character": c}, "end": {"line": l, "character": c}}, "source": "kiri"});
        match files.iter_mut().find(|(f, _)| *f == p) {
            Some((_, ds)) => ds.push(d),
            None => files.push((p, vec![d])),
        }
    }
    Value::Array(files.into_iter().map(|(p, ds)| json!({"uri": file_url(&p), "diagnostics": ds})).collect())
}

#[cfg(not(feature = "quickfix"))]
fn diagnostics(_: &Editor, _: Option<&str>) -> Value {
    json!([])
}

fn save(ed: &mut Editor, p: &str) -> Value {
    let Some(i) = buffer_of(ed, Path::new(p)) else {
        return json!({"success": false, "message": format!("Document not open: {p}")});
    };
    let path = ed.bufs[i].path.clone().unwrap_or_else(|| p.into());
    if let Err(e) = ed.bufs[i].write_to(&path) {
        return json!({"success": false, "message": format!("Failed to save {p}: {e}")});
    }
    ed.written(i);
    json!({"success": true, "filePath": p, "saved": true, "message": "Document saved successfully"})
}

// ---- diffs ------------------------------------------------------------------

/// `openDiff`: the file and the proposal side by side in a new tab page,
/// in diff mode, the cursor in the proposal (which the person may edit).
fn open_diff(ed: &mut Editor, conn: u64, id: &Value, a: &Value) -> Result<(), (i64, String)> {
    let (old, new) = (PathBuf::from(arg(a, "old_file_path")?), PathBuf::from(arg(a, "new_file_path")?));
    let (contents, name) = (arg(a, "new_file_contents")?, arg(a, "tab_name")?.to_string());
    // Asked again under the same name: the old one is rejected.
    if let Some(i) = ed.claude.diffs.iter().position(|d| d.name == name) {
        let d = ed.claude.diffs.remove(i);
        reject(ed, &d);
        close(ed, &d);
    }
    if ed.mode != Mode::Normal {
        ed.exec_key(Key::Esc);
    }
    let (orig, scratch) = match buffer_of(ed, &old) {
        Some(i) => (i, false),
        None if old.is_file() => (ed.open_background(&old).map_err(fail)?, false),
        None => {
            // A new file: nothing on the left, and no buffer for a file
            // that may never be written.
            let mut b = ed.empty_buffer();
            b.scratch_name = Some(format!("[new] {}", old.display()));
            ed.bufs.push(b);
            (ed.bufs.len() - 1, true)
        }
    };
    let mut b = ed.adopt(Buffer::from_text(contents));
    b.set_filetype(crate::syntax::filetype(&new).unwrap_or(""));
    b.scratch_name = Some(name.clone());
    ed.bufs.push(b);
    let prop = ed.bufs.len() - 1;
    let d = Diff { conn, id: id.clone(), name, proposal: ed.bufs[prop].id, original: ed.bufs[orig].id, scratch };
    ed.tab_for_buffer(prop);
    if let Err(e) = side_by_side(ed, orig, prop) {
        close(ed, &d);
        return Err(fail(e));
    }
    let file = new.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ed.info(format!("Claude Code proposes a change to {file}: :ClaudeCodeDiffAccept or :ClaudeCodeDiffDeny"));
    ed.claude.diffs.push(d);
    Ok(())
}

/// `left` beside `prop` (in the active window), in diff mode if built.
#[cfg(feature = "diff")]
fn side_by_side(ed: &mut Editor, left: usize, prop: usize) -> Result<(), String> {
    crate::builtin::diffview::open(ed, left, prop, true)
}

#[cfg(not(feature = "diff"))]
fn side_by_side(ed: &mut Editor, left: usize, prop: usize) -> Result<(), String> {
    ed.show_buffer(prop);
    let (w, right) = (ed.win, ed.set.splitright);
    ed.set.splitright = false;
    let res = ed.split_window(true, Some(left), None);
    ed.set.splitright = right;
    res?;
    ed.goto_win(w);
    Ok(())
}

fn reject(ed: &Editor, d: &Diff) {
    let content = json!([{"type": "text", "text": "DIFF_REJECTED"}, {"type": "text", "text": d.name}]);
    reply(ed, d.conn, &d.id, Ok(json!({"content": content})));
}

/// Close a diff's tab page and its buffers without a file.
fn close(ed: &mut Editor, d: &Diff) {
    if let Some(t) = index(ed, d.proposal).and_then(|bi| tab_of(ed, bi)) {
        if ed.tabs.len() > 1 {
            let _ = ed.tab_close(t);
        }
    }
    if let Some(bi) = index(ed, d.proposal) {
        ed.delete_buffer(bi);
    }
    if d.scratch {
        if let Some(bi) = index(ed, d.original).filter(|&bi| tab_of(ed, bi).is_none()) {
            ed.delete_buffer(bi);
        }
    }
}

/// `:ClaudeCodeDiffAccept` / `:ClaudeCodeDiffDeny`: answer the diff of
/// this tab page, and close it.
fn decide(ed: &mut Editor, accept: bool) -> Result<(), String> {
    let i = ed
        .claude
        .diffs
        .iter()
        .position(|d| index(ed, d.proposal).and_then(|bi| tab_of(ed, bi)) == Some(ed.tab))
        .ok_or("no change of Claude Code's in this tab page")?;
    let d = ed.claude.diffs.remove(i);
    if accept {
        let now = index(ed, d.proposal).map(|bi| ed.bufs[bi].contents()).unwrap_or_default();
        let content = json!([{"type": "text", "text": "FILE_SAVED"}, {"type": "text", "text": now}]);
        reply(ed, d.conn, &d.id, Ok(json!({"content": content})));
    } else {
        reject(ed, &d);
    }
    close(ed, &d);
    if accept {
        if let Some(bi) = index(ed, d.original) {
            watch(ed, bi);
        }
        ed.info("accepted: Claude Code writes the file");
    } else {
        ed.info("rejected: Claude Code was told no");
    }
    Ok(())
}

/// After `FILE_SAVED`, Claude Code writes the file: its buffer (with no
/// changes of its own) is to show it, as one undo step. A thread looks
/// at the file and wakes the screen's loop when it changed; without a
/// screen, `take` looks.
fn watch(ed: &mut Editor, bi: usize) {
    let b = &ed.bufs[bi];
    let Some(path) = b.path.clone().filter(|_| !b.modified()) else { return };
    let until = Instant::now() + RELOAD_WAIT;
    if let Some(w) = ed.waker.clone() {
        let (p, before) = (path.clone(), b.contents().into_bytes());
        std::thread::spawn(move || {
            while Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
                if std::fs::read(&p).is_ok_and(|now| now != before) {
                    w();
                    return;
                }
            }
        });
    }
    ed.claude.reloads.push(Reload { buf: b.id, path, until });
}

fn reload(ed: &mut Editor) {
    if ed.claude.reloads.is_empty() {
        return;
    }
    let now = Instant::now();
    for r in std::mem::take(&mut ed.claude.reloads) {
        let Some(i) = index(ed, r.buf).filter(|&i| !ed.bufs[i].modified()) else { continue };
        match std::fs::read(&r.path) {
            Ok(bytes) if bytes != ed.bufs[i].contents().into_bytes() => {
                if let Ok((new, _)) = Buffer::open(&r.path) {
                    ed.external_edit_in(i, move |b| b.read_again(new));
                }
            }
            _ if now < r.until => ed.claude.reloads.push(r),
            _ => {}
        }
    }
}

// ---- what kiri tells -----------------------------------------------------------

/// After each message of the screen's loop: a diff whose proposal is no
/// longer shown (its tab page closed, its buffer deleted) is rejected, and
/// the selection goes to Claude Code when it changed. Nothing without the
/// server.
pub fn after(ed: &mut Editor) {
    if ed.claude.server.is_none() {
        return;
    }
    if !ed.claude.diffs.is_empty() {
        let (gone, kept): (Vec<Diff>, Vec<Diff>) = std::mem::take(&mut ed.claude.diffs).into_iter().partition(|d| index(ed, d.proposal).and_then(|bi| tab_of(ed, bi)).is_none());
        ed.claude.diffs = kept;
        for d in gone {
            reject(ed, &d);
            close(ed, &d);
        }
    }
    if ed.claude.clients.is_empty() {
        return;
    }
    let b = ed.buf();
    let key = Some((b.id, b.version, ed.mode, ed.vanchor, b.cursor));
    if b.path.is_none() || key == ed.claude.sent_key {
        return;
    }
    ed.claude.sent_key = key;
    let Some(sel) = selection(ed) else { return };
    if ed.claude.sent.as_ref() == Some(&sel) {
        return;
    }
    notify(ed, "selection_changed", sel.clone());
    if !sel["selection"]["isEmpty"].as_bool().unwrap_or(true) {
        ed.claude.latest = Some(sel.clone());
    }
    ed.claude.sent = Some(sel);
}

/// Claude Code is there to send to.
fn connected(ed: &Editor) -> Result<(), String> {
    match port(ed) {
        None => Err("Claude Code is not connected: :ClaudeCode first, then /ide in claude".into()),
        Some(p) if ed.claude.clients.is_empty() => Err(format!("Claude Code is not connected yet: /ide in claude (port {p})")),
        Some(_) => Ok(()),
    }
}

/// `at_mentioned`: a reference to `path`, or to its lines `a..=z` (from 0),
/// which Claude Code puts in its prompt (`@file#L1-3`).
// Lines from 0: Claude Code adds 1 and puts `@file#L2 ` in its prompt
// (checked with Claude Code 2.1.326 on 2026-11-26).
fn mention(ed: &mut Editor, path: &Path, lines: Option<(usize, usize)>) -> Result<(), String> {
    connected(ed)?;
    let p = absolute(path);
    let mut params = json!({"filePath": p});
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let shown = match lines {
        Some((a, z)) => {
            (params["lineStart"], params["lineEnd"]) = (json!(a), json!(z));
            if a == z { format!("@{name}#L{}", a + 1) } else { format!("@{name}#L{}-{}", a + 1, z + 1) }
        }
        None => format!("@{name}"),
    };
    notify(ed, "at_mentioned", params);
    ed.info(format!("sent to Claude Code: {shown}"));
    Ok(())
}

/// The lines `a..=z` of the current buffer, as a reference.
fn send_lines(ed: &mut Editor, (a, z): (usize, usize)) -> Result<(), String> {
    connected(ed)?;
    let Some(path) = ed.buf().path.clone() else {
        return Err("this buffer has no file: Claude Code reads the lines from the file, so write it first".into());
    };
    let z = z.min(ed.buf().last_line());
    if (a..=z).all(|l| ed.buf().line_string(l).trim().is_empty()) {
        ed.info("only blank lines: nothing sent to Claude Code");
        return Ok(());
    }
    mention(ed, &path, Some((a, z)))
}

/// `:ClaudeCodeAdd {file} [start [end]]`: lines from 1, `%` the current file.
fn add(ed: &mut Editor, arg: &str) -> Result<(), String> {
    let mut words = arg.split_whitespace();
    let file = words.next().ok_or("ClaudeCodeAdd: which file?")?;
    let path = if file == "%" {
        ed.buf().path.clone().ok_or("E499: Empty file name for '%'")?
    } else {
        PathBuf::from(crate::ex::expand_tilde(file))
    };
    if !path.exists() {
        return Err(format!("ClaudeCodeAdd: no such file: {}", path.display()));
    }
    let num = |w: &str| w.parse::<usize>().ok().filter(|&n| n > 0).ok_or_else(|| format!("ClaudeCodeAdd: not a line number: {w}"));
    let lines = match (words.next(), words.next(), words.next()) {
        (None, ..) => None,
        (Some(s), None, None) => Some((num(s)? - 1, num(s)? - 1)),
        (Some(s), Some(e), None) => {
            let (s, e) = (num(s)? - 1, num(e)? - 1);
            Some((s.min(e), s.max(e)))
        }
        _ => return Err("ClaudeCodeAdd: {file} [start [end]]".into()),
    };
    mention(ed, &path, lines)
}

/// The Ex commands.
pub fn ex(ed: &mut Editor, name: &str, range: Option<(usize, usize)>, arg: &str) -> Option<Result<(), String>> {
    Some(match name {
        "ClaudeCodeDiffAccept" | "ClaudeCodeDiffDeny" | "ClaudeCodeSend" if !arg.is_empty() => Err(format!("{name}: takes no argument")),
        "ClaudeCode" => toggle(ed, arg),
        "ClaudeCodeDiffAccept" => decide(ed, true),
        "ClaudeCodeDiffDeny" => decide(ed, false),
        "ClaudeCodeAdd" => add(ed, arg),
        "ClaudeCodeSend" => {
            let l = ed.buf().cursor.line;
            send_lines(ed, range.unwrap_or((l, l)))
        }
        _ => return None,
    })
}

/// `<Plug>(kiri-claude-send)`: the cursor line, or the lines selected.
pub fn key(ed: &mut Editor, key: Key) -> bool {
    if key != Key::Builtin(Builtin::ClaudeSend) {
        return false;
    }
    ed.pending.clear();
    let l = ed.buf().cursor.line;
    let lines = if matches!(ed.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock) {
        let (s, e) = ed.visual_bounds();
        ed.exit_visual();
        (s.line, e.line)
    } else {
        (l, l)
    };
    if let Err(e) = send_lines(ed, lines) {
        ed.error(e);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;

    /// A WebSocket client as Claude Code is one: the token from the lock
    /// file in the handshake, masked frames.
    struct Client(TcpStream);

    impl Client {
        fn connect(e: &mut Editor) -> Client {
            let (port, lock) = {
                let s = &e.claude.server.as_ref().expect("the server runs").0;
                (s.port(), s.lock_path().to_path_buf())
            };
            let lock: Value = serde_json::from_str(&std::fs::read_to_string(lock).unwrap()).unwrap();
            assert_eq!(lock["ideName"], "kiri");
            let token = lock["authToken"].as_str().unwrap();
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            write!(
                s,
                "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\
                 x-claude-code-ide-authorization: {token}\r\n\r\n"
            )
            .unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            assert!(line.starts_with("HTTP/1.1 101"), "{line}");
            while line != "\r\n" {
                line.clear();
                r.read_line(&mut line).unwrap();
            }
            let n = e.claude.clients.len();
            let t = Instant::now();
            while e.claude.clients.len() == n {
                take(e);
                assert!(t.elapsed() < Duration::from_secs(10), "no connection");
                std::thread::sleep(Duration::from_millis(2));
            }
            Client(s)
        }

        fn send(&mut self, v: &Value) {
            let p = v.to_string().into_bytes();
            let mut f = vec![0x81u8];
            match p.len() {
                n if n < 126 => f.push(0x80 | n as u8),
                n if n < 65536 => {
                    f.push(0x80 | 126);
                    f.extend((n as u16).to_be_bytes());
                }
                n => {
                    f.push(0x80 | 127);
                    f.extend((n as u64).to_be_bytes());
                }
            }
            let mask = [7u8, 1, 200, 33];
            f.extend(mask);
            f.extend(p.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
            self.0.write_all(&f).unwrap();
        }

        fn ready(&self) -> bool {
            self.0.set_read_timeout(Some(Duration::from_millis(3))).unwrap();
            let r = self.0.peek(&mut [0u8]).is_ok_and(|n| n > 0);
            self.0.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            r
        }

        fn recv(&mut self) -> Value {
            loop {
                let mut h = [0u8; 2];
                self.0.read_exact(&mut h).unwrap();
                let mut n = u64::from(h[1] & 0x7f);
                if n == 126 {
                    let mut b = [0u8; 2];
                    self.0.read_exact(&mut b).unwrap();
                    n = u64::from(u16::from_be_bytes(b));
                } else if n == 127 {
                    let mut b = [0u8; 8];
                    self.0.read_exact(&mut b).unwrap();
                    n = u64::from_be_bytes(b);
                }
                let mut p = vec![0u8; n as usize];
                self.0.read_exact(&mut p).unwrap();
                match h[0] & 0x0f {
                    1 => return serde_json::from_slice(&p).unwrap(),
                    8 => panic!("closed by kiri"),
                    _ => {}
                }
            }
        }
    }

    /// The next message to the client, taking the editor's events meanwhile.
    fn next(e: &mut Editor, c: &mut Client) -> Value {
        let t = Instant::now();
        loop {
            take(e);
            if c.ready() {
                return c.recv();
            }
            assert!(t.elapsed() < Duration::from_secs(10), "no answer");
        }
    }

    /// Nothing comes to the client for a while.
    fn silent(e: &mut Editor, c: &mut Client) -> bool {
        for _ in 0..20 {
            take(e);
            if c.ready() {
                return false;
            }
        }
        true
    }

    fn request(c: &mut Client, id: u64, method: &str, params: Value) {
        c.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    fn call(e: &mut Editor, c: &mut Client, id: u64, method: &str, params: Value) -> Value {
        request(c, id, method, params);
        let m = next(e, c);
        assert_eq!(m["id"], id, "{m}");
        m
    }

    /// A tool's text, as JSON when it is.
    fn tool(e: &mut Editor, c: &mut Client, id: u64, name: &str, args: Value) -> Value {
        let m = call(e, c, id, "tools/call", json!({"name": name, "arguments": args}));
        let t = m["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{m}")).to_string();
        serde_json::from_str(&t).unwrap_or(Value::String(t))
    }

    fn setup(name: &str) -> (Editor, PathBuf) {
        let dir = std::env::temp_dir().join(format!("kiri-claude-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.claude.lock_dir = Some(dir.join("ide"));
        (e, dir)
    }

    fn file(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn protocol() {
        let (mut e, dir) = setup("protocol");
        assert_eq!(e.exec_ex("ClaudeCode"), Ok(()));
        let p = port(&e).unwrap();
        let lock = dir.join("ide").join(format!("{p}.lock"));
        assert!(lock.exists());
        assert!(e.msg.as_ref().unwrap().0.contains(&format!("port {p}")));
        let mut c = Client::connect(&mut e);
        let m = call(&mut e, &mut c, 1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}}));
        assert_eq!(m["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(m["result"]["serverInfo"]["name"], "kiri");
        // A notification gets no answer; the next request does.
        c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        assert_eq!(call(&mut e, &mut c, 2, "ping", json!({}))["result"], json!({}));
        let m = call(&mut e, &mut c, 3, "tools/list", json!({}));
        let names: Vec<&str> = m["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        for n in ["openFile", "openDiff", "getCurrentSelection", "getLatestSelection", "getOpenEditors", "getWorkspaceFolders", "getDiagnostics", "checkDocumentDirty", "saveDocument", "closeAllDiffTabs"] {
            assert!(names.contains(&n), "{n}");
        }
        assert_eq!(call(&mut e, &mut c, 4, "nosuch", json!({}))["error"]["code"], -32601);
        let w = tool(&mut e, &mut c, 5, "getWorkspaceFolders", json!({}));
        assert_eq!(w["success"], true);
        assert_eq!(w["rootPath"], json!(std::env::current_dir().unwrap()));
        assert_eq!(tool(&mut e, &mut c, 6, "getDiagnostics", json!({})), json!([]));
        // Again: stopped, the lock file gone.
        assert_eq!(e.exec_ex("ClaudeCode"), Ok(()));
        assert!(!lock.exists());
        assert_eq!(port(&e), None);
        assert_eq!(e.exec_ex("ClaudeCode x"), Err("ClaudeCode: on, off or nothing".into()));
        // `on` and `off` only start, only stop.
        assert_eq!(e.exec_ex("ClaudeCode off"), Ok(()));
        assert_eq!(port(&e), None);
        assert_eq!(e.exec_ex("ClaudeCode on"), Ok(()));
        let p = port(&e).unwrap();
        assert_eq!(e.exec_ex("ClaudeCode on"), Ok(()));
        assert_eq!(port(&e), Some(p));
        assert_eq!(e.exec_ex("ClaudeCode off"), Ok(()));
        assert_eq!(port(&e), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn selections() {
        let (mut e, dir) = setup("selections");
        let a = file(&dir, "a.txt", "one\ntwo\nthree\n");
        e.exec_ex("ClaudeCode").unwrap();
        let mut c = Client::connect(&mut e);
        // A buffer without a file: no editor.
        let s = tool(&mut e, &mut c, 1, "getCurrentSelection", json!({}));
        assert_eq!(s, json!({"success": false, "message": "No active editor found"}));
        after(&mut e);
        assert!(silent(&mut e, &mut c));
        assert_eq!(tool(&mut e, &mut c, 2, "getLatestSelection", json!({}))["success"], false);
        e.open(&a).unwrap();
        e.feed_str("jl");
        let s = tool(&mut e, &mut c, 3, "getCurrentSelection", json!({}));
        assert_eq!(s["success"], true);
        assert_eq!(s["filePath"], json!(a));
        assert_eq!(s["selection"], json!({"start": {"line": 1, "character": 1}, "end": {"line": 1, "character": 1}, "isEmpty": true}));
        assert_eq!(s["text"], "");
        // The selection: sent once, when it changed.
        after(&mut e);
        let m = next(&mut e, &mut c);
        assert_eq!(m["method"], "selection_changed");
        assert_eq!(m["params"]["selection"]["isEmpty"], true);
        assert!(m.get("id").is_none());
        after(&mut e);
        assert!(silent(&mut e, &mut c));
        e.feed_str("vj");
        let s = tool(&mut e, &mut c, 4, "getCurrentSelection", json!({}));
        assert_eq!(s["text"], "wo\nth");
        assert_eq!(s["selection"], json!({"start": {"line": 1, "character": 1}, "end": {"line": 2, "character": 2}, "isEmpty": false}));
        after(&mut e);
        let m = next(&mut e, &mut c);
        assert_eq!(m["params"]["text"], "wo\nth");
        e.feed_str("<Esc>Vk");
        after(&mut e);
        let m = next(&mut e, &mut c);
        assert_eq!(m["params"]["text"], "two\nthree");
        assert_eq!(m["params"]["selection"]["start"], json!({"line": 1, "character": 0}));
        assert_eq!(m["params"]["selection"]["end"], json!({"line": 2, "character": 5}));
        e.feed_str("<Esc>");
        let s = tool(&mut e, &mut c, 5, "getLatestSelection", json!({}));
        assert_eq!(s["text"], "two\nthree");
        assert_eq!(s["success"], true);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files() {
        let (mut e, dir) = setup("files");
        let a = file(&dir, "a.rs", "fn main() {\n    let x = 1;\n}\n");
        let b = file(&dir, "b.txt", "bee\n");
        e.exec_ex("ClaudeCode").unwrap();
        let mut c = Client::connect(&mut e);
        let r = tool(&mut e, &mut c, 1, "openFile", json!({"filePath": a, "startText": "let", "endText": "1;"}));
        assert_eq!(r, json!(format!("Opened file: {}", a.display())));
        assert_eq!(e.buf().path.as_deref(), Some(a.as_path()));
        assert_eq!(e.mode, Mode::Visual);
        assert_eq!((e.vanchor, e.buf().cursor), (Pos::new(1, 4), Pos::new(1, 13)));
        let s = tool(&mut e, &mut c, 2, "getCurrentSelection", json!({}));
        assert_eq!(s["text"], "let x = 1;");
        // Without showing it: the window stays on a.rs.
        tool(&mut e, &mut c, 3, "openFile", json!({"filePath": b, "makeFrontmost": false}));
        assert_eq!(e.buf().path.as_deref(), Some(a.as_path()));
        let o = tool(&mut e, &mut c, 4, "getOpenEditors", json!({}));
        let tabs = o["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0]["label"], "a.rs");
        assert_eq!(tabs[0]["languageId"], "rust");
        assert_eq!(tabs[0]["isActive"], true);
        assert_eq!(tabs[1]["isActive"], false);
        assert!(tabs[0]["uri"].as_str().unwrap().starts_with("file:///"));
        // Changed, then written by Claude Code's request.
        let d = tool(&mut e, &mut c, 5, "checkDocumentDirty", json!({"filePath": a}));
        assert_eq!((d["success"].clone(), d["isDirty"].clone()), (json!(true), json!(false)));
        e.feed_str("<Esc>ggA // x<Esc>");
        assert_eq!(tool(&mut e, &mut c, 6, "checkDocumentDirty", json!({"filePath": a}))["isDirty"], true);
        let s = tool(&mut e, &mut c, 7, "saveDocument", json!({"filePath": a}));
        assert_eq!(s["saved"], true);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "fn main() { // x\n    let x = 1;\n}\n");
        assert!(!e.buf().modified());
        let missing = dir.join("none.txt");
        assert_eq!(tool(&mut e, &mut c, 8, "checkDocumentDirty", json!({"filePath": missing}))["success"], false);
        assert_eq!(tool(&mut e, &mut c, 9, "saveDocument", json!({"filePath": missing}))["success"], false);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `openDiff` until the diff is shown (its answer waits).
    fn open_diff(e: &mut Editor, c: &mut Client, id: u64, old: &Path, contents: &str, name: &str) {
        let n = e.claude.diffs.len();
        let args = json!({"old_file_path": old, "new_file_path": old, "new_file_contents": contents, "tab_name": name});
        request(c, id, "tools/call", json!({"name": "openDiff", "arguments": args}));
        let t = Instant::now();
        while e.claude.diffs.len() == n && !e.claude.diffs.iter().any(|d| d.id == id) {
            take(e);
            assert!(t.elapsed() < Duration::from_secs(10), "no diff");
        }
    }

    fn texts(m: &Value) -> Vec<String> {
        m["result"]["content"].as_array().unwrap_or_else(|| panic!("{m}")).iter().map(|t| t["text"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn diffs() {
        let (mut e, dir) = setup("diffs");
        let a = file(&dir, "a.txt", "one\ntwo\n");
        e.open(&a).unwrap();
        e.exec_ex("ClaudeCode").unwrap();
        let mut c = Client::connect(&mut e);
        open_diff(&mut e, &mut c, 1, &a, "one\nTWO\n", "✻ a.txt");
        assert_eq!(e.tabs.len(), 2);
        assert_eq!(e.wins.len(), 2);
        assert_eq!(e.buf().display_name(), "✻ a.txt");
        assert!(silent(&mut e, &mut c));
        // The person edits the proposal, then accepts it.
        e.feed_str("Goadded<Esc>");
        assert_eq!(e.exec_ex("ClaudeCodeDiffAccept"), Ok(()));
        let m = next(&mut e, &mut c);
        assert_eq!(m["id"], 1);
        assert_eq!(texts(&m), ["FILE_SAVED", "one\nTWO\nadded\n"]);
        assert_eq!(e.tabs.len(), 1);
        assert!(e.bufs.iter().all(|b| b.display_name() != "✻ a.txt"));
        // Claude Code writes the file: the buffer shows it, unchanged, and `u` goes back.
        std::fs::write(&a, "one\nTWO\nadded\n").unwrap();
        take(&mut e);
        assert_eq!(e.buf().text.to_string(), "one\nTWO\nadded");
        assert!(!e.buf().modified());
        e.feed_str("u");
        assert_eq!(e.buf().text.to_string(), "one\ntwo");
        e.feed_str("<C-r>");

        // Rejected.
        open_diff(&mut e, &mut c, 2, &a, "nope\n", "d2");
        assert_eq!(e.exec_ex("ClaudeCodeDiffDeny"), Ok(()));
        assert_eq!(texts(&next(&mut e, &mut c)), ["DIFF_REJECTED", "d2"]);
        assert_eq!(e.tabs.len(), 1);
        assert_eq!(e.exec_ex("ClaudeCodeDiffAccept"), Err("no change of Claude Code's in this tab page".into()));

        // The tab page closed by the person: rejected.
        open_diff(&mut e, &mut c, 3, &a, "x\n", "d3");
        e.exec_ex("tabclose").unwrap();
        after(&mut e);
        assert_eq!(texts(&next(&mut e, &mut c)), ["DIFF_REJECTED", "d3"]);
        assert!(e.claude.diffs.is_empty());
        // Back in a.txt: where the cursor is.
        assert_eq!(next(&mut e, &mut c)["method"], "selection_changed");

        // The same name again: the first is rejected; then all closed.
        open_diff(&mut e, &mut c, 4, &a, "x\n", "d4");
        open_diff(&mut e, &mut c, 5, &a, "y\n", "d4");
        let m = next(&mut e, &mut c);
        assert_eq!((m["id"].clone(), texts(&m)), (json!(4), vec!["DIFF_REJECTED".to_string(), "d4".into()]));
        assert_eq!(e.tabs.len(), 2);
        open_diff(&mut e, &mut c, 6, &dir.join("new.txt"), "new\n", "d6");
        assert_eq!(e.tabs.len(), 3);
        request(&mut c, 7, "tools/call", json!({"name": "closeAllDiffTabs", "arguments": {}}));
        let mut got: Vec<Value> = (0..3).map(|_| next(&mut e, &mut c)).collect();
        got.sort_by_key(|m| m["id"].as_u64());
        assert_eq!(got.iter().map(|m| m["id"].as_u64().unwrap()).collect::<Vec<_>>(), [5, 6, 7]);
        assert_eq!(texts(&got[2]), ["CLOSED_2_DIFF_TABS"]);
        assert_eq!(e.tabs.len(), 1);
        // No buffer is left for the new file.
        assert!(e.bufs.iter().all(|b| !b.display_name().contains("new.txt")));

        // The connection closes: its diff goes, unanswered.
        open_diff(&mut e, &mut c, 8, &a, "z\n", "d8");
        drop(c);
        let t = Instant::now();
        while !e.claude.diffs.is_empty() {
            take(&mut e);
            assert!(t.elapsed() < Duration::from_secs(10));
        }
        assert_eq!(e.tabs.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mentions() {
        let (mut e, dir) = setup("mentions");
        let a = file(&dir, "a.txt", "one\n\n  \nfour\nfive\n");
        e.open(&a).unwrap();
        e.run_ex("nmap <Space>c <Plug>(kiri-claude-send)");
        e.run_ex("xmap <Space>c <Plug>(kiri-claude-send)");
        // Not running, then running with no one.
        assert_eq!(e.exec_ex("ClaudeCodeSend"), Err("Claude Code is not connected: :ClaudeCode first, then /ide in claude".into()));
        e.exec_ex("ClaudeCode").unwrap();
        let p = port(&e).unwrap();
        e.feed_str("<Space>c");
        assert!(e.beeped);
        assert_eq!(e.msg.as_ref().unwrap().0, format!("Claude Code is not connected yet: /ide in claude (port {p})"));
        let mut c = Client::connect(&mut e);
        assert_eq!(e.exec_ex("2,4ClaudeCodeSend"), Ok(()));
        let m = next(&mut e, &mut c);
        assert_eq!(m["method"], "at_mentioned");
        assert_eq!(m["params"], json!({"filePath": a, "lineStart": 1, "lineEnd": 3}));
        assert_eq!(e.msg.as_ref().unwrap().0, "sent to Claude Code: @a.txt#L2-4");
        // The key: the cursor line, the lines selected.
        e.feed_str("G<Space>c");
        assert_eq!(next(&mut e, &mut c)["params"], json!({"filePath": a, "lineStart": 4, "lineEnd": 4}));
        e.feed_str("ggVj<Space>c");
        assert_eq!(e.mode, Mode::Normal);
        assert_eq!(next(&mut e, &mut c)["params"], json!({"filePath": a, "lineStart": 0, "lineEnd": 1}));
        // Blank lines: nothing.
        e.feed_str("Vj<Space>c");
        assert!(!e.beeped);
        assert!(silent(&mut e, &mut c));
        // A file, whole or some of its lines.
        assert_eq!(e.exec_ex("ClaudeCodeAdd %"), Ok(()));
        assert_eq!(next(&mut e, &mut c)["params"], json!({"filePath": a}));
        assert_eq!(e.exec_ex(&format!("ClaudeCodeAdd {} 5 4", a.display())), Ok(()));
        assert_eq!(next(&mut e, &mut c)["params"], json!({"filePath": a, "lineStart": 3, "lineEnd": 4}));
        assert!(e.exec_ex("ClaudeCodeAdd nosuch.txt").is_err());
        assert!(e.exec_ex("ClaudeCodeAdd % x").is_err());
        // A buffer without a file: not sent, and said why.
        e.exec_ex("enew").unwrap();
        e.feed_str("itext<Esc><Space>c");
        assert!(e.beeped);
        assert!(e.msg.as_ref().unwrap().0.starts_with("this buffer has no file"));
        assert!(silent(&mut e, &mut c));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `:Claude` (#91) starts Claude Code so that it connects by itself.
    #[test]
    fn command_line() {
        let (mut e, dir) = setup("command");
        assert_eq!(command(&e, "claude"), "claude");
        e.exec_ex("ClaudeCode").unwrap();
        let p = port(&e).unwrap();
        assert_eq!(command(&e, "claude"), format!("CLAUDE_CODE_SSE_PORT={p} ENABLE_IDE_INTEGRATION=true claude"));
        quit(&mut e);
        assert_eq!(port(&e), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
