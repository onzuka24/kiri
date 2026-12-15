//! JSON-lines RPC so external programs (AI agents, a collaboration hub, test
//! harnesses) can drive and observe the editor.
//!
//! Request:  `{"id": 1, "method": "edit", "params": {...}}`
//! Response: `{"id": 1, "result": {...}}` or `{"id": 1, "error": {"code": .., "message": ".."}}`
//! Notification (to subscribers): `{"method": "changed", "params": <state>}`
//!
//! Positions are 0-based `{line, col}` with `col` counted in Unicode scalar
//! values. Every mutating call is one undo step.
//!
//! Several agents can work in one session beside the person at the screen:
//!
//! - `path` on a reading or writing call names the buffer it is for. A file
//!   that is not open yet is opened in the background: the windows stay as
//!   they are. Without `path` the call is for the buffer on screen.
//! - `expect` on `edit` / `set_lines` is what the caller last read in the
//!   range it replaces. The call fails with code 409 only if that range now
//!   holds something else, and the error carries what it holds (`data`), so
//!   the caller can think again without reading. Changes elsewhere in the
//!   buffer do not matter.
//! - `if_version` is the stricter check: 409 if anything in the buffer
//!   changed since the caller last looked.
//! - `undo` / `redo` take one step of a buffer's undo tree, as `u` and
//!   `Ctrl-R` do: the newest change first, whoever made it (#157).
//! - `fog` is the deep fog (#75): `{"enter": true}` brings it, `{}` says
//!   what changed since, `{"clear": true}` clears it and returns the diff.
//!   `{"join": true}` and `{"leave": true}` are for sessions working as
//!   equals (#88): the last to leave a fog a `join` brought clears it.
//! - `hello` (`name`, `role`: `agent` or `viewer`) and `agents` are about
//!   the connections to a `--listen` session; `server::Hub` answers them.
//!   Here (`--embed`, one caller) `hello` does nothing and the list is
//!   empty.

use std::path::Path;

use serde_json::{json, Value};

use crate::buffer::Pos;
use crate::editor::Editor;
use crate::key::Key;
use crate::search;

pub const METHODS: &[&str] = &[
    "state", "keys", "ex", "get_lines", "get_text", "set_lines", "edit", "edits", "insert", "undo", "redo", "search", "fog", "hello", "agents", "agent_state", "report", "open", "save", "set_cursor", "registers", "subscribe", "quit", "help",
];

/// Code, message, and for a conflict what the caller needs to go on.
struct RpcError(i64, String, Option<Value>);

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> RpcError {
        RpcError(code, message.into(), None)
    }
}

impl From<String> for RpcError {
    fn from(s: String) -> Self {
        RpcError::new(400, s)
    }
}

impl From<&str> for RpcError {
    fn from(s: &str) -> Self {
        RpcError::new(400, s)
    }
}

type R = Result<Value, RpcError>;

pub fn state(ed: &Editor) -> Value {
    let b = ed.buf();
    let (seq, last) = b.undo.seq();
    json!({
        "mode": ed.mode.name(),
        "buffer": ed.cur,
        "path": b.path.as_ref().map(|p| p.display().to_string()),
        // What relative paths (here and in `buffers`) are relative to.
        "cwd": std::env::current_dir().ok().map(|p| p.display().to_string()),
        "version": b.version,
        "modified": b.modified(),
        "filetype": b.opt.filetype,
        "deepfog": ed.set.deepfog,
        // The state in the undo tree (`:undo N` goes to one) and the newest.
        "undo": {"seq": seq, "last": last},
        "line_count": b.line_count(),
        "cursor": {"line": b.cursor.line, "col": b.cursor.col},
        "message": ed.msg.as_ref().map(|(m, err)| json!({"text": m, "error": err})),
        "pending": ed.pending_display(),
        "buffers": ed.bufs.iter().enumerate().map(|(i, b)| json!({
            "path": b.path.as_ref().map(|p| p.display().to_string()),
            "modified": b.modified(),
            "version": b.version,
            // In a window of some tab page (what `kiri {file}` waits on, #108).
            "shown": i == ed.cur || ed.shown_elsewhere(i),
        })).collect::<Vec<_>>(),
        "window": ed.win,
        // The tab page shown (from 1) and how many there are; `windows` are
        // the ones of this tab page.
        "tab": ed.tab + 1,
        "tabs": ed.tabs.len(),
        "windows": ed.rects().into_iter().map(|(id, r)| {
            let (bi, v) = ed.win_state(id);
            json!({
                "id": id,
                "buffer": bi,
                "cursor": {"line": v.cursor.line, "col": v.cursor.col},
                "top": v.top,
                "row": r.y,
                "col": r.x,
                "height": r.text_h(),
                "width": r.text_w(),
            })
        }).collect::<Vec<_>>(),
    })
}

fn pos(v: &Value, name: &str) -> Result<Pos, RpcError> {
    let p = v.get(name).ok_or_else(|| RpcError::new(400, format!("missing param: {name}")))?;
    let line = p.get("line").and_then(Value::as_u64).ok_or("position needs integer line")?;
    let col = p.get("col").and_then(Value::as_u64).unwrap_or(0);
    Ok(Pos::new(line as usize, col as usize))
}

fn str_param<'a>(v: &'a Value, name: &str) -> Result<&'a str, RpcError> {
    v.get(name).and_then(Value::as_str).ok_or_else(|| RpcError::new(400, format!("missing string param: {name}")))
}

/// Whether buffer `i` may be changed: not an image (#34), and with
/// `if_version`, not changed since that version.
fn check_version(ed: &Editor, i: usize, params: &Value) -> Result<(), RpcError> {
    #[cfg(feature = "image")]
    if let Some(e) = crate::builtin::image::read_only(&ed.bufs[i]) {
        return Err(RpcError::new(400, e));
    }
    #[cfg(feature = "help")]
    if let Some(e) = crate::builtin::help::read_only(ed, &ed.bufs[i]) {
        return Err(RpcError::new(400, e));
    }
    if let Some(v) = params.get("if_version").and_then(Value::as_u64) {
        let cur = ed.bufs[i].version;
        if v != cur {
            return Err(RpcError::new(409, format!("version conflict: buffer is at {cur}, caller expected {v}")));
        }
    }
    Ok(())
}

/// The buffer a call is for: the one of `path`, opened in the background if
/// it is not open yet, or the current one. Its file is looked at first
/// (#234): changed on disk, a buffer with no changes is read again, and the
/// answer says what was found.
fn target(ed: &mut Editor, p: &Value) -> Result<usize, RpcError> {
    let i = match p.get("path").and_then(Value::as_str) {
        Some(path) => ed.open_background(Path::new(path))?,
        None => ed.cur,
    };
    #[cfg(feature = "gaslight")]
    if let Some(said) = crate::builtin::gaslight::refresh(ed, i) {
        ed.outside.push(said);
    }
    Ok(i)
}

/// What a writing call answers: the editor's state as ever, or, for a call
/// with `path`, just that buffer (an agent has no use for the screen).
fn done(ed: &Editor, i: usize, p: &Value) -> Value {
    if p.get("path").is_none() {
        return state(ed);
    }
    let b = &ed.bufs[i];
    json!({"path": b.path.as_ref().map(|p| p.display().to_string()), "buffer": i, "version": b.version, "modified": b.modified(), "line_count": b.line_count(), "deepfog": ed.set.deepfog})
}

/// `expect` as text: a string, or lines as `get_lines` gives them.
fn expected(p: &Value) -> Result<Option<String>, RpcError> {
    match p.get("expect") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.replace("\r\n", "\n"))),
        Some(Value::Array(a)) => Ok(Some(a.iter().map(|v| v.as_str().unwrap_or("")).collect::<Vec<_>>().join("\n"))),
        Some(_) => Err("expect must be a string or an array of lines".into()),
    }
}

