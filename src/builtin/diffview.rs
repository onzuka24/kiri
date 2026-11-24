//! Diff mode (#15): windows with the window option 'diff' show their
//! buffers against each other, as Vim's diff mode does. The lines are
//! compared with `diff.rs`; a change of `n` lines against `m` is cut, as
//! Neovim's 'diffopt' linematch does in the usual case, into `min(n, m)`
//! changed lines side by side and the rest added on the longer side. The
//! shorter side gets filler rows there, so that the windows stay aligned and
//! scroll together ('scrollbind'). `:Gdiffsplit` (`git.rs`) and, later, the
//! proposed edits of Claude Code (#17) open the view with `open`.
//!
//! Only the first two buffers in diff mode in the tab page are compared.
//! Nothing is computed until a window is in diff mode; the alignment is kept
//! until one of the two buffers changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use crate::buffer::{Buffer, Pos};
use crate::diff;
use crate::editor::Editor;
use crate::wrap;

/// A run of lines that differ: `count[s]` lines from `start[s]` on side `s`
/// (0: the first buffer, 1: the second). One side has no lines (added on
/// the other), or both have the same number (changed, line by line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub start: [usize; 2],
    pub count: [usize; 2],
}

impl Block {
    fn end(&self, s: usize) -> usize {
        self.start[s] + self.count[s]
    }

    /// Filler rows of side `s`: above its line `end(s)`.
    fn fill(&self, s: usize) -> usize {
        self.count[1 - s].saturating_sub(self.count[s])
    }
}

/// How the lines of two buffers line up.
#[derive(Debug, Default)]
pub struct Align {
    pub blocks: Vec<Block>,
    lines: [usize; 2],
}

/// What a line of a diff window is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The other side has nothing here (DiffAdd).
    Added,
    /// Changed: the other side's line at the same place (DiffChange).
    Changed(usize),
}

impl Align {
    pub fn new<S: AsRef<str>>(a: &[S], b: &[S]) -> Align {
        let mut blocks = Vec::new();
        for c in diff::diff(a, b) {
            let (na, nb) = (c.a1 - c.a0, c.b1 - c.b0);
            let m = na.min(nb);
            if m > 0 {
                blocks.push(Block { start: [c.a0, c.b0], count: [m, m] });
            }
            if na != nb {
                blocks.push(Block { start: [c.a0 + m, c.b0 + m], count: [na - m, nb - m] });
            }
        }
        Align { blocks, lines: [a.len(), b.len()] }
    }

    /// Filler rows above line `l` of side `s` (`l` may be the line count:
    /// the rows after the last line).
    pub fn fill_above(&self, s: usize, l: usize) -> usize {
        let i = self.blocks.partition_point(|b| b.end(s) < l);
        self.blocks[i..].iter().take_while(|b| b.end(s) == l).map(|b| b.fill(s)).sum()
    }

    /// Whether line `l` of side `s` differs from the other side, and how.
    pub fn kind(&self, s: usize, l: usize) -> Option<Kind> {
        let b = self.blocks.get(self.blocks.partition_point(|b| b.end(s) <= l))?;
        if b.start[s] > l {
            return None;
        }
        Some(if b.count[1 - s] == 0 { Kind::Added } else { Kind::Changed(b.start[1 - s] + l - b.start[s]) })
    }

    /// The row of line `l` of side `s` when both sides are drawn aligned,
    /// filler rows included.
    pub fn to_row(&self, s: usize, l: usize) -> usize {
        l + self.blocks.iter().take_while(|b| b.end(s) <= l).map(|b| b.fill(s)).sum::<usize>()
    }

    /// What side `s` shows at row `r`: its line there or below, and how
    /// many filler rows are shown above that line from row `r` on.
    pub fn from_row(&self, s: usize, r: usize) -> (usize, usize) {
        let mut extra = 0;
        for b in self.blocks.iter().filter(|b| b.fill(s) > 0) {
            let first = b.end(s) + extra;
            if r < first {
                return (r - extra, 0);
            }
            if r < first + b.fill(s) {
                return (b.end(s), first + b.fill(s) - r);
            }
            extra += b.fill(s);
        }
        (r - extra, 0)
    }

