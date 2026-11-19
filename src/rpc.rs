//! JSON-lines RPC so external programs (AI agents, a collaboration hub, test
//! harnesses) can drive and observe the editor.
//!
//! Request:  `{"id": 1, "method": "edit", "params": {...}}`
//! Response: `{"id": 1, "result": {...}}` or `{"id": 1, "error": {"code": .., "message": ".."}}`
//! Notification (to subscribers): `{"method": "changed", "params": <state>}`
//!
//! Positions are 0-based `{line, col}` with `col` counted in Unicode scalar
//! values. Every mutating call is one undo step and may carry `if_version`
//! for optimistic concurrency: the call fails with code 409 if the buffer
//! changed since the caller last looked.

use serde_json::{json, Value};

use crate::buffer::Pos;
use crate::editor::Editor;
use crate::key::Key;
use crate::search;

pub const METHODS: &[&str] = &[
    "state", "keys", "ex", "get_lines", "get_text", "set_lines", "edit", "insert", "search", "open", "save", "set_cursor", "registers", "subscribe", "quit",
];

struct RpcError(i64, String);

impl From<String> for RpcError {
    fn from(s: String) -> Self {
        RpcError(400, s)
    }
}

impl From<&str> for RpcError {
    fn from(s: &str) -> Self {
        RpcError(400, s.to_string())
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
        "version": b.version,
        "modified": b.modified(),
        "filetype": b.opt.filetype,
        // The state in the undo tree (`:undo N` goes to one) and the newest.
        "undo": {"seq": seq, "last": last},
        "line_count": b.line_count(),
        "cursor": {"line": b.cursor.line, "col": b.cursor.col},
        "message": ed.msg.as_ref().map(|(m, err)| json!({"text": m, "error": err})),
        "pending": ed.pending_display(),
        "buffers": ed.bufs.iter().map(|b| json!({
            "path": b.path.as_ref().map(|p| p.display().to_string()),
            "modified": b.modified(),
            "version": b.version,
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
    let p = v.get(name).ok_or_else(|| RpcError(400, format!("missing param: {name}")))?;
    let line = p.get("line").and_then(Value::as_u64).ok_or("position needs integer line")?;
    let col = p.get("col").and_then(Value::as_u64).unwrap_or(0);
    Ok(Pos::new(line as usize, col as usize))
}

fn str_param<'a>(v: &'a Value, name: &str) -> Result<&'a str, RpcError> {
    v.get(name).and_then(Value::as_str).ok_or_else(|| RpcError(400, format!("missing string param: {name}")))
}

fn check_version(ed: &Editor, params: &Value) -> Result<(), RpcError> {
    if let Some(v) = params.get("if_version").and_then(Value::as_u64) {
        let cur = ed.buf().version;
        if v != cur {
            return Err(RpcError(409, format!("version conflict: buffer is at {cur}, caller expected {v}")));
        }
    }
    Ok(())
}

/// Replace chars `[s, e)` as one undo step, shifting the local cursor so a
/// human typing elsewhere is not disturbed (other windows on the buffer
/// follow through `Buffer::changes`).
fn apply_edit(ed: &mut Editor, s: usize, e: usize, text: &str, all_lines_deleted: bool) {
    let text = text.replace("\r\n", "\n");
    ed.external_edit(|b| {
        let cur = b.pos_to_idx(b.cursor);
        b.replace(s..e, &text);
        if all_lines_deleted {
            b.empty = true;
        }
        let added = text.chars().count();
        let new_cur = if cur >= e {
            cur - (e - s) + added
        } else if cur > s {
            s
        } else {
            cur
        };
        b.cursor = b.idx_to_pos(new_cur);
    });
}

fn dispatch(ed: &mut Editor, method: &str, p: &Value) -> R {
    match method {
        "state" => Ok(state(ed)),
        // The subscription itself is made by the socket server (`server.rs`).
        "subscribe" => Ok(state(ed)),
        "keys" => {
            ed.feed(&Key::parse_seq(str_param(p, "keys")?));
            Ok(state(ed))
        }
        "ex" => {
            ed.msg = None;
            ed.run_ex(str_param(p, "cmd")?);
            match &ed.msg {
                Some((m, true)) => Err(RpcError(400, m.clone())),
                _ => Ok(state(ed)),
            }
        }
        "get_lines" => {
            let b = ed.buf();
            let n = b.line_count();
            let s = p.get("start").and_then(Value::as_u64).map_or(0, |v| v as usize).min(n);
            let e = p.get("end").and_then(Value::as_u64).map_or(n, |v| v as usize).clamp(s, n);
            let lines: Vec<String> = (s..e).map(|l| b.line_string(l)).collect();
            Ok(json!({"start": s, "lines": lines, "version": b.version}))
        }
        "get_text" => {
            let b = ed.buf();
            Ok(json!({"text": b.text.to_string(), "version": b.version}))
        }
        "set_lines" => {
            check_version(ed, p)?;
            let b = ed.buf();
            let n = b.line_count();
            let s = p.get("start").and_then(Value::as_u64).ok_or("missing start")? as usize;
            let e = p.get("end").and_then(Value::as_u64).map_or(s, |v| v as usize);
            if s > n || e > n || s > e {
                return Err(RpcError(400, format!("line range {s}..{e} out of bounds (line_count {n})")));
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
                    return Ok(state(ed));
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
            apply_edit(ed, cs, ce, &text, all);
            Ok(state(ed))
        }
        "edit" | "insert" => {
            check_version(ed, p)?;
            let b = ed.buf();
            let start = pos(p, if method == "insert" { "at" } else { "start" })?;
            let end = if method == "insert" { start } else { pos(p, "end")? };
            for q in [start, end] {
                // Never clamp silently: an agent with a stale view must find out.
                if q.line > b.last_line() || q.col > b.line_len(q.line) {
                    return Err(RpcError(
                        400,
                        format!("position {}:{} out of range (line_count {}); use set_lines to append", q.line, q.col, b.line_count()),
                    ));
                }
            }
            let (s, e) = (b.pos_to_idx(start), b.pos_to_idx(end));
            if e < s {
                return Err("end before start".into());
            }
            let text = str_param(p, "text")?.to_string();
            apply_edit(ed, s, e, &text, false);
            Ok(state(ed))
        }
        "search" => {
            let pat = str_param(p, "pattern")?;
            let re = ed.regex_for(pat)?;
            let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(1000) as usize;
            let b = ed.buf();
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
            ed.open(std::path::Path::new(str_param(p, "path")?))?;
            Ok(state(ed))
        }
        "save" => {
            let cmd = match p.get("path").and_then(Value::as_str) {
                Some(path) => format!("w! {path}"),
                None => "w".to_string(),
            };
            dispatch(ed, "ex", &json!({"cmd": cmd}))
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
        _ => Err(RpcError(404, format!("unknown method: {method} (available: {})", METHODS.join(", ")))),
    }
}

/// Handle one request line. Returns the response line (None for notifications
/// sent without an id).
pub fn handle_line(ed: &mut Editor, line: &str) -> Option<String> {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(json!({"id": null, "error": {"code": 400, "message": format!("parse error: {e}")}}).to_string()),
    };
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(json!({}));
    let res = dispatch(ed, method, &params);
    let id = id?;
    Some(
        match res {
            Ok(v) => json!({"id": id, "result": v}),
            Err(RpcError(code, message)) => json!({"id": id, "error": {"code": code, "message": message}}),
        }
        .to_string(),
    )
}

pub fn notification(ed: &Editor) -> String {
    json!({"method": "changed", "params": state(ed)}).to_string()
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