/// The 409 for a range that no longer holds what the caller expects, with
/// what lines `[s, e)` hold now (clamped to the buffer).
fn conflict(ed: &Editor, i: usize, s: usize, e: usize) -> RpcError {
    let b = &ed.bufs[i];
    let n = b.line_count();
    let (s, e) = (s.min(n), e.clamp(s.min(n), n));
    let lines: Vec<String> = (s..e).map(|l| b.line_string(l)).collect();
    RpcError(
        409,
        format!("conflict: lines {s}..{e} are not what the caller expects (see data for what they hold now)"),
        Some(json!({"start": s, "end": e, "lines": lines, "line_count": n, "version": b.version})),
    )
}

/// Replace chars `[s, e)` as one undo step, shifting the local cursor so a
/// human typing elsewhere is not disturbed (other windows on the buffer
/// follow through `Buffer::changes`).
fn apply_edit(ed: &mut Editor, i: usize, s: usize, e: usize, text: &str, all_lines_deleted: bool) {
    apply_edits(ed, i, vec![(s, e, text.to_string())], all_lines_deleted);
}

/// The edits of chars `[s, e)` in the order of the text (indexes into
/// `spans`): by where they start, an insertion (`s == e`) before a
/// replacement that starts at the same place, and insertions at one place
/// in the order given (as LSP's text edits). Made from the last to the
/// first, every edit lands where it would if all were made at once on the
/// text as it was (#156: `proofs::edits_as_if_at_once_*`).
pub(crate) fn text_order(spans: &[(usize, usize)]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by_key(|&k| (spans[k].0, spans[k].1, k));
    order
}

/// Whether two of the edits overlap, `order` being their `text_order`:
/// two replacements share a char, or an insertion is inside a replacement
/// (at its start or its end it is not). Each starts no earlier than the
/// one before it, so only neighbours need a look.
pub(crate) fn overlap(spans: &[(usize, usize)], order: &[usize]) -> bool {
    order.windows(2).any(|w| spans[w[0]].1 > spans[w[1]].0)
}

/// Several replacements of chars `[s, e)`, which do not overlap, as one
/// undo step. They are made from the last to the first, so that the
/// positions of the ones still to come stay right.
pub(crate) fn apply_edits(ed: &mut Editor, i: usize, mut edits: Vec<(usize, usize, String)>, all_lines_deleted: bool) {
    let order = text_order(&edits.iter().map(|e| (e.0, e.1)).collect::<Vec<_>>());
    let edits: Vec<_> = order.iter().rev().map(|&k| std::mem::take(&mut edits[k])).collect();
    ed.external_edit_in(i, |b| {
        for (s, e, text) in edits {
            let text = text.replace("\r\n", "\n");
            let cur = b.pos_to_idx(b.cursor);
            b.replace(s..e, &text);
            let added = text.chars().count();
            b.fog_mark(s..s + added);
            let new_cur = if cur >= e {
                cur - (e - s) + added
            } else if cur > s {
                s
            } else {
                cur
            };
            b.cursor = b.idx_to_pos(new_cur);
        }
        if all_lines_deleted {
            b.empty = true;
        }
    });
}