    /// The block `:diffget` / `:diffput` without a range take from side
    /// `s` at line `l`: the one at the line or just above it (Vim). A block
    /// at the line wins over one that ends above it.
    fn block_at(&self, s: usize, l: usize) -> Option<Block> {
        let mut found = self.blocks.iter().rfind(|b| b.start[s] <= l && l <= b.end(s)).copied();
        // On the last line, with no difference there or above, the lines
        // after it (Vim).
        if found.is_none() && l + 1 >= self.lines[s] {
            found = self.blocks.iter().find(|b| b.start[s] == self.lines[s]).copied();
        }
        found
    }
}

/// The changed characters of two lines that are side by side (DiffText):
/// the ranges of chars of `a` and of `b`.
pub fn inline(a: &str, b: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let chars = |s: &str| -> Vec<char> { s.chars().collect() };
    let (ca, cb) = (chars(a), chars(b));
    let (sa, sb): (Vec<String>, Vec<String>) = (ca.iter().map(char::to_string).collect(), cb.iter().map(char::to_string).collect());
    let mut out = (Vec::new(), Vec::new());
    for c in diff::diff_limited(&sa, &sb, 200) {
        if c.a1 > c.a0 {
            out.0.push(c.a0..c.a1);
        }
        if c.b1 > c.b0 {
            out.1.push(c.b0..c.b1);
        }
    }
    out
}

/// The two buffers an alignment was made from: id and version of each.
type Made = [(usize, u64); 2];

/// The state of diff mode, kept by the editor ('diff' itself is a window
/// option, `WinOpts::diff`).
#[derive(Default)]
pub struct Diff {
    /// The windows of the tab page in diff mode when last looked at (to
    /// see one close).
    seen: Vec<usize>,
    /// Filler rows shown above the top line of a window, with the top line
    /// they were for.
    topfill: HashMap<usize, (usize, usize)>,
    /// The command was `do` / `dp`: 'cursorbind' leaves the other window's
    /// cursor where the edit moved it (Neovim updates the diff after the
    /// command, so it finds the same line).
    pub(crate) skip_bind: bool,
    /// The alignment, for the buffers (id, version) it was made from.
    cache: RefCell<Option<(Made, Arc<Align>)>>,
}

/// Whether window `win` of the tab page has 'diff'.
pub fn is_on(ed: &Editor, win: usize) -> bool {
    ed.wins.iter().any(|w| w.id == win && w.opt.diff)
}

/// Set or reset 'diff' of window `win` of the tab page, and 'scrollbind'
/// with it (`:diffthis`, `:diffoff`).
pub fn set(ed: &mut Editor, win: usize, on: bool) {
    let top = ed.win_state(win).1.top;
    let i = ed.win_idx(win);
    let w = &mut ed.wins[i];
    (w.opt.diff, w.opt.scrollbind, w.opt.cursorbind, w.scb_pos) = (on, on, on, top as isize);
    ed.diff.topfill.remove(&win);
}

/// What a diff window shows: the alignment, its side, the other buffer
/// (an index into `Editor::bufs`), and the filler rows above its top line.
pub struct Shown {
    pub align: Arc<Align>,
    pub side: usize,
    pub other: usize,
    pub topfill: usize,
}

impl Shown {
    /// Rows from the window's first row to line `l` (its own row not
    /// counted), with `rows(l)` the rows a line takes.
    fn rows_to(&self, top: usize, l: usize, rows: impl Fn(usize) -> usize) -> usize {
        self.topfill + (top..l).map(|k| rows(k) + self.align.fill_above(self.side, k + 1)).sum::<usize>()
    }
}

/// The lines of a buffer, none when it is empty.
fn lines(b: &Buffer) -> Vec<std::borrow::Cow<'_, str>> {
    if b.empty {
        return Vec::new();
    }
    (0..b.line_count()).map(|l| b.line_cow(l)).collect()
}

