//! Brain fog (#40): getting back into the work after a break. The change
//! list (`g;` `g,` `:changes`, as Neovim's), `:BrainFog` (where things
//! stand, in a split), and going back to where a file was left when it is
//! opened again ('brainfog', `<state dir>/brainfog.json`).

use std::ops::Range;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::buffer::{Buffer, Change, Pos};
use crate::editor::Editor;
use crate::undo::now;

/// Neovim keeps the newest 100 changes.
const MAX: usize = 100;
/// The files brainfog.json remembers (the ones left most recently).
const FILES: usize = 100;
/// Places listed by `:BrainFog`.
const PLACES: usize = 10;

/// A buffer's change list. The rules are Neovim's `changed_common`: a new
/// undo step may start an entry, unless it is on the line of the last one
/// and less than 'textwidth' (else 79) columns from it; any other change
/// moves the last entry to it. Entries follow lines added and deleted as
/// the jump list does.
#[derive(Clone, Debug, Default)]
pub struct ChangeList {
    /// Where the changes were, oldest first, and when (seconds).
    pub list: Vec<(Pos, u64)>,
    /// The entry `g;` / `g,` are at; `list.len()` after a change.
    pub idx: usize,
    /// An undo step ended since the last change (Vim's `b_u_synced`).
    synced: bool,
    /// The next change may start an entry (Vim's `b_new_change`).
    new_change: bool,
    /// The key being run has made its entry: the rest of what it changes
    /// moves it only up (Neovim reports `3>>` and `:s` at their first line).
    noted: bool,
    /// Where the last insertion without a line break ended. Typing on from
    /// there leaves the entry where the typing began: Neovim inserts keys
    /// typed ahead in one go.
    typed: Option<Pos>,
}

impl ChangeList {
    /// A change at `p`; `typed` is where the text inserted there ends, for
    /// an insertion without a line break. `cols`: how far along the line a
    /// change is still at the same place.
    pub fn note(&mut self, p: Pos, typed: Option<Pos>, cols: usize) {
        if std::mem::take(&mut self.synced) {
            self.new_change = true;
            self.noted = false;
            self.typed = None;
        }
        let on = typed.is_some() && self.typed == Some(p);
        self.typed = typed;
        let t = now();
        if self.noted || on {
            if let Some(e) = self.list.last_mut() {
                e.0 = if self.noted && p < e.0 { p } else { e.0 };
                e.1 = t;
            }
            return;
        }
        self.noted = true;
        if self.new_change || self.list.is_empty() {
            let add = self.list.last().is_none_or(|&(q, _)| q.line != p.line || q.col + cols < p.col || p.col + cols < q.col);
            if add {
                self.new_change = false;
                if self.list.len() == MAX {
                    self.list.remove(0);
                }
                self.list.push((p, t));
            }
        }
        if let Some(e) = self.list.last_mut() {
            *e = (p, t);
        }
        self.idx = self.list.len();
    }

    /// Undo or redo changed the text from line `l` on: the last entry goes
    /// there (Neovim does not start a new one for it).
    pub fn undone(&mut self, l: usize, cols: usize) {
        self.synced = false;
        self.typed = None;
        self.note(Pos::new(l, 0), None, cols);
        self.synced = true;
    }

    /// An undo step ended: the next change may start an entry.
    pub fn ended(&mut self) {
        self.synced = true;
    }

    /// A key is run: its first change makes (or moves) the entry.
    pub fn next_key(&mut self) {
        self.noted = false;
    }

    /// Move the entries along with change `c`.
    pub fn shift(&mut self, c: &Change) {
        for e in &mut self.list {
            e.0 = c.shift_mark(e.0, false).unwrap_or(e.0);
        }
    }
}