fn dispatch(ed: &mut Editor, method: &str, p: &Value) -> R {
    match method {
        "state" => Ok(state(ed)),
        // The subscription itself is made by the socket server (`server.rs`).
        "subscribe" => Ok(state(ed)),
        "keys" => {
            // Without `remap` the keys mean what they mean in an editor
            // with no kirirc: the user's mappings must not change what an
            // agent's `J` does.
            let keys = Key::parse_seq(str_param(p, "keys")?);
            if p.get("remap").and_then(Value::as_bool).unwrap_or(false) {
                ed.feed(&keys);
            } else {
                ed.feed_clean(&keys);
            }
            Ok(state(ed))
        }
        "ex" => {
            ed.msg = None;
            ed.run_ex(str_param(p, "cmd")?);
            match &ed.msg {
                Some((m, true)) => Err(RpcError::new(400, m.clone())),
                _ => Ok(state(ed)),
            }
        }
        "get_lines" => {
            let i = target(ed, p)?;
            let b = &ed.bufs[i];
            let n = b.line_count();
            let s = p.get("start").and_then(Value::as_u64).map_or(0, |v| v as usize).min(n);
            let e = p.get("end").and_then(Value::as_u64).map_or(n, |v| v as usize).clamp(s, n);
            let lines: Vec<String> = (s..e).map(|l| b.line_string(l)).collect();
            Ok(json!({"start": s, "lines": lines, "version": b.version}))
        }
        "get_text" => {
            let i = target(ed, p)?;
            let b = &ed.bufs[i];
            Ok(json!({"text": b.text.to_string(), "version": b.version}))
        }
        "set_lines" => {
            let i = target(ed, p)?;
            check_version(ed, i, p)?;
            let b = &ed.bufs[i];
            let n = b.line_count();
            let s = p.get("start").and_then(Value::as_u64).ok_or("missing start")? as usize;
            let e = p.get("end").and_then(Value::as_u64).map_or(s, |v| v as usize);
            let expect = expected(p)?;
            if s > n || e > n || s > e {
                // With `expect` the caller read the range before: the
                // buffer has changed under it.
                if expect.is_some() && s <= e {
                    return Err(conflict(ed, i, s, e));
                }
                return Err(RpcError::new(400, format!("line range {s}..{e} out of bounds (line_count {n})")));
            }
            if expect.is_some_and(|x| x != (s..e).map(|l| b.line_string(l)).collect::<Vec<_>>().join("\n")) {
                return Err(conflict(ed, i, s, e));
            }
            let lines: Vec<String> = p
                .get("lines")
                .and_then(Value::as_array)
                .ok_or("missing lines array")?
                .iter()
                .map(|v| v.as_str().unwrap_or("").to_string())
                .collect();
            // Translate a line splice into a char-range replacement.
            let (cs, ce, text) = if s == e && s == n {
                if lines.is_empty() {
                    return Ok(done(ed, i, p));
                }
                (b.text.len_chars(), b.text.len_chars(), format!("\n{}", lines.join("\n")))
            } else if s == e {
                (b.line_start(s), b.line_start(s), format!("{}\n", lines.join("\n")))
            } else if lines.is_empty() {
                if e < n {
                    (b.line_start(s), b.line_start(e), String::new())
                } else if s > 0 {
                    (b.line_end(s - 1), b.text.len_chars(), String::new())
                } else {
                    (0, b.text.len_chars(), String::new())
                }
            } else {
                (b.line_start(s), b.line_end(e - 1), lines.join("\n"))
            };
            let all = s == 0 && e == n && lines.is_empty();
            apply_edit(ed, i, cs, ce, &text, all);
            Ok(done(ed, i, p))
        }
        "edits" => {
            // Several `edit`s at once: all of them go in, as one undo step,
            // or (a position out of range, an `expect` that does not hold,
            // two that overlap) none does.
            let i = target(ed, p)?;
            check_version(ed, i, p)?;
            let b = &ed.bufs[i];
            let list = p.get("edits").and_then(Value::as_array).ok_or("missing edits array")?;
            let mut spans = Vec::with_capacity(list.len());
            for (k, e) in list.iter().enumerate() {
                let (start, end) = (pos(e, "start")?, pos(e, "end")?);
                let expect = expected(e)?;
                let fail = |mut err: RpcError| {
                    err.1 = format!("edit {k}: {}", err.1);
                    if let Some(Value::Object(d)) = &mut err.2 {
                        d.insert("index".into(), json!(k));
                    }
                    err
                };
                if [start, end].iter().any(|q| q.line > b.last_line() || q.col > b.line_len(q.line)) {
                    return Err(fail(match expect {
                        Some(_) => conflict(ed, i, start.line, end.line + 1),
                        None => RpcError::new(400, format!("position out of range (line_count {})", b.line_count())),
                    }));
                }
                let (s, en) = (b.pos_to_idx(start), b.pos_to_idx(end));
                if en < s {
                    return Err(fail("end before start".into()));
                }
                if expect.is_some_and(|x| b.text.slice(s..en) != x.as_str()) {
                    return Err(fail(conflict(ed, i, start.line, end.line + 1)));
                }
                spans.push((s, en, str_param(e, "text")?.to_string()));
            }
            let ranges: Vec<(usize, usize)> = spans.iter().map(|x| (x.0, x.1)).collect();
            if overlap(&ranges, &text_order(&ranges)) {
                return Err("edits overlap".into());
            }
            if !spans.is_empty() {
                apply_edits(ed, i, spans, false);
            }
            Ok(done(ed, i, p))
        }
        "edit" | "insert" => {
            let i = target(ed, p)?;
            check_version(ed, i, p)?;
            let b = &ed.bufs[i];
            let start = pos(p, if method == "insert" { "at" } else { "start" })?;
            let end = if method == "insert" { start } else { pos(p, "end")? };
            let expect = if method == "edit" { expected(p)? } else { None };
            for q in [start, end] {
                // Never clamp silently: an agent with a stale view must find out.
                if q.line > b.last_line() || q.col > b.line_len(q.line) {
                    if expect.is_some() {
                        return Err(conflict(ed, i, start.line, end.line + 1));
                    }
                    return Err(RpcError::new(
                        400,
                        format!("position {}:{} out of range (line_count {}); use set_lines to append", q.line, q.col, b.line_count()),
                    ));
                }
            }
            let (s, e) = (b.pos_to_idx(start), b.pos_to_idx(end));
            if e < s {
                return Err("end before start".into());
            }
            if expect.is_some_and(|x| b.text.slice(s..e) != x.as_str()) {
                return Err(conflict(ed, i, start.line, end.line + 1));
            }
            let text = str_param(p, "text")?.to_string();
            apply_edit(ed, i, s, e, &text, false);
            Ok(done(ed, i, p))
        }
        "undo" | "redo" => {
            // One step of the buffer's undo tree, as `u` / `Ctrl-R` takes it
            // (#157): the newest change first, whoever made it. `moved` is
            // false when there was none to take, which is no error.
            let i = target(ed, p)?;
            check_version(ed, i, p)?;
            let step = if method == "undo" { crate::undo::Step::Undo } else { crate::undo::Step::Redo(None) };
            let moved = ed.undo_in(i, step);
            let mut v = done(ed, i, p);
            v["moved"] = json!(moved);
            Ok(v)
        }
        "hello" => Ok(json!({})),
        // The help (#94): a topic's Markdown, English unless `lang` says.
        #[cfg(feature = "help")]
        "help" => crate::builtin::help::rpc(p).map_err(|e| RpcError::new(404, e)),
        #[cfg(not(feature = "help"))]
        "help" => Err(RpcError::new(400, "help is not in this build of kiri (feature help)".to_string())),
        "agents" => Ok(json!({"agents": []})),
        // The switches (#43): listed, and one turned.
        #[cfg(feature = "toggles")]
        "toggles" | "toggle" => crate::builtin::toggles::rpc(ed, method, p).map_err(|(c, m)| RpcError::new(c, m)),
        #[cfg(not(feature = "toggles"))]
        "toggles" | "toggle" => Err(RpcError::new(400, format!("{method} is not in this build of kiri (feature toggles)"))),
        // The language servers (#143): the diagnostics, and asking about a
        // place without waiting (the answer is fetched by its id).
        #[cfg(feature = "lsp")]
        "lsp_diagnostics" | "lsp_request" | "lsp_result" => crate::builtin::lsp::rpc(ed, method, p).map_err(|(c, m)| RpcError::new(c, m)),
        #[cfg(not(feature = "lsp"))]
        "lsp_diagnostics" | "lsp_request" | "lsp_result" => Err(RpcError::new(400, format!("{method} is not in this build of kiri (feature lsp)"))),
        // The Ghostty grid (#103): its cells, and moving between them.
        #[cfg(feature = "ghostty")]
        "grid" => crate::builtin::grid::rpc(ed, p).map_err(|e| RpcError::new(400, e)),
        #[cfg(not(feature = "ghostty"))]
        "grid" => Err(RpcError::new(400, "grid is not in this build of kiri (feature ghostty)".to_string())),
        // A Claude Code hook's state (#104) is for the hub of `--listen`.
        "agent_state" => Ok(json!({})),
        // A lookout's list of problems (#102) is kept per connection by the
        // socket's hub; here there is no connection to keep it on.
        "report" => Err(RpcError::new(400, "report is for a lookout on a --listen socket")),
        "fog" => {
            // The deep fog: bring it, look at it, clear it. The diff of every
            // file is in the answer when it clears, unless it is large: then
            // ask for one file with `path` (and no `clear`). `join` and
            // `leave` are for sessions working as equals (#88); here
            // (`--embed`) the one caller is connection 0.
            let flag = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(false);
            if flag("join") || flag("leave") {
                return Ok(fog_peer(ed, 0, p)?);
            }
            if flag("enter") && !ed.set.deepfog {
                ed.set.deepfog = true;
                ed.fog_enter();
            }
            let mut out = fog_report(ed);
            if p.get("path").is_some() {
                let i = target(ed, p)?;
                out["diff"] = json!(ed.fog_diff(i));
            }
            if flag("clear") && ed.set.deepfog {
                fog_clear_into(ed, &mut out);
            }
            Ok(out)
        }
        "search" => {
            let pat = str_param(p, "pattern")?;
            let re = ed.regex_for(pat)?;
            let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(1000) as usize;
            let i = target(ed, p)?;
            let b = &ed.bufs[i];
            let mut out = Vec::new();
            'outer: for l in 0..b.line_count() {
                for (s, e) in search::line_matches(&b.line_cow(l), &re) {
                    out.push(json!({"line": l, "col": s, "end_col": e}));
                    if out.len() >= limit {
                        break 'outer;
                    }
                }
            }
            Ok(json!({"matches": out}))
        }
        "open" => {
            // `background`: the buffer joins the list, the screen stays.
            if p.get("background").and_then(Value::as_bool).unwrap_or(false) {
                let i = target(ed, p)?;
                return Ok(done(ed, i, p));
            }
            ed.open(Path::new(str_param(p, "path")?))?;
            // `focus`: Ghostty's focus to this kiri's terminal (`kiri {file}`
            // typed in a split, #108).
            #[cfg(feature = "ghostty")]
            if p.get("focus").and_then(Value::as_bool).unwrap_or(false) {
                crate::builtin::ghostty::focus_self(ed);
            }
            Ok(state(ed))
        }
        "save" => {
            // `path` is the buffer to save; `as` writes the current one
            // under another name. A file changed on disk since it was read
            // is not written over, unless `force` (#231): the caller is
            // told (409), and nobody is asked at the screen.
            let i = target(ed, p)?;
            let force = p.get("force").and_then(Value::as_bool).unwrap_or(false);
            #[cfg(feature = "gaslight")]
            if p.get("as").is_none() && !force && crate::builtin::gaslight::may_write(ed, i).is_err() {
                let name = ed.bufs[i].path.as_ref().map_or(String::new(), |f| f.display().to_string());
                return Err(RpcError::new(
                    409,
                    format!("{name} changed on disk since kiri read it: nothing written (`force` writes the editor's text over it)"),
                ));
            }
            if i != ed.cur {
                let b = &ed.bufs[i];
                let file = b.path.clone().ok_or("E32: No file name")?;
                #[cfg(feature = "image")]
                if let Some(res) = crate::builtin::image::write(b, &file) {
                    res?;
                    return Ok(done(ed, i, p));
                }
                b.write_to(&file).map_err(|e| format!("E212: Can't open file for writing: {e}"))?;
                ed.written(i);
                return Ok(done(ed, i, p));
            }
            let cmd = match p.get("as").and_then(Value::as_str) {
                Some(file) => format!("w! {file}"),
                None if force => "w!".to_string(),
                None => "w".to_string(),
            };
            dispatch(ed, "ex", &json!({"cmd": cmd})).map(|st| if p.get("path").is_some() { done(ed, i, p) } else { st })
        }
        "set_cursor" => {
            let at = pos(p, "at")?;
            let b = ed.bufm();
            b.cursor = at;
            ed.clamp_cursor();
            ed.scroll_to_cursor();
            Ok(state(ed))
        }
        "registers" => {
            // Registers that hold text (not the clipboard or read-only ones).
            let mut out = serde_json::Map::new();
            for c in "\"0123456789-abcdefghijklmnopqrstuvwxyz".chars() {
                if let Some(r) = ed.regs.get(c).filter(|r| !r.text.is_empty()) {
                    out.insert(c.to_string(), json!({"text": r.text, "linewise": r.linewise, "blockwise": r.block.is_some()}));
                }
            }
            Ok(Value::Object(out))
        }
        "quit" => {
            let force = p.get("force").and_then(Value::as_bool).unwrap_or(false);
            dispatch(ed, "ex", &json!({"cmd": if force { "qa!" } else { "qa" }}))
        }
        _ => Err(RpcError::new(404, format!("unknown method: {method} (available: {})", METHODS.join(", ")))),
    }
}