/// The two buffers compared in the current tab page: those of the first
/// two windows with 'diff' that show different buffers.
fn pair(ed: &Editor) -> Option<[usize; 2]> {
    let mut found: Vec<usize> = Vec::new();
    for id in ed.layout.ids().into_iter().filter(|&id| is_on(ed, id)) {
        let bi = ed.win_state(id).0;
        if !found.contains(&bi) {
            found.push(bi);
            if found.len() == 2 {
                return Some([found[0], found[1]]);
            }
        }
    }
    None
}

fn align(ed: &Editor, p: [usize; 2]) -> Arc<Align> {
    let key = p.map(|i| (ed.bufs[i].id, ed.bufs[i].version));
    let mut cache = ed.diff.cache.borrow_mut();
    if let Some((k, a)) = cache.as_ref() {
        if *k == key {
            return a.clone();
        }
    }
    let a = Arc::new(Align::new(&lines(&ed.bufs[p[0]]), &lines(&ed.bufs[p[1]])));
    *cache = Some((key, a.clone()));
    a
}

/// What window `win` shows in diff mode, if it is in it (and has another
/// buffer to be compared with).
pub fn shown(ed: &Editor, win: usize) -> Option<Shown> {
    if !is_on(ed, win) {
        return None;
    }
    let p = pair(ed)?;
    let (bi, view) = ed.win_state(win);
    let side = p.iter().position(|&i| i == bi)?;
    let align = align(ed, p);
    let full = align.fill_above(side, view.top);
    let topfill = match ed.diff.topfill.get(&win) {
        Some(&(t, f)) if t == view.top => f.min(full),
        _ => full,
    };
    Some(Shown { align, side, other: p[1 - side], topfill })
}

/// Filler rows between the top of window `win` and its line `l` (for the
/// cursor's place on the screen).
pub fn fill_rows(ed: &Editor, win: usize, top: usize, l: usize) -> usize {
    match shown(ed, win) {
        Some(d) if l >= top => d.topfill + (top + 1..=l).map(|k| d.align.fill_above(d.side, k)).sum::<usize>(),
        _ => 0,
    }
}

/// The line of window `to` across from line `l` of the active window
/// ('cursorbind'): in diff mode the line there through the diff (Vim's
/// `diff_get_corresponding_line`), else the same line.
pub fn corresponding(ed: &Editor, to: usize, l: usize) -> usize {
    let (Some(d), Some(o)) = (shown(ed, ed.win), shown(ed, to)) else { return l };
    let (s, t) = (d.side, o.side);
    if s == t {
        return l;
    }
    let tc = ed.win_state(to).1.cursor.line;
    let mut base = 0isize;
    for b in &d.align.blocks {
        if b.start[s] > l {
            break;
        }
        if b.end(s) > l {
            return b.start[t] + (l - b.start[s]).min(b.count[t]);
        }
        // Just under lines only the other side has, a cursor among them
        // there stays.
        if b.start[s] == l && b.count[s] == 0 && b.start[t] <= tc && tc < b.end(t) {
            return tc;
        }
        base = b.end(s) as isize - b.end(t) as isize;
    }
    (l as isize - base).max(0) as usize
}

/// The rows line `l` of `b` takes in a window `tw` cells wide.
fn line_rows(ed: &Editor, b: &Buffer, l: usize, tw: usize) -> usize {
    if ed.set.wrap {
        wrap::rows(b, l, tw.max(2), b.opt.tabstop)
    } else {
        1
    }
}