/// Where Neovim puts the entry of replacing chars `r` of `b` (`start` to
/// `end`) with `s`, and where an insertion without a line break ends. On
/// the start, except that a line break inserted at the end of a line
/// (`o`, `p`) or one taken away with what follows it (`J`, `dd` on the
/// last line) is on the next line: Neovim reports the line added or
/// deleted.
pub fn place(b: &Buffer, r: &Range<usize>, start: Pos, end: Pos, s: &str) -> (Pos, Option<Pos>) {
    let eol = start.col == b.line_len(start.line);
    if (eol && s.starts_with('\n')) || (eol && end.line > start.line && (start.col > 0 || end.col > 0)) {
        return (Pos::new(start.line + 1, 0), None);
    }
    let typed = (r.is_empty() && !s.contains('\n')).then(|| Pos::new(start.line, start.col + s.chars().count()));
    (start, typed)
}

/// How far along a line a change is at the same place in the change list:
/// 'textwidth', else 79 (Vim).
pub(crate) fn cols(b: &Buffer) -> usize {
    if b.opt.textwidth > 0 { b.opt.textwidth } else { 79 }
}

/// Where `:BrainFog`'s line goes with `<CR>`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Buf(usize, Pos),
    File(PathBuf),
}

#[derive(Default)]
pub struct BrainFog {
    /// The directory of brainfog.json. None: it is neither read nor written
    /// (`--clean`, `--embed`, `--headless`, tests that do not set one), as
    /// Neovim's ShaDa.
    pub dir: Option<PathBuf>,
    /// The `:BrainFog` buffer (its id) and where each of its lines goes.
    view: Option<(usize, Vec<Option<Place>>)>,
}

/// `g;` (`count` < 0) / `g,`: along the change list (Neovim's
/// `get_changelist`): too far stops at the end, unless already there.
pub(crate) fn step(ed: &mut Editor, count: isize) {
    if let Err(e) = go(ed.bufm(), count) {
        ed.error(e);
    }
}

fn go(b: &mut Buffer, count: isize) -> Result<(), &'static str> {
    let cl = &mut b.changelist;
    let (n, len) = (cl.idx as isize, cl.list.len() as isize);
    if len == 0 {
        return Err("E664: Changelist is empty");
    }
    cl.idx = if n + count < 0 {
        if n == 0 {
            return Err("E662: At start of changelist");
        }
        0
    } else if n + count >= len {
        if n == len - 1 {
            return Err("E663: At end of changelist");
        }
        len as usize - 1
    } else {
        (n + count) as usize
    };
    let p = cl.list[cl.idx].0;
    if p.line > b.last_line() {
        return Err("E19: Mark has invalid line number");
    }
    b.cursor = Pos::new(p.line, p.col.min(b.line_len(p.line).saturating_sub(1)));
    Ok(())
}

/// `:changes` and `:BrainFog`.
pub(crate) fn ex(ed: &mut Editor, name: &str) -> Option<Result<(), String>> {
    match name {
        "changes" => list_changes(ed),
        "BrainFog" => return Some(show(ed)),
        _ => return None,
    }
    Some(Ok(()))
}

/// `:changes`: the list, the entry `g;` is at marked with `>`.
fn list_changes(ed: &mut Editor) {
    let b = ed.buf();
    let cl = &b.changelist;
    let mut out = vec!["change line  col text".to_string()];
    for (i, (p, _)) in cl.list.iter().enumerate() {
        let text = if p.line > b.last_line() { "-invalid-".into() } else { b.line_string(p.line).trim_start().to_string() };
        out.push(format!("{} {:>3} {:>5} {:>4} {text}", if i == cl.idx { '>' } else { ' ' }, i.abs_diff(cl.idx), p.line + 1, p.col));
    }
    if cl.idx == cl.list.len() {
        out.push(">".into());
    }
    ed.info(out.join("\n") + "\nPress ENTER to continue");
}