/// The fog now: whether there is one, and the files changed in it; with
/// `members` once sessions have joined it (#88: `[fog N]` on the status line).
fn fog_report(ed: &Editor) -> Value {
    let list: Vec<Value> = ed.fog_files().iter().map(|f| json!({"path": f.name, "added": f.added, "removed": f.removed})).collect();
    let mut out = json!({"deepfog": ed.set.deepfog, "files": list});
    if let (true, Some(m)) = (ed.set.deepfog, &ed.fog_peers.members) {
        out["members"] = json!(m.len());
    }
    out
}

/// The fog clears; `out` gets the diff of every file, unless it is large.
fn fog_clear_into(ed: &mut Editor, out: &mut Value) {
    ed.set.deepfog = false;
    let (_, text) = ed.fog_clear();
    out["deepfog"] = json!(false);
    if text.len() <= 256 * 1024 {
        out["diff"] = json!(text);
    } else {
        out["diff_omitted"] = json!(format!("{} bytes: ask for one file at a time with `path` before clearing", text.len()));
    }
}

/// `fog` with `join` or `leave`, from connection `conn` (#88). `join`
/// brings the fog if there is none. `leave` from the last member clears a
/// fog a `join` brought and answers what `clear` does, with `last`; a fog
/// brought otherwise stays for whoever brought it.
pub(crate) fn fog_peer(ed: &mut Editor, conn: usize, p: &Value) -> Result<Value, String> {
    if p.get("join").and_then(Value::as_bool).unwrap_or(false) {
        let (brought, members) = ed.fog_join(conn);
        return Ok(json!({"deepfog": true, "members": members, "brought": brought}));
    }
    match ed.fog_leave(conn)? {
        crate::deepfog::Left::Others(n) => Ok(json!({"last": false, "members": n})),
        crate::deepfog::Left::Last(clears) => {
            let mut out = fog_report(ed);
            if clears {
                fog_clear_into(ed, &mut out);
            }
            out["last"] = json!(true);
            out["members"] = json!(0);
            Ok(out)
        }
    }
}

/// Handle one request line. Returns the response line (None for notifications
/// sent without an id).
pub fn handle_line(ed: &mut Editor, line: &str) -> Option<String> {
    match serde_json::from_str(line) {
        Ok(req) => handle_request(ed, &req),
        Err(e) => Some(json!({"id": null, "error": {"code": 400, "message": format!("parse error: {e}")}}).to_string()),
    }
}

/// One request already parsed; the answer, unless it is a notification.
pub fn handle_request(ed: &mut Editor, req: &Value) -> Option<String> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(json!({}));

    // Nobody at the screen is asked about what a request does (#231).
    let was = std::mem::replace(&mut ed.in_rpc, true);
    let res = dispatch(ed, method, &params);
    ed.in_rpc = was;
    // Files found changed on disk (#234), with the answer or the error.
    #[cfg(feature = "gaslight")]
    let outside = std::mem::take(&mut ed.outside);
    let id = id?;
    #[allow(unused_mut)]
    let mut answer = match res {
        Ok(v) => json!({"id": id, "result": v}),
        Err(RpcError(code, message, None)) => json!({"id": id, "error": {"code": code, "message": message}}),
        Err(RpcError(code, message, Some(data))) => json!({"id": id, "error": {"code": code, "message": message, "data": data}}),
    };
    #[cfg(feature = "gaslight")]
    if !outside.is_empty() {
        answer["outside"] = json!(outside);
    }
    Some(answer.to_string())
}

pub fn notification(ed: &Editor) -> String {
    json!({"method": "changed", "params": state(ed)}).to_string()
}

/// Proofs for the Kani model checker (#156): `cargo kani --harness edits`.
/// Fixed arrays rather than `Vec`s keep them small for the solver.
#[cfg(kani)]
mod proofs {
    use super::{overlap, text_order};

    /// Up to this many chars of text, and this many edits; each edit puts
    /// in at most one char, so the text never gets longer than `CAP`.
    const LEN: usize = 3;
    const N: usize = 3;
    const CAP: usize = LEN + N;

    /// A text and the edits in it, each one replacing its chars with
    /// nothing or with a letter of its own (so a lost one shows).
    struct Case {
        text: [u8; CAP],
        len: usize,
        spans: [(usize, usize); N],
        texts: [Option<u8>; N],
        n: usize,
    }

    /// Any text of up to `LEN` chars with `n` edits in it. The number of
    /// edits is not left to the solver: with a slice of unknown length it
    /// would follow every path of the standard library's sort.
    fn any_case(n: usize) -> Case {
        let len: usize = kani::any_where(|&l| l <= LEN);
        let mut spans = [(0, 0); N];
        let mut texts = [None; N];
        for k in 0..n {
            let s: usize = kani::any_where(|&s| s <= len);
            let e: usize = kani::any_where(|&e| s <= e && e <= len);
            spans[k] = (s, e);
            texts[k] = if kani::any() { Some(b'A' + k as u8) } else { None };
        }
        Case { text: [b'x', b'y', b'z', 0, 0, 0], len, spans, texts, n }
    }

    /// Whether no two edits overlap: two replacements share no char, and no
    /// insertion is strictly inside a replacement (one at its start or its
    /// end is fine).
    fn disjoint(spans: &[(usize, usize)]) -> bool {
        for a in 0..spans.len() {
            for b in 0..spans.len() {
                let ((s, e), (t, f)) = (spans[a], spans[b]);
                if a != b && s < e && t < f && s < f && t < e {
                    return false;
                }
                if s == e && t < s && s < f {
                    return false;
                }
            }
        }
        true
    }

    /// What `edits` promises: every edit made at once on the text as it
    /// was. Insertions at a place come before a replacement that starts
    /// there, and among themselves in the order given.
    fn at_once(c: &Case) -> ([u8; CAP], usize) {
        let spans = &c.spans[..c.n];
        let (mut out, mut m) = ([0u8; CAP], 0);
        let mut p = 0;
        loop {
            for k in 0..c.n {
                if spans[k] == (p, p) {
                    if let Some(x) = c.texts[k] {
                        out[m] = x;
                        m += 1;
                    }
                }
            }
            if p == c.len {
                return (out, m);
            }
            match (0..c.n).find(|&k| spans[k].0 == p && spans[k].1 > p) {
                Some(k) => {
                    if let Some(x) = c.texts[k] {
                        out[m] = x;
                        m += 1;
                    }
                    p = spans[k].1;
                }
                None => {
                    out[m] = c.text[p];
                    m += 1;
                    p += 1;
                }
            }
        }
    }