/// After the active window scrolled: keep its cursor in view with the
/// filler rows counted, and scroll the other diff windows of the tab page
/// along when both have 'scrollbind' (Vim's `diff_set_topline`).
pub fn scrolled(ed: &mut Editor) {
    if ed.diff.seen.is_empty() && !ed.wins.iter().any(|w| w.opt.diff) {
        return;
    }
    forget_closed(ed);
    let win = ed.win;
    let Some(d) = shown(ed, win) else { return };
    // The active window: hide filler rows, then lines, from the top while
    // the cursor (and 'scrolloff' lines under it) does not fit.
    let h = ed.text_height.max(1);
    let tw = ed.width.saturating_sub(ed.gutter_width());
    let so = ed.set.scrolloff.min((h - 1) / 2);
    let b = ed.buf();
    let cur = b.cursor.line;
    let (mut top, mut fill) = (b.top.min(cur), d.topfill);
    let below = so.min(b.last_line() - cur);
    let rows = |l: usize| line_rows(ed, b, l, tw);
    loop {
        let s = Shown { topfill: fill, align: d.align.clone(), ..d };
        if s.rows_to(top, cur, rows) + rows(cur) + below <= h || (top >= cur && fill == 0) {
            break;
        }
        if fill > 0 {
            fill -= 1;
        } else {
            top += 1;
            fill = d.align.fill_above(d.side, top);
        }
    }
    if top != ed.buf().top {
        ed.bufm().top = top;
        ed.bufm().skip = 0;
    }
    ed.diff.topfill.insert(win, (top, fill));
    // The others: the same row at the top.
    let row = d.align.to_row(d.side, top) - fill;
    let bound = |ed: &Editor, id: usize| ed.wins[ed.win_idx(id)].opt.scrollbind;
    if !bound(ed, win) {
        return;
    }
    let others: Vec<_> = ed.rects().into_iter().filter(|&(id, _)| id != win && is_on(ed, id) && bound(ed, id)).collect();
    for (id, r) in others {
        let Some(o) = shown(ed, id) else { continue };
        let i = ed.win_idx(id);
        let (v, t, f) = {
            let b = &ed.bufs[ed.wins[i].buf];
            let (mut t, mut f) = if o.side == d.side { (top, fill) } else { o.align.from_row(o.side, row) };
            if t > b.last_line() {
                (t, f) = (b.last_line(), 0);
            }
            let mut v = ed.wins[i].view;
            v.top = t;
            v.skip = 0;
            // Its cursor stays in what it shows.
            let tw = r.text_w().saturating_sub(crate::window::gutter_width(b, &ed.set, ed.wins[i].fold_width()));
            let rows = |l: usize| line_rows(ed, b, l, tw);
            let s = Shown { topfill: f, align: o.align.clone(), ..o };
            let mut last = t;
            while last < b.last_line() && s.rows_to(t, last + 1, rows) + rows(last + 1) <= r.text_h() {
                last += 1;
            }
            v.cursor.line = v.cursor.line.clamp(t, last);
            v.clamp(b);
            (v, t, f)
        };
        ed.wins[i].view = v;
        ed.wins[i].scb_pos = t as isize;
        ed.diff.topfill.insert(id, (t, f));
    }
}

/// Forget the windows that were closed. With Neovim's 'diffopt'
/// "closeoff", the last diff window of a tab page then leaves diff mode.
fn forget_closed(ed: &mut Editor) {
    let alive = |ed: &Editor, id: usize| ed.wins.iter().any(|w| w.id == id) || ed.tabs.iter().any(|t| t.wins.iter().any(|w| w.id == id));
    let mut here: Vec<usize> = ed.wins.iter().filter(|w| w.opt.diff).map(|w| w.id).collect();
    if ed.diff.seen.iter().any(|&id| !alive(ed, id)) {
        if let [only] = here[..] {
            set(ed, only, false);
            here.clear();
        }
        let topfill = std::mem::take(&mut ed.diff.topfill);
        ed.diff.topfill = topfill.into_iter().filter(|&(id, _)| alive(ed, id)).collect();
    }
    ed.diff.seen = here;
}

/// Show buffers `left` and `right` against each other: `right` in the
/// active window, `left` in a split before it (above, or on the left with
/// `vertical`), both in diff mode. The cursor stays in `right`'s window.
pub fn open(ed: &mut Editor, left: usize, right: usize, vertical: bool) -> Result<(), String> {
    ed.show_buffer(right);
    let (below, rightward) = (ed.set.splitbelow, ed.set.splitright);
    (ed.set.splitbelow, ed.set.splitright) = (false, false);
    let res = ed.split_window(vertical, Some(left), None);
    (ed.set.splitbelow, ed.set.splitright) = (below, rightward);
    res?;
    let w = ed.win;
    set(ed, w, true);
    if let Some(back) = ed.prev_win {
        ed.goto_win(back);
    }
    let w = ed.win;
    set(ed, w, true);
    ed.scroll_to_cursor();
    Ok(())
}