/// "3 minutes ago".
fn ago(secs: u64) -> String {
    let (n, unit) = match secs {
        0..60 => return "a moment ago".into(),
        60..3600 => (secs / 60, "minute"),
        3600..86400 => (secs / 3600, "hour"),
        _ => (secs / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// A line of the text to show after a name, or nothing past the end.
fn text_at(b: &Buffer, l: usize) -> String {
    if l > b.last_line() { String::new() } else { b.line_string(l).trim().to_string() }
}

/// The lines with TODO or FIXME in buffer `b` that its oldest undo state
/// (the text as opened, in this session) did not have.
fn todos(b: &Buffer) -> Vec<usize> {
    if b.undo.is_empty() {
        return Vec::new();
    }
    let todo = |s: &str| s.contains("TODO") || s.contains("FIXME");
    let mut old: Vec<String> = b.undo.node(0).snap.text.lines().map(|l| l.to_string()).filter(|l| todo(l)).collect();
    let mut out = Vec::new();
    for (i, l) in b.text.lines().enumerate() {
        let l = l.to_string();
        let l = l.trim_end_matches('\n');
        if todo(l) {
            match old.iter().position(|o| o.trim_end_matches('\n') == l) {
                Some(k) => {
                    old.swap_remove(k);
                }
                None => out.push(i),
            }
        }
    }
    out
}

/// The files changed outside kiri and not taken in since (#39): one stat
/// each, through gaslight (none in a build without it).
fn outside(ed: &Editor) -> Vec<PathBuf> {
    #[cfg(feature = "gaslight")]
    let changed = crate::builtin::gaslight::changed_outside;
    #[cfg(not(feature = "gaslight"))]
    let changed = |_: &Buffer| false;
    ed.bufs.iter().filter(|b| changed(b)).filter_map(|b| b.path.clone()).collect()
}

/// `:BrainFog`: where things stand, in a split above; `<CR>` on a line
/// goes to what it names. A listing made before is replaced.
fn show(ed: &mut Editor) -> Result<(), String> {
    let mut lines: Vec<(String, Option<Place>)> = Vec::new();
    let mut waiting = 0;
    let shown = |b: &Buffer| b.scratch_name.is_none();
    // The last edited places, newest first, one per line.
    let mut edits: Vec<(u64, usize, Pos)> = ed.bufs.iter().filter(|b| shown(b)).flat_map(|b| b.changelist.list.iter().map(move |&(p, t)| (t, b.id, p))).collect();
    // Newest first; within one second, later in the list first.
    edits.reverse();
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    edits.dedup_by_key(|e| (e.1, e.2.line));
    let sect = |lines: &mut Vec<(String, Option<Place>)>, title: &str, items: Vec<(String, Option<Place>)>| {
        if !items.is_empty() {
            lines.push((title.to_string(), None));
            lines.extend(items.into_iter().map(|(s, p)| (format!("  {s}"), p)));
        }
    };
    let items = edits
        .iter()
        .filter_map(|&(_, id, p)| {
            let b = ed.bufs.iter().find(|b| b.id == id)?;
            (p.line <= b.last_line()).then(|| (format!("{}:{}  {}", b.display_name(), p.line + 1, text_at(b, p.line)), Some(Place::Buf(id, p))))
        })
        .take(PLACES)
        .collect();
    sect(&mut lines, "Last edits", items);
    let unsaved: Vec<_> = ed.bufs.iter().filter(|b| shown(b) && b.modified()).map(|b| (b.display_name(), Some(Place::Buf(b.id, b.cursor)))).collect();
    waiting += unsaved.len();
    sect(&mut lines, "Unsaved", unsaved);
    let todo: Vec<_> = ed.bufs.iter().filter(|b| shown(b)).flat_map(|b| todos(b).into_iter().map(move |l| (format!("{}:{}  {}", b.display_name(), l + 1, text_at(b, l)), Some(Place::Buf(b.id, Pos::new(l, b.first_non_blank(l))))))).collect();
    waiting += todo.len();
    sect(&mut lines, "TODO / FIXME added", todo);
    let out: Vec<_> = outside(ed).into_iter().map(|p| (p.display().to_string(), Some(Place::File(p)))).collect();
    waiting += out.len();
    sect(&mut lines, "Changed outside, not looked at", out);
    let mut misc = Vec::new();
    if let Some(s) = &ed.last_search {
        misc.push((format!("Last search  {}{s}", if ed.last_search_fwd { '/' } else { '?' }), None));
    }
    if let Some(c) = ed.cmd_hist.iter().rev().find(|c| !c.trim_start().starts_with("BrainFog")) {
        misc.push((format!("Last command  :{c}"), None));
    }
    if let Some((r, _)) = &ed.recording {
        waiting += 1;
        misc.push((format!("Recording  @{r}"), None));
    }
    if let Some(t) = ed.bufs.iter().filter(|b| shown(b)).filter_map(|b| b.changelist.list.last().map(|e| e.1)).max() {
        misc.push((format!("Last edit  {}", ago(now().saturating_sub(t))), None));
    }
    sect(&mut lines, "Where you were", misc);
    let head = match waiting {
        0 => ed.set.humor("The fog has lifted: nothing is waiting for you", "Nothing unfinished").to_string(),
        1 => ed.set.humor("1 thing is waiting for you behind the fog", "1 unfinished thing").to_string(),
        n => ed.set.humor(format!("{n} things are waiting for you behind the fog"), format!("{n} unfinished things")),
    };
    lines.insert(0, (head.clone(), None));
    // The listing made before goes, with its windows.
    if let Some(i) = ed.brainfog.view.take().and_then(|(id, _)| ed.bufs.iter().position(|b| b.id == id)) {
        ed.delete_buffer(i);
    }
    let text: Vec<&str> = lines.iter().map(|l| l.0.as_str()).collect();
    let mut b = Buffer::from_text(&text.join("\n"));
    b.scratch_name = Some("[brain fog]".into());
    let b = ed.adopt(b);
    let id = b.id;
    ed.bufs.push(b);
    ed.split_window(false, Some(ed.bufs.len() - 1), Some(lines.len().min(ed.text_height / 2).max(1)))?;
    ed.brainfog.view = Some((id, lines.into_iter().map(|l| l.1).collect()));
    ed.info(head);
    Ok(())
}

/// `<CR>` in the `:BrainFog` window: to the place on the cursor's line, in
/// the window used before (true if the key was taken).
pub(crate) fn enter(ed: &mut Editor) -> bool {
    let Some((id, places)) = &ed.brainfog.view else { return false };
    if *id != ed.buf().id {
        return false;
    }
    let Some(p) = places.get(ed.buf().cursor.line).cloned().flatten() else { return true };
    let me = ed.win;
    let ids = ed.layout.ids();
    let res = match ed.prev_win.filter(|w| *w != me && ids.contains(w)).or(ids.iter().copied().find(|&w| w != me)) {
        Some(w) => {
            ed.goto_win(w);
            Ok(())
        }
        None => ed.split_window(false, None, None),
    };
    let res = res.and_then(|()| match p {
        Place::File(path) => ed.open(&path),
        Place::Buf(id, pos) => {
            let i = ed.bufs.iter().position(|b| b.id == id).ok_or("E86: Buffer does not exist")?;
            if i != ed.cur {
                ed.switch_buffer(i);
            }
            let b = ed.bufm();
            let l = pos.line.min(b.last_line());
            b.cursor = Pos::new(l, pos.col.min(b.line_len(l).saturating_sub(1)));
            Ok(())
        }
    });
    if let Err(e) = res {
        ed.error(e);
    }
    true
}

fn file_key(p: &Path) -> String {
    std::fs::canonicalize(p).or_else(|_| std::path::absolute(p)).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().into_owned()
}

fn state_file(ed: &Editor) -> Option<PathBuf> {
    ed.set.brainfog.then(|| ed.brainfog.dir.as_ref().map(|d| d.join("brainfog.json"))).flatten()
}

fn read(f: &Path) -> Map<String, Value> {
    std::fs::read_to_string(f).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Buffers `idx` are closed (deleted, or kiri quits): note where their
/// cursors are and when they were last edited. One read and one write.
pub(crate) fn closed(ed: &Editor, idx: &[usize]) {
    let Some(f) = state_file(ed) else { return };
    let files: Vec<&Buffer> = idx.iter().map(|&i| &ed.bufs[i]).filter(|b| b.scratch_name.is_none() && b.path.is_some()).collect();
    if files.is_empty() {
        return;
    }
    let mut map = read(&f);
    let t = now();
    for b in files {
        let key = file_key(b.path.as_deref().expect("filtered"));
        let before = map.get(&key).and_then(|v| v.get(3)).and_then(Value::as_u64).unwrap_or(0);
        let edited = b.changelist.list.last().map_or(before, |e| e.1);
        map.insert(key, serde_json::json!([b.cursor.line + 1, b.cursor.col, t, edited]));
    }
    if map.len() > FILES {
        let mut left: Vec<u64> = map.values().map(|v| v.get(2).and_then(Value::as_u64).unwrap_or(0)).collect();
        left.sort_unstable_by(|a, b| b.cmp(a));
        let keep = left[FILES - 1];
        map.retain(|_, v| v.get(2).and_then(Value::as_u64).unwrap_or(0) >= keep);
    }
    let Some(dir) = f.parent() else { return };
    let tmp = f.with_extension(format!("tmp{}", std::process::id()));
    let ok = std::fs::create_dir_all(dir).is_ok() && std::fs::write(&tmp, Value::Object(map).to_string()).is_ok() && std::fs::rename(&tmp, &f).is_ok();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Every buffer is closed: kiri quits.
pub fn quit(ed: &mut Editor) {
    ed.save_view();
    let all: Vec<usize> = (0..ed.bufs.len()).collect();
    closed(ed, &all);
}

/// The current buffer's file was just opened: back to where it was left,
/// saying when that was.
pub(crate) fn opened(ed: &mut Editor) {
    let Some(f) = state_file(ed) else { return };
    let Some(path) = ed.buf().path.clone() else { return };
    let map = read(&f);
    let Some(v) = map.get(&file_key(&path)).and_then(Value::as_array) else { return };
    let n = |i: usize| v.get(i).and_then(Value::as_u64).unwrap_or(0) as usize;
    let (line, col, left, edited) = (n(0).saturating_sub(1), n(1), n(2) as u64, n(3) as u64);
    let h = ed.text_height;
    let b = ed.bufm();
    let l = line.min(b.last_line());
    b.cursor = Pos::new(l, col.min(b.line_len(l).saturating_sub(1)));
    b.top = l.saturating_sub(h / 2);
    ed.scroll_to_cursor();
    let t = now();
    let when = ago(t.saturating_sub(left));
    let mut note = ed.set.humor(format!("you were here {when}"), format!("back to line {}, left {when}", l + 1));
    if edited > 0 {
        note.push_str(&format!(" (last edit {})", ago(t.saturating_sub(edited))));
    }
    let msg = match ed.msg.take() {
        Some((m, false)) if !m.is_empty() => format!("{m}; {note}"),
        _ => note,
    };
    ed.info(msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(e: &mut Editor) -> String {
        e.exec_ex("changes").unwrap();
        e.msg.take().unwrap().0
    }

    fn at(e: &Editor) -> (usize, usize) {
        (e.buf().cursor.line + 1, e.buf().cursor.col)
    }

    /// The lists Neovim 0.12 shows for the same keys.
    #[test]
    fn change_list() {
        let mut e = Editor::new();
        e.bufs[0] = Buffer::from_text("one\ntwo\nthree\nfour\nfive\nsix\n");
        e.feed_str("xjjddGoabc<Esc>ggJ");
        assert_eq!(changes(&mut e), "change line  col text\n    4     1    0 ne two\n    3     2    0 four\n    2     5    0 abc\n    1     2    0 four\n>\nPress ENTER to continue");
        e.feed_str("u");
        assert_eq!(changes(&mut e), "change line  col text\n    4     1    0 ne\n    3     3    0 four\n    2     6    0 abc\n    1     1    0 ne\n>\nPress ENTER to continue");
        e.feed_str("Gdd");
        assert!(changes(&mut e).ends_with("    1     6    0 -invalid-\n>\nPress ENTER to continue"));
        // `g;` to the entry past the end, then on.
        e.feed_str("gg");
        assert_eq!(e.exec_ex("normal! g;"), Ok(()));
        assert_eq!(e.msg.take().map(|m| m.0), Some("E19: Mark has invalid line number".into()));
        e.feed_str("g;");
        assert_eq!(at(&e), (1, 0));
        e.feed_str("3g;");
        assert_eq!(at(&e), (1, 0));
        e.feed_str("g;");
        assert_eq!(e.msg.take().map(|m| m.0), Some("E662: At start of changelist".into()));
        e.feed_str("9g,");
        assert_eq!(e.buf().changelist.idx, 4);
        e.feed_str("g,");
        assert_eq!(e.msg.take().map(|m| m.0), Some("E663: At end of changelist".into()));
    }

    /// Changes on one line are one entry while they stay within 79 columns
    /// of it; `g;` goes back through them.
    #[test]
    fn same_line() {
        let mut e = Editor::new();
        e.bufs[0] = Buffer::from_text(&"a".repeat(200));
        e.feed_str("g;");
        assert_eq!(e.msg.take().map(|m| m.0), Some("E664: Changelist is empty".into()));
        e.feed_str("x49lx31lx$x0x");
        let cols: Vec<usize> = e.buf().changelist.list.iter().map(|c| c.0.col).collect();
        assert_eq!(cols, [80, 196, 0]);
        e.feed_str("g;g;");
        assert_eq!(at(&e), (1, 194));
        e.feed_str("5g;");
        assert_eq!(at(&e), (1, 80));
        // At most 100: the oldest go.
        let mut cl = ChangeList::default();
        for l in 0..150 {
            cl.ended();
            cl.note(Pos::new(l, 0), None, 79);
        }
        assert_eq!((cl.list.len(), cl.list[0].0.line, cl.idx), (100, 50, 100));
    }

    #[test]
    fn listing_and_enter() {
        let dir = std::env::temp_dir().join(format!("kiri-brainfog-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.txt");
        std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
        let mut e = Editor::new();
        e.open(&a).unwrap();
        e.feed_str("2GA // TODO later<Esc>/thr<CR>:s/e/E/<CR>qq");
        e.exec_ex("BrainFog").unwrap();
        assert_eq!(e.msg.clone().unwrap().0, "3 things are waiting for you behind the fog");
        let text = e.buf().contents();
        let a = a.display();
        assert_eq!(text, format!("3 things are waiting for you behind the fog\nLast edits\n  {a}:3  thrEe\n  {a}:2  two // TODO later\nUnsaved\n  {a}\nTODO / FIXME added\n  {a}:2  two // TODO later\nWhere you were\n  Last search  /e\n  Last command  :s/e/E/\n  Recording  @q\n  Last edit  a moment ago\n"));
        // `<CR>` on the second edit: to it, in the window of the file.
        e.feed_str("q");
        e.feed_str("4G<CR>");
        assert_eq!((e.buf().display_name(), at(&e)), (a.to_string(), (2, 3)));
        e.set.humor = false;
        e.exec_ex("w").unwrap();
        e.exec_ex("BrainFog").unwrap();
        assert_eq!(e.msg.clone().unwrap().0, "1 unfinished thing");
        assert_eq!(e.wins.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Closing a file notes where it was; opening it again goes there.
    #[test]
    fn back_where_you_were() {
        let dir = std::env::temp_dir().join(format!("kiri-brainfog-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.txt");
        std::fs::write(&a, "one\ntwo\nthree\nfour\n").unwrap();
        let mut e = Editor::new();
        e.brainfog.dir = Some(dir.clone());
        e.open(&a).unwrap();
        e.feed_str("3Glx");
        e.delete_buffer(0);
        let saved = std::fs::read_to_string(dir.join("brainfog.json")).unwrap();
        assert!(saved.contains("[3,1,"), "{saved}");
        e.open(&a).unwrap();
        assert_eq!(at(&e), (3, 1));
        assert!(e.msg.clone().unwrap().0.ends_with("; you were here a moment ago (last edit a moment ago)"));
        // Off: neither read nor written.
        e.set.brainfog = false;
        e.feed_str("gg");
        quit(&mut e);
        e.delete_buffer(0);
        e.open(&a).unwrap();
        assert_eq!(at(&e), (1, 0));
        // Without a directory (`--clean`, `--embed`, `--headless`) neither.
        let mut e = Editor::new();
        e.open(&a).unwrap();
        assert_eq!(at(&e), (1, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