    /// `edits` refuses exactly the edits that overlap.
    fn refuse_only_overlaps(n: usize) {
        let c = any_case(n);
        let spans = &c.spans[..c.n];
        assert_eq!(overlap(spans, &text_order(spans)), !disjoint(spans));
    }

    /// Made one at a time from the last in the text to the first, as
    /// `apply_edits` makes them, the edits give the text `at_once` promises:
    /// none is lost or made on another's text.
    fn as_if_at_once(n: usize) {
        let c = any_case(n);
        let spans = &c.spans[..c.n];
        kani::assume(disjoint(spans));
        let (mut t, mut len) = (c.text, c.len);
        for &k in text_order(spans).iter().rev() {
            // `replace(s..e, text)` on the rope.
            let (s, e) = spans[k];
            let add = usize::from(c.texts[k].is_some());
            let mut u = [0u8; CAP];
            u[..s].copy_from_slice(&t[..s]);
            if let Some(x) = c.texts[k] {
                u[s] = x;
            }
            let rest = len - e;
            u[s + add..s + add + rest].copy_from_slice(&t[e..len]);
            t = u;
            len = s + add + rest;
        }
        let (want, m) = at_once(&c);
        assert_eq!(&t[..len], &want[..m]);
    }

    // No loop goes round more than `CAP` times (comparing the texts), so
    // `CAP + 1` is the unwinding. One harness for each number of edits; one
    // edit cannot overlap or be made out of order.
    macro_rules! harnesses {
        ($($n:literal: $refuse:ident, $at_once:ident;)*) => {$(
            #[kani::proof]
            #[kani::unwind(7)]
            #[kani::solver(cadical)]
            fn $refuse() {
                refuse_only_overlaps($n);
            }

            #[kani::proof]
            #[kani::unwind(7)]
            #[kani::solver(cadical)]
            fn $at_once() {
                as_if_at_once($n);
            }
        )*};
    }