/// `]c` / `[c`: the line of the `count`th change after / before the
/// cursor, or the last one there is. None when there is none (Vim fails).
pub fn next_change(ed: &Editor, fwd: bool, count: usize) -> Option<usize> {
    let d = shown(ed, ed.win)?;
    let b = ed.buf();
    let cur = b.cursor.line;
    let starts = d.align.blocks.iter().map(|bl| bl.start[d.side]);
    let mut l = cur;
    for _ in 0..count {
        let next = if fwd { starts.clone().find(|&s| s > l) } else { starts.clone().rfind(|&s| s < l) };
        match next {
            Some(s) => l = s,
            None => break,
        }
    }
    let l = l.min(b.last_line());
    (l != cur).then_some(l)
}

/// `:diffget` / `:diffput` (`do` / `dp`): make the blocks at `range` (or
/// at the cursor) of the current buffer the same as the other buffer's
/// (`put`: the other way round).
pub fn get_put(ed: &mut Editor, put: bool, range: Option<(usize, usize)>) -> Result<(), String> {
    let Some(d) = shown(ed, ed.win) else {
        return Err("E99: Current buffer is not in diff mode".into());
    };
    let p = pair(ed).ok_or("E100: No other buffer in diff mode")?;
    let s = d.side;
    let blocks: Vec<Block> = match range {
        None => d.align.block_at(s, ed.buf().cursor.line).into_iter().collect(),
        Some((a, z)) => d.align.blocks.iter().filter(|b| b.start[s] <= z + 1 && (b.end(s) > a || (b.count[s] == 0 && b.start[s] >= a))).copied().collect(),
    };
    // Into side `to`, from the other.
    let to = if put { 1 - s } else { s };
    ed.diff.skip_bind = true;
    let src: Vec<Vec<String>> = {
        let from = &ed.bufs[p[1 - to]];
        blocks.iter().map(|b| (b.start[1 - to]..b.end(1 - to)).map(|l| from.line_string(l)).collect()).collect()
    };
    let edit = |buf: &mut Buffer| {
        // From the last, so the earlier places stay where they are.
        for (b, new) in blocks.iter().zip(&src).rev() {
            replace_lines(buf, b.start[to], b.end(to), new);
        }
    };
    if to == s {
        // The cursor keeps its line, as the marks do.
        let cur = ed.buf().cursor;
        let mut line = cur.line as isize;
        for (b, new) in blocks.iter().zip(&src) {
            let (a0, a1) = (b.start[to], b.end(to));
            if cur.line >= a1 && !(a0 == a1 && cur.line == a0 && new.is_empty()) {
                line += new.len() as isize - (a1 - a0) as isize;
            } else if cur.line >= a0 {
                line = (a0 + new.len().max(1) - 1).min(cur.line) as isize;
            }
        }
        edit(ed.bufm());
        let b = ed.bufm();
        b.cursor = Pos::new((line.max(0) as usize).min(b.last_line()), cur.col);
        ed.clamp_cursor();
    } else {
        ed.external_edit_in(p[to], edit);
    }
    Ok(())
}

/// Replace lines `a0..a1` of `b` with `new` (both may be empty).
fn replace_lines(b: &mut Buffer, a0: usize, a1: usize, new: &[String]) {
    let n = if b.empty { 0 } else { b.line_count() };
    let text = new.join("\n");
    if n == 0 {
        b.set_text(&text);
    } else if new.is_empty() {
        if a1 < n {
            b.remove(b.line_start(a0)..b.line_start(a1));
        } else if a0 > 0 {
            b.remove(b.line_end(a0 - 1)..b.text.len_chars());
        } else {
            b.set_text("");
        }
    } else if a0 < a1 {
        b.replace(b.line_start(a0)..b.line_end(a1 - 1), &text);
    } else if a0 < n {
        b.insert(b.line_start(a0), &format!("{text}\n"));
    } else {
        b.insert(b.text.len_chars(), &format!("\n{text}"));
    }
}