    harnesses! {
        2: edits_refuse_only_overlaps_2, edits_as_if_at_once_2;
        3: edits_refuse_only_overlaps_3, edits_as_if_at_once_3;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;

    fn call(ed: &mut Editor, s: &str) -> Value {
        serde_json::from_str(&handle_line(ed, s).unwrap()).unwrap()
    }

    #[test]
    fn edit_with_versions() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("hello\nworld");
        let st = call(&mut ed, r#"{"id":1,"method":"state"}"#);
        let v = st["result"]["version"].as_u64().unwrap();
        let r = call(&mut ed, &format!(r#"{{"id":2,"method":"edit","params":{{"start":{{"line":0,"col":0}},"end":{{"line":0,"col":5}},"text":"HELLO","if_version":{v}}}}}"#));
        assert!(r.get("result").is_some(), "{r}");
        // Stale version is rejected.
        let r = call(&mut ed, &format!(r#"{{"id":3,"method":"insert","params":{{"at":{{"line":1,"col":0}},"text":"x","if_version":{v}}}}}"#));
        assert_eq!(r["error"]["code"], 409);
        assert_eq!(ed.buf().contents(), "HELLO\nworld\n");
        // One undo step per RPC edit.
        ed.feed_str("u");
        assert_eq!(ed.buf().contents(), "hello\nworld\n");
    }

    #[test]
    fn path_reaches_buffers_off_screen() {
        let dir = std::env::temp_dir().join(format!("kiri-rpc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("c.txt"));
        std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
        std::fs::write(&b, "b1\nb2\nb3\n").unwrap();
        let mut ed = Editor::new();
        ed.regs.no_clipboard = true;
        ed.run_ex("autocmd BufRead b.txt setlocal ts=2");
        ed.open(&a).unwrap();
        ed.feed_str("jl");
        let q = |m: &str, params: Value| json!({"id": 1, "method": m, "params": params}).to_string();
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();

        // Reading and writing another file leaves the screen alone: the
        // buffer on show, its cursor, its options.
        let r = call(&mut ed, &q("get_lines", json!({"path": path(&b), "start": 1, "end": 3})));
        assert_eq!(r["result"]["lines"], json!(["b2", "b3"]));
        let r = call(&mut ed, &q("set_lines", json!({"path": path(&b), "start": 0, "end": 0, "lines": ["b0"]})));
        assert_eq!((r["result"]["line_count"].as_u64(), r["result"]["modified"].as_bool()), (Some(4), Some(true)), "{r}");
        assert!(r["result"].get("mode").is_none(), "a call with a path answers about that buffer only");
        call(&mut ed, &q("edit", json!({"path": path(&b), "start": {"line": 1, "col": 0}, "end": {"line": 1, "col": 2}, "text": "B1"})));
        let r = call(&mut ed, &q("search", json!({"path": path(&b), "pattern": "b[23]"})));
        assert_eq!(r["result"]["matches"].as_array().unwrap().len(), 2);
        assert_eq!((ed.cur, ed.bufs.len(), ed.wins.len()), (0, 2, 1));
        assert_eq!((ed.buf().cursor, ed.buf().contents()), (Pos::new(1, 1), "one\ntwo\nthree\n".into()));
        assert_eq!((ed.buf().opt.tabstop, ed.bufs[1].opt.tabstop), (8, 2));
        assert_eq!(ed.bufs[1].contents(), "b0\nB1\nb2\nb3\n");
        // The undo steps belong to the buffer: `u` here does not take the
        // agent's edit back; in that buffer it does.
        ed.feed_str("xu");
        assert_eq!(ed.bufs[1].contents(), "b0\nB1\nb2\nb3\n");
        // A window on that buffer keeps its place when lines come in above.
        ed.feed_str(":sp<CR>:b 2<CR>G<C-w>p");
        call(&mut ed, &q("set_lines", json!({"path": path(&b), "start": 0, "end": 0, "lines": ["top"]})));
        ed.feed_str("<C-w>p");
        assert_eq!((ed.cur, ed.buf().cursor.line, ed.buf().line_string(4)), (1, 4, "b3".into()));
        ed.feed_str("u");
        assert_eq!(ed.buf().contents(), "b0\nB1\nb2\nb3\n");
        ed.feed_str("<C-w>p");
        // Saving by path writes that buffer; a new file can be made in the
        // background too.
        let r = call(&mut ed, &q("save", json!({"path": path(&b)})));
        assert_eq!(r["result"]["modified"], false, "{r}");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b0\nB1\nb2\nb3\n");
        let r = call(&mut ed, &q("open", json!({"path": path(&c), "background": true})));
        assert_eq!((r["result"]["buffer"].as_u64(), ed.cur), (Some(2), 0));
        call(&mut ed, &q("set_lines", json!({"path": path(&c), "start": 0, "end": 1, "lines": ["new"]})));
        call(&mut ed, &q("save", json!({"path": path(&c)})));
        assert_eq!(std::fs::read_to_string(&c).unwrap(), "new\n");
        // `as` is the old "save under another name".
        call(&mut ed, &q("save", json!({"as": path(&dir.join("copy.txt"))})));
        assert_eq!(std::fs::read_to_string(dir.join("copy.txt")).unwrap(), "one\ntwo\nthree\n");
        let r = call(&mut ed, &q("get_text", json!({"path": path(&dir.join("no/such/dir/x"))})));
        assert!(r.get("result").is_some(), "a file that does not exist yet is an empty buffer: {r}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file written outside since kiri read it (a formatter in the
    /// shell): the RPC's save is refused with 409, `:w` from the RPC fails,
    /// and neither asks at the person's screen (#231); `force` writes.
    #[cfg(feature = "gaslight")]
    #[test]
    fn save_over_a_file_changed_outside() {
        use crate::editor::Mode;
        let dir = std::env::temp_dir().join(format!("kiri-rpc-outside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "one\n").unwrap();
        std::fs::write(&b, "bee\n").unwrap();
        let q = |m: &str, params: Value| json!({"id": 1, "method": m, "params": params}).to_string();
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let mut ed = Editor::new();
        ed.has_screen = true;
        ed.open(&a).unwrap();
        call(&mut ed, &q("open", json!({"path": path(&b), "background": true})));
        call(&mut ed, &q("set_lines", json!({"start": 0, "end": 1, "lines": ["ONE"]})));
        call(&mut ed, &q("set_lines", json!({"path": path(&b), "start": 0, "end": 1, "lines": ["BEE"]})));
        std::fs::write(&a, "one, formatted\n").unwrap();
        std::fs::write(&b, "bee, formatted\n").unwrap();
        for f in [&a, &b] {
            let r = call(&mut ed, &q("save", json!({"path": path(f)})));
            assert_eq!(r["error"]["code"], 409, "{r}");
        }
        let r = call(&mut ed, &q("ex", json!({"cmd": "w"})));
        assert_eq!(r["error"]["code"], 400, "{r}");
        assert_eq!(ed.mode, Mode::Normal, "nobody is asked at the screen");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one, formatted\n");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "bee, formatted\n");
        for f in [&a, &b] {
            let r = call(&mut ed, &q("save", json!({"path": path(f), "force": true})));
            assert!(r.get("result").is_some(), "{r}");
        }
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "ONE\n");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "BEE\n");
        // The person's own `:w` still asks.
        std::fs::write(&a, "one, again outside\n").unwrap();
        ed.feed_str(":w<CR>");
        assert_ne!(ed.mode, Mode::Normal);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Files changed on disk while nobody is at the screen (`git switch`,
    /// #234): a request reads a buffer with no changes again (one undo
    /// step) and says so once; a buffer with changes is kept, and the
    /// answer says that too, with or without a screen.
    #[cfg(feature = "gaslight")]
    #[test]
    fn requests_look_at_the_disk() {
        use crate::editor::Mode;
        for screen in [false, true] {
            let dir = std::env::temp_dir().join(format!("kiri-rpc-look-{}-{screen}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
            std::fs::write(&a, "one\ntwo\n").unwrap();
            std::fs::write(&b, "bee\n").unwrap();
            let q = |m: &str, params: Value| json!({"id": 1, "method": m, "params": params}).to_string();
            let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
            let mut ed = Editor::new();
            ed.has_screen = screen;
            ed.open(&a).unwrap();
            call(&mut ed, &q("open", json!({"path": path(&b), "background": true})));
            call(&mut ed, &q("set_lines", json!({"path": path(&b), "start": 0, "end": 1, "lines": ["BEE"]})));
            let r = call(&mut ed, &q("get_text", json!({"path": path(&a)})));
            assert!(r.get("outside").is_none(), "nothing changed yet: {r}");
            std::fs::write(&a, "one\ntwo, on another branch\n").unwrap();
            std::fs::write(&b, "bee, on another branch\n").unwrap();
            let r = call(&mut ed, &q("get_text", json!({"path": path(&a)})));
            assert_eq!(r["result"]["text"], "one\ntwo, on another branch", "{r}");
            assert!(r["outside"][0].as_str().unwrap().contains("read again"), "{r}");
            let r = call(&mut ed, &q("get_text", json!({"path": path(&a)})));
            assert!(r.get("outside").is_none(), "said once: {r}");
            // One undo step: the person's `u` brings back what kiri held.
            ed.feed_str("u");
            assert_eq!(ed.buf().text.to_string(), "one\ntwo");
            ed.feed_str("<C-r>");
            // The buffer with changes is kept, the save refused, nobody asked.
            let r = call(&mut ed, &q("get_text", json!({"path": path(&b)})));
            assert_eq!(r["result"]["text"], "BEE", "{r}");
            assert!(r["outside"][0].as_str().unwrap().contains("not saved"), "{r}");
            let r = call(&mut ed, &q("save", json!({"path": path(&b)})));
            assert_eq!(r["error"]["code"], 409, "{r}");
            assert!(r.get("outside").is_none(), "said once: {r}");
            assert_eq!(ed.mode, Mode::Normal);
            assert_eq!(std::fs::read_to_string(&b).unwrap(), "bee, on another branch\n");
            // An edit through the RPC is on the text read again.
            std::fs::write(&a, "ONE\ntwo, on another branch\n").unwrap();
            let r = call(&mut ed, &q("edit", json!({"start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 3}, "text": "1", "expect": "one"})));
            assert_eq!(r["error"]["code"], 409, "what the caller expects is gone from the file: {r}");
            assert!(r["outside"][0].as_str().unwrap().contains("read again"), "{r}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn deep_fog() {
        let dir = std::env::temp_dir().join(format!("kiri-fog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("c.txt"));
        std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
        std::fs::write(&b, "bee\n").unwrap();
        std::fs::write(&c, "sea\n").unwrap();
        let mut ed = Editor::new();
        ed.regs.no_clipboard = true;
        ed.open(&a).unwrap();
        ed.open_background(&b).unwrap();
        let q = |m: &str, params: Value| json!({"id": 1, "method": m, "params": params}).to_string();
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        // Outside the fog: nothing to report, nothing marked.
        let r = call(&mut ed, &q("fog", json!({})));
        assert_eq!(r["result"], json!({"deepfog": false, "files": []}));
        call(&mut ed, &q("set_lines", json!({"start": 0, "end": 1, "lines": ["ONE"]})));
        assert!(ed.buf().fog.is_empty());
        // The fog comes; agents edit, also a file opened only now.
        let r = call(&mut ed, &q("fog", json!({"enter": true})));
        assert_eq!(r["result"]["deepfog"], true);
        assert_eq!(call(&mut ed, &q("state", json!({})))["result"]["deepfog"], true);
        call(&mut ed, &q("set_lines", json!({"start": 2, "end": 3, "lines": ["THREE", "four"]})));
        call(&mut ed, &q("edit", json!({"path": path(&b), "start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 3}, "text": "B", "expect": "bee"})));
        call(&mut ed, &q("set_lines", json!({"path": path(&c), "start": 1, "lines": ["more"]})));
        // An edit is still refused when its text changed: the fog changes
        // nothing about that.
        let r = call(&mut ed, &q("edit", json!({"path": path(&b), "start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 1}, "text": "x", "expect": "b"})));
        assert_eq!(r["error"]["code"], 409);
        // Someone types too: that is in the diff, but not in fog.
        ed.feed_str("ix<Esc>");
        assert_eq!(ed.buf().fog_spans(), vec![(2, 3)]);
        let r = call(&mut ed, &q("fog", json!({})));
        assert_eq!(r["result"]["files"], json!([
            {"path": path(&a), "added": 3, "removed": 2},
            {"path": path(&b), "added": 1, "removed": 1},
            {"path": path(&c), "added": 1, "removed": 0},
        ]));
        let r = call(&mut ed, &q("fog", json!({"path": path(&b)})));
        assert_eq!(r["result"]["diff"], format!("--- a/{0}\n+++ b/{0}\n@@ -1 +1 @@\n-bee\n+B\n", path(&b)));
        // Undo takes the fog marks back with the text (the typed x stays
        // undone: +4 -2 in all, below).
        ed.feed_str("uu");
        assert_eq!((ed.buf().contents(), ed.buf().fog_spans()), ("ONE\ntwo\nthree\n".into(), vec![]));
        ed.feed_str("<C-r>");
        assert_eq!(ed.buf().fog_spans(), vec![(2, 3)]);
        // It clears: the diff of every file, and the marks are gone.
        let r = call(&mut ed, &q("fog", json!({"clear": true})));
        let diff = r["result"]["diff"].as_str().unwrap();
        assert_eq!(r["result"]["deepfog"], false);
        assert!(diff.contains("-three\n+THREE\n+four\n") && diff.contains("-bee\n+B\n") && diff.contains(" sea\n+more\n"), "{diff}");
        assert!(!diff.contains("ONE") || diff.contains(" ONE"), "the change before the fog is not in it: {diff}");
        assert!(ed.bufs.iter().all(|b| b.fog_base.is_none() && b.fog.is_empty()));
        assert_eq!(ed.msg.as_ref().unwrap().0, "deep fog cleared: 3 file(s) changed, +4 -2");
        // Without a screen, nothing opens; `:set deepfog` is the same switch.
        assert_eq!((ed.tabs.len(), ed.bufs.len()), (1, 3));
        ed.run_ex("set deepfog");
        ed.run_ex("1d");
        ed.run_ex("set nodeepfog");
        assert_eq!(ed.msg.as_ref().unwrap().0, "deep fog cleared: 1 file(s) changed, +0 -1");
        // With a screen, the diff opens in a new tab page.
        ed.has_screen = true;
        ed.run_ex("set deepfog");
        call(&mut ed, &q("set_lines", json!({"start": 0, "end": 0, "lines": ["top"]})));
        ed.run_ex("set nodeepfog");
        assert_eq!((ed.tabs.len(), ed.buf().opt.filetype.as_str(), ed.buf().modified()), (2, "diff", false));
        assert!(ed.buf().contents().contains("+top\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edits_all_or_none() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("one two\nthree four\nfive");
        let q = |edits: Value| json!({"id": 1, "method": "edits", "params": {"edits": edits}}).to_string();
        let e = |l: usize, a: usize, z: usize, text: &str, expect: &str| json!({"start": {"line": l, "col": a}, "end": {"line": l, "col": z}, "text": text, "expect": expect});
        // In any order; positions are those before any of them is made.
        let r = call(&mut ed, &q(json!([e(0, 0, 3, "ONE!", "one"), e(2, 0, 4, "5", "five"), e(0, 4, 7, "2", "two"), e(1, 6, 6, "and ", "")])));
        assert!(r.get("result").is_some(), "{r}");
        assert_eq!(ed.buf().contents(), "ONE! 2\nthree and four\n5\n");
        // One undo step for all of them.
        ed.feed_str("u");
        assert_eq!(ed.buf().contents(), "one two\nthree four\nfive\n");
        // One that does not hold: none is made, and the answer says which.
        let r = call(&mut ed, &q(json!([e(0, 0, 3, "ONE", "one"), e(1, 0, 5, "x", "THREE")])));
        assert_eq!((r["error"]["code"].as_i64(), r["error"]["data"]["index"].as_u64(), &r["error"]["data"]["lines"]), (Some(409), Some(1), &json!(["three four"])));
        assert_eq!(ed.buf().contents(), "one two\nthree four\nfive\n");
        let r = call(&mut ed, &q(json!([e(0, 0, 5, "a", "one t"), e(0, 4, 7, "b", "two")])));
        assert_eq!(r["error"]["message"], "edits overlap");
        // An insertion inside a replacement overlaps it; one at its end
        // does not.
        let r = call(&mut ed, &q(json!([e(0, 0, 3, "a", "one"), e(0, 1, 1, "b", "")])));
        assert_eq!(r["error"]["message"], "edits overlap");
        let r = call(&mut ed, &q(json!([e(9, 0, 1, "a", "x")])));
        assert_eq!(r["error"]["code"], 409);
        assert!(call(&mut ed, &q(json!([]))).get("result").is_some());
        assert_eq!(ed.buf().contents(), "one two\nthree four\nfive\n");
    }

    #[test]
    fn edits_at_one_place() {
        // #156: an insertion and a replacement that start at one place. The
        // insertion came first and the replacement then took its text.
        let q = |edits: Value| json!({"id": 1, "method": "edits", "params": {"edits": edits}}).to_string();
        let e = |a: usize, z: usize, text: &str| json!({"start": {"line": 0, "col": a}, "end": {"line": 0, "col": z}, "text": text});
        for edits in [json!([e(0, 0, "A"), e(0, 1, "B")]), json!([e(0, 1, "B"), e(0, 0, "A")])] {
            let mut ed = Editor::new();
            ed.bufs[0] = Buffer::from_text("xy");
            assert!(call(&mut ed, &q(edits)).get("result").is_some());
            assert_eq!(ed.buf().contents(), "ABy\n");
        }
        // Insertions at one place in the order given, before a deletion
        // that starts there and after one that ends there.
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("xyz");
        assert!(call(&mut ed, &q(json!([e(1, 1, "B"), e(1, 2, ""), e(0, 1, ""), e(1, 1, "C")]))).get("result").is_some());
        assert_eq!(ed.buf().contents(), "BCz\n");
    }

    #[test]
    fn keys_ignore_the_users_mappings() {
        let mut ed = Editor::new();
        ed.regs.no_clipboard = true;
        ed.bufs[0] = Buffer::from_text("one two\nthree\nfour");
        ed.run_ex("nnoremap J dd");
        ed.run_ex("nnoremap Y x");
        ed.run_ex("nunmap gcc");
        ed.bufs[0].set_filetype("rust");
        let q = |keys: &str, remap: bool| json!({"id": 1, "method": "keys", "params": {"keys": keys, "remap": remap}}).to_string();
        // An agent's `J` joins, `Y` yanks to the end of the line and `gcc`
        // comments, as in an editor without a kirirc.
        call(&mut ed, &json!({"id": 1, "method": "keys", "params": {"keys": "JwYgcc"}}).to_string());
        assert_eq!((ed.buf().contents(), ed.regs.get('"').unwrap().text), ("// one two three\nfour\n".into(), "three".into()));
        // With `remap` they are the user's keys.
        call(&mut ed, &q("jJ", true));
        assert_eq!(ed.buf().contents(), "// one two three\n");
        // The user's own typing is not affected by what agents send: `Y`
        // is still their `x`.
        ed.feed_str("0Y");
        assert_eq!(ed.buf().contents(), "/ one two three\n");
    }

    #[test]
    fn expect_guards_the_range_only() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("a\nb\nc\nd");
        let q = |m: &str, params: Value| json!({"id": 1, "method": m, "params": params}).to_string();
        // Someone changes another line: the edit of line 1 still goes in.
        call(&mut ed, &q("set_lines", json!({"start": 3, "end": 4, "lines": ["D"]})));
        let r = call(&mut ed, &q("set_lines", json!({"start": 1, "end": 2, "lines": ["B", "B2"], "expect": ["b"]})));
        assert!(r.get("result").is_some(), "{r}");
        // The same range again with what it used to hold: a conflict, and
        // the answer says what is there now.
        let r = call(&mut ed, &q("set_lines", json!({"start": 1, "end": 2, "lines": ["x"], "expect": ["b"]})));
        assert_eq!(r["error"]["code"], 409);
        assert_eq!(r["error"]["data"], json!({"start": 1, "end": 2, "lines": ["B"], "line_count": 5, "version": ed.buf().version}));
        assert_eq!(ed.buf().contents(), "a\nB\nB2\nc\nD\n");
        // Several lines as one string; a range of characters.
        let r = call(&mut ed, &q("set_lines", json!({"start": 1, "end": 3, "lines": ["b"], "expect": "B\nB2"})));
        assert!(r.get("result").is_some(), "{r}");
        let edit = |text: &str, expect: &str| q("edit", json!({"start": {"line": 2, "col": 0}, "end": {"line": 2, "col": 1}, "text": text, "expect": expect}));
        assert!(call(&mut ed, &edit("C", "c")).get("result").is_some());
        let r = call(&mut ed, &edit("x", "c"));
        assert_eq!((r["error"]["code"].as_i64(), &r["error"]["data"]["lines"]), (Some(409), &json!(["C"])));
        // A range past the end: with `expect` the buffer has shrunk under
        // the caller (409); without, the request is wrong (400).
        let r = call(&mut ed, &q("set_lines", json!({"start": 7, "end": 8, "lines": ["x"], "expect": ["y"]})));
        assert_eq!((r["error"]["code"].as_i64(), r["error"]["data"]["line_count"].as_u64()), (Some(409), Some(4)));
        let r = call(&mut ed, &q("set_lines", json!({"start": 7, "end": 8, "lines": ["x"]})));
        assert_eq!(r["error"]["code"], 400);
        assert_eq!(ed.buf().contents(), "a\nb\nC\nD\n");
    }

    #[test]
    fn lines_api() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("a\nb\nc");
        call(&mut ed, r#"{"id":1,"method":"set_lines","params":{"start":1,"end":2,"lines":["B1","B2"]}}"#);
        assert_eq!(ed.buf().contents(), "a\nB1\nB2\nc\n");
        call(&mut ed, r#"{"id":2,"method":"set_lines","params":{"start":4,"lines":["d"]}}"#);
        assert_eq!(ed.buf().contents(), "a\nB1\nB2\nc\nd\n");
        call(&mut ed, r#"{"id":3,"method":"set_lines","params":{"start":0,"end":1,"lines":[]}}"#);
        assert_eq!(ed.buf().contents(), "B1\nB2\nc\nd\n");
        call(&mut ed, r#"{"id":4,"method":"set_lines","params":{"start":3,"end":4,"lines":[]}}"#);
        assert_eq!(ed.buf().contents(), "B1\nB2\nc\n");
        let r = call(&mut ed, r#"{"id":5,"method":"get_lines","params":{"start":1}}"#);
        assert_eq!(r["result"]["lines"], json!(["B2", "c"]));
        let r = call(&mut ed, r#"{"id":6,"method":"keys","params":{"keys":"ggdd"}}"#);
        assert_eq!(r["result"]["line_count"], 2);
        let r = call(&mut ed, r#"{"id":7,"method":"ex","params":{"cmd":"bogus"}}"#);
        assert!(r["error"]["message"].as_str().unwrap().starts_with("E492"));
    }

    #[test]
    fn rejects_out_of_range() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("ab\ncd");
        let r = call(&mut ed, r#"{"id":1,"method":"insert","params":{"at":{"line":2,"col":0},"text":"x"}}"#);
        assert_eq!(r["error"]["code"], 400);
        let r = call(&mut ed, r#"{"id":2,"method":"insert","params":{"at":{"line":1,"col":3},"text":"x"}}"#);
        assert_eq!(r["error"]["code"], 400);
        let r = call(&mut ed, r#"{"id":3,"method":"insert","params":{"at":{"line":1,"col":2},"text":"x"}}"#);
        assert!(r.get("result").is_some());
        assert_eq!(ed.buf().contents(), "ab\ncdx\n");
    }

    #[test]
    fn registers() {
        let mut ed = Editor::new();
        ed.regs.no_clipboard = true;
        ed.bufs[0] = Buffer::from_text("one two\nthree");
        ed.feed_str("yy\"aywwdw");
        let r = call(&mut ed, r#"{"id":1,"method":"registers"}"#)["result"].clone();
        assert_eq!(r["0"], json!({"text": "one two\n", "linewise": true, "blockwise": false}));
        assert_eq!(r["a"], json!({"text": "one ", "linewise": false, "blockwise": false}));
        assert_eq!(r["-"], json!({"text": "two", "linewise": false, "blockwise": false}));
        assert_eq!(r["\""], r["-"]);
        assert!(r.get("1").is_none());
    }

    /// `undo` / `redo` (#157): one step of a buffer's tree, the newest
    /// change first whoever made it. Off screen the screen stays; someone
    /// typing in the buffer has their step closed first; nothing left to
    /// take is no error.
    #[test]
    fn undo_and_redo() {
        let dir = std::env::temp_dir().join(format!("kiri-rpc-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "one\ntwo\n").unwrap();
        std::fs::write(&b, "b1\nb2\n").unwrap();
        let mut ed = Editor::new();
        ed.regs.no_clipboard = true;
        ed.open(&a).unwrap();
        let q = |m: &str, params: Value| json!({"id": 1, "method": m, "params": params}).to_string();
        let path = b.to_string_lossy().into_owned();
        // The person, then an agent: undone in time order.
        ed.feed_str("x");
        call(&mut ed, &q("edit", json!({"start": {"line": 1, "col": 0}, "end": {"line": 1, "col": 3}, "text": "TWO"})));
        let r = call(&mut ed, &q("undo", json!({})));
        assert_eq!((r["result"]["moved"].clone(), ed.buf().contents()), (json!(true), "ne\ntwo\n".into()));
        call(&mut ed, &q("undo", json!({})));
        assert_eq!(ed.buf().contents(), "one\ntwo\n");
        let r = call(&mut ed, &q("undo", json!({})));
        assert_eq!(r["result"]["moved"], false, "{r}");
        let r = call(&mut ed, &q("redo", json!({})));
        assert_eq!((r["result"]["moved"].clone(), ed.buf().contents()), (json!(true), "ne\ntwo\n".into()));
        let v = ed.buf().version;
        call(&mut ed, &q("edit", json!({"start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 0}, "text": "o"})));
        assert_eq!(call(&mut ed, &q("undo", json!({"if_version": v})))["error"]["code"], 409);
        call(&mut ed, &q("undo", json!({})));
        // A buffer off screen: the one on screen stays as it is.
        call(&mut ed, &q("set_lines", json!({"path": path, "start": 0, "end": 1, "lines": ["B1"]})));
        let r = call(&mut ed, &q("undo", json!({"path": path})));
        assert_eq!(r["result"]["moved"], true, "{r}");
        assert!(r["result"].get("mode").is_none(), "a call with a path answers about that buffer only");
        assert_eq!((ed.cur, ed.bufs[1].contents(), ed.buf().contents()), (0, "b1\nb2\n".into(), "ne\ntwo\n".into()));
        // Someone typing: what they typed so far is a step of its own, and
        // they go on typing.
        ed.feed_str("Ahey");
        call(&mut ed, &q("undo", json!({})));
        assert_eq!((ed.buf().contents(), ed.mode), ("ne\ntwo\n".into(), crate::editor::Mode::Insert));
        ed.feed_str("!<Esc>");
        assert!(ed.buf().contents().contains('!'));
        ed.feed_str("u");
        assert_eq!(ed.buf().contents(), "ne\ntwo\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn remote_edit_keeps_local_cursor() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("abc\ndef");
        ed.feed_str("jl");
        call(&mut ed, r#"{"id":1,"method":"insert","params":{"at":{"line":0,"col":0},"text":"x\n"}}"#);
        assert_eq!(ed.buf().cursor, Pos::new(2, 1));
    }

    #[test]
    fn remote_edit_keeps_other_windows_in_place() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("abc\ndef\nghi");
        ed.feed_str("jj<C-w>sgg");
        call(&mut ed, r#"{"id":1,"method":"insert","params":{"at":{"line":0,"col":0},"text":"x\ny\n"}}"#);
        // Active (top) window: its cursor stays on "abc", like before splitting.
        assert_eq!(ed.buf().cursor, Pos::new(2, 0));
        // The other window still sits on "ghi".
        let st = call(&mut ed, r#"{"id":2,"method":"state"}"#)["result"].clone();
        let other = st["windows"].as_array().unwrap().iter().find(|w| w["id"] != st["window"]).unwrap().clone();
        assert_eq!(other["cursor"], json!({"line": 4, "col": 0}));
        assert_eq!(st["windows"].as_array().unwrap().len(), 2);
    }
}