/// Run the Ex command `name` if it is one of diff mode's.
pub fn ex(ed: &mut Editor, name: &str, bang: bool, range: Option<(usize, usize)>, arg: &str) -> Option<Result<(), String>> {
    let is = |full: &str, min: usize| name.len() >= min && full.starts_with(name);
    let _ = arg;
    Some(if is("diffthis", 5) {
        let w = ed.win;
        set(ed, w, true);
        ed.scroll_to_cursor();
        Ok(())
    } else if is("diffoff", 5) {
        let ids: Vec<usize> = if bang { ed.wins.iter().filter(|w| w.opt.diff).map(|w| w.id).collect() } else { vec![ed.win] };
        for id in ids {
            set(ed, id, false);
        }
        Ok(())
    } else if is("diffupdate", 3) {
        *ed.diff.cache.borrow_mut() = None;
        ed.scroll_to_cursor();
        Ok(())
    } else if is("diffget", 5) || is("diffput", 6) {
        get_put(ed, name.starts_with("diffp"), range)
    } else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(e: &Editor, i: usize) -> String {
        e.bufs[i].text.to_string()
    }

    /// Two buffers side by side in diff mode, the cursor in the right one.
    fn pair_editor(a: &str, b: &str) -> Editor {
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.resize(40, 12);
        e.bufs[0] = e.adopt(Buffer::from_text(b));
        let left = e.adopt(Buffer::from_text(a));
        e.bufs.push(left);
        open(&mut e, 1, 0, true).unwrap();
        e
    }

    #[test]
    fn alignment() {
        let a = ["one", "two", "three", "four", "five", "six"];
        let b = ["one", "two x", "three y", "extra", "four", "five", "six z", "seven"];
        let al = Align::new(&a, &b);
        // As Neovim with linematch: two changed lines, one added.
        assert_eq!(al.blocks[0], Block { start: [1, 1], count: [2, 2] });
        assert_eq!(al.blocks[1], Block { start: [3, 3], count: [0, 1] });
        assert_eq!((al.kind(0, 1), al.kind(1, 2), al.kind(1, 3), al.kind(0, 3)), (Some(Kind::Changed(1)), Some(Kind::Changed(2)), Some(Kind::Added), None));
        assert_eq!((al.fill_above(0, 3), al.fill_above(1, 3), al.fill_above(0, 6)), (1, 0, 1));
        assert_eq!((al.to_row(0, 3), al.to_row(1, 4), al.to_row(0, 5)), (4, 4, 6));
        assert_eq!(al.from_row(0, 3), (3, 1));
        assert_eq!(al.from_row(0, 4), (3, 0));
        assert_eq!(al.from_row(0, 2), (2, 0));
        assert_eq!(al.from_row(1, 4), (4, 0));
        let ends = |r: Vec<Range<usize>>| r.into_iter().map(|r| (r.start, r.end)).collect::<Vec<_>>();
        let (a, b) = inline("two", "two x");
        assert_eq!((ends(a), ends(b)), (vec![], vec![(3, 5)]));
        let (a, b) = inline("abc", "aXc");
        assert_eq!((ends(a), ends(b)), (vec![(1, 2)], vec![(1, 2)]));
    }

    #[test]
    fn changes_and_get_put() {
        let a = "one\ntwo\nthree\nfour\nfive\nsix";
        let b = "one\ntwo x\nthree y\nextra\nfour\nfive\nsix z";
        let mut e = pair_editor(a, b);
        assert_eq!((e.wins.len(), e.cur), (2, 0));
        // `]c` in the right buffer, as in Neovim: 2, 4, 7, then stays.
        let mut seen = Vec::new();
        for _ in 0..4 {
            e.feed_str("]c");
            seen.push(e.buf().cursor.line + 1);
        }
        assert_eq!(seen, [2, 4, 7, 7]);
        e.feed_str("2[c");
        assert_eq!(e.buf().cursor.line + 1, 2);
        e.feed_str("gg2]c");
        assert_eq!(e.buf().cursor, Pos::new(3, 0));
        // A jump.
        e.feed_str("<C-o>");
        assert_eq!(e.buf().cursor.line, 0);
        // In the left buffer: `do` on the line under the filler rows takes
        // the added line, and the cursor stays on its line.
        e.feed_str("<C-w>h4Gdo");
        assert_eq!(text(&e, 1), "one\ntwo\nthree\nextra\nfour\nfive\nsix");
        assert_eq!(e.buf().cursor.line + 1, 5);
        e.feed_str("3Gdo");
        assert_eq!(text(&e, 1), "one\ntwo x\nthree y\nextra\nfour\nfive\nsix");
        e.feed_str("u");
        assert_eq!(text(&e, 1), "one\ntwo\nthree\nextra\nfour\nfive\nsix");
        // `dp` changes the other buffer, as one undo step of its own.
        e.feed_str("Gdp");
        assert_eq!(text(&e, 0), "one\ntwo x\nthree y\nextra\nfour\nfive\nsix");
        e.feed_str("<C-w>lu");
        assert_eq!(text(&e, 0), b);
        // No difference at the cursor: nothing.
        e.feed_str("ggdo");
        assert_eq!(text(&e, 0), b);
        // With a range.
        e.feed_str(":%diffget<CR>");
        assert_eq!(text(&e, 0), text(&e, 1));
        // Outside diff mode.
        e.feed_str(":diffoff!<CR>do");
        assert_eq!(e.msg.clone().unwrap().0, "E99: Current buffer is not in diff mode");
        assert!(!is_on(&e, e.win));
    }

    #[test]
    fn get_put_at_the_ends() {
        let mut e = pair_editor("a\nb", "x\na\nb\ny");
        e.feed_str("<C-w>hggdo");
        assert_eq!(text(&e, 1), "x\na\nb");
        e.feed_str("Gdo");
        assert_eq!(text(&e, 1), "x\na\nb\ny");
        e.feed_str("<C-w>lggdp");
        e.feed_str("Gkdp");
        assert_eq!(text(&e, 0), text(&e, 1));
        let mut e = pair_editor("", "x\ny");
        e.feed_str("<C-w>hdo");
        assert_eq!(text(&e, 1), "x\ny");
        e.feed_str("<C-w>l:%diffput<CR>");
        e.feed_str(":1,2d<CR>:diffput<CR>");
        assert!(e.bufs[1].empty || text(&e, 1).is_empty(), "{:?}", text(&e, 1));
    }

    #[test]
    fn scrolling_together() {
        let a: Vec<String> = (0..40).map(|i| format!("line {i}")).collect();
        let mut b = a.clone();
        b.splice(5..5, (0..6).map(|i| format!("new {i}")));
        let mut e = pair_editor(&a.join("\n"), &b.join("\n"));
        e.set.number = false;
        let other = e.wins.iter().map(|w| w.id).find(|&id| id != e.win).unwrap();
        // Down to "line 20" (row 26 of both): the left window shows the
        // same row at its top.
        e.feed_str("27G");
        let top = e.buf().top;
        let d = shown(&e, e.win).unwrap();
        let row = d.align.to_row(d.side, top) - d.topfill;
        let o = shown(&e, other).unwrap();
        let (_, v) = e.win_state(other);
        assert_eq!(o.align.to_row(o.side, v.top) - o.topfill, row);
        // Up into the added lines: the left window shows filler rows at
        // its top.
        e.feed_str("8G");
        e.feed_str("<C-y><C-y><C-y><C-y><C-y><C-y><C-y><C-y>");
        let (_, v) = e.win_state(other);
        let o = shown(&e, other).unwrap();
        assert_eq!(o.align.to_row(o.side, v.top) - o.topfill, e.buf().top - shown(&e, e.win).unwrap().topfill);
        // Closing one window ends diff mode in the other ('diffopt' closeoff).
        e.feed_str(":q<CR>");
        assert!(!is_on(&e, e.win));
    }
}
