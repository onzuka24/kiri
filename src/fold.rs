//! Folding (#61): stage 1, folds by indent ('foldmethod' "indent").
//!
//! Each window has its own folds (`Window::folds`, live for the active
//! window too), made from its buffer's text and kept until the text or an
//! option they are made with changes (`Folds::update`, keyed by the buffer
//! id and version: with the default 'foldmethod' "manual" it only compares
//! a string). A fold is a range of lines with the folds nested in it, and
//! a flag as in Vim: it follows 'foldlevel' (`Level`), or was opened or
//! closed by hand. A `Level` fold makes the folds in it follow 'foldlevel'
//! too (Vim's `check_closed`). When the text changes, a new fold takes the
//! flag of the old fold at the same depth that it overlaps once the lines
//! after the first changed line are shifted by the number of lines added
//! (Vim updates its folds in place; this gives the same for one edit),
//! otherwise Vim's rule for a new fold: open in an open fold, else the flag
//! of the fold before it.
//!
//! The commands (`zo`, `zc`, `zj`, ...) are Vim's `setManualFold` and
//! `foldMoveTo` on that tree. Motions, operators, scrolling and drawing ask
//! for the closed folds (`closed_at`, `closed_list`): a closed fold is one
//! row.

use crate::buffer::{Buffer, Pos};
use crate::editor::Editor;
use crate::window::WinOpts;
use ropey::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    /// Closed when its depth is more than 'foldlevel'.
    Level,
    Open,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fold {
    pub start: usize,
    /// The last line (inclusive).
    pub end: usize,
    pub flag: Flag,
    pub nested: Vec<Fold>,
}

/// What the folds were made from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Made {
    buf: usize,
    version: u64,
    sw: usize,
    ts: usize,
    ignore: String,
    nestmax: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Folds {
    made: Option<Made>,
    /// The text they were made from (shares the rope).
    text: Option<Rope>,
    pub list: Vec<Fold>,
}

/// Whether the window makes folds at all.
pub fn makes_folds(opt: &WinOpts) -> bool {
    opt.foldmethod == "indent"
}

impl Folds {
    /// Make the folds again if the text or the options changed.
    pub fn update(&mut self, b: &Buffer, opt: &WinOpts) {
        if !makes_folds(opt) {
            if self.made.is_some() {
                *self = Folds::default();
            }
            return;
        }
        let ts = b.opt.tabstop.max(1);
        let made = Made { buf: b.id, version: b.version, sw: if b.opt.shiftwidth == 0 { ts } else { b.opt.shiftwidth }, ts, ignore: opt.foldignore.clone(), nestmax: opt.foldnestmax };
        if self.made.as_ref() == Some(&made) {
            return;
        }
        let levels = levels(b, &made);
        let mut list = build(&levels, 0, levels.len(), 1);
        match (&self.made, &self.text) {
            (Some(m), Some(old)) if m.buf == b.id => {
                // Lines from the first changed one on moved by `delta`.
                let first = crate::buffer::first_diff_line(old, &b.text).unwrap_or(usize::MAX);
                let delta = b.line_count() as isize - old.len_lines() as isize;
                let map = |l: usize| if l < first { l } else { (l as isize + delta).max(first as isize) as usize };
                carry(&self.list, &mut list, &map, Flag::Level);
            }
            _ => {}
        }
        self.list = list;
        self.text = Some(b.text.clone());
        self.made = Some(made);
    }

    /// The outermost closed fold that holds line `l`.
    pub fn closed_at(&self, opt: &WinOpts, l: usize) -> Option<(usize, usize)> {
        if !opt.foldenable {
            return None;
        }
        let (mut list, mut level, mut use_level) = (&self.list, 0, false);
        loop {
            let f = find(list, l)?;
            if is_closed(f, opt, level, &mut use_level) {
                return Some((f.start, f.end));
            }
            list = &f.nested;
            level += 1;
        }
    }

    /// The closed folds, outermost only, in order.
    pub fn closed_list(&self, opt: &WinOpts) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        if opt.foldenable {
            walk_closed(&self.list, opt, 0, false, &mut out);
        }
        out
    }

    /// The depth of the deepest fold (for `zR` and `zr`).
    pub fn deepest(&self) -> usize {
        fn d(l: &[Fold]) -> usize {
            l.iter().map(|f| 1 + d(&f.nested)).max().unwrap_or(0)
        }
        d(&self.list)
    }

    /// 'foldlevel' changed: every fold follows it again (Vim's
    /// `newFoldLevel`).
    pub fn reset(&mut self) {
        for f in &mut self.list {
            f.flag = Flag::Level;
        }
    }

    /// Vim's `setManualFold` at line `l`: open the outermost closed fold
    /// (`recurse`: and all in it), or close the innermost open one
    /// (`recurse`: every fold there). Returns whether there was a fold, and
    /// whether something was done.
    pub fn set_manual(&mut self, l: usize, opening: bool, recurse: bool, fdl: usize) -> (bool, bool) {
        let (mut level, mut use_level) = (0, false);
        let (mut found_fold, mut done) = (false, false);
        // The path to the fold being looked at, and to the last open one.
        let mut path: Vec<usize> = Vec::new();
        let mut found: Option<usize> = None;
        loop {
            let list = match path.split_last() {
                None => &mut self.list,
                Some(_) => &mut at(&mut self.list, &path).nested,
            };
            let Some(i) = list.iter().position(|f| f.start <= l && l <= f.end) else { break };
            let f = &mut list[i];
            found_fold = true;
            if use_level || f.flag == Flag::Level {
                use_level = true;
                f.flag = if level >= fdl { Flag::Closed } else { Flag::Open };
                for n in &mut f.nested {
                    n.flag = Flag::Level;
                }
            }
            if !opening && recurse {
                if f.flag != Flag::Closed {
                    done = true;
                    f.flag = Flag::Closed;
                }
            } else if f.flag == Flag::Closed {
                if opening {
                    f.flag = Flag::Open;
                    done = true;
                    if recurse {
                        open_nested(&mut f.nested);
                    }
                }
                break;
            }
            path.push(i);
            found = Some(path.len());
            level += 1;
        }
        if found_fold && !opening {
            if let Some(k) = found {
                at(&mut self.list, &path[..k]).flag = Flag::Closed;
                done = true;
            }
        }
        (found_fold, done)
    }

    /// Vim's `foldMoveTo`, one step: `zj` / `zk` (`updown`) or `]z` / `[z`
    /// from line `l`. Returns the line to go to, if it moves.
    pub fn move_to(&self, opt: &WinOpts, l: usize, updown: bool, fwd: bool) -> Option<usize> {
        let (mut list, mut level, mut use_level) = (&self.list, 0, false);
        let mut found = l;
        loop {
            if list.is_empty() {
                break;
            }
            let Some(i) = list.iter().position(|f| f.start <= l && l <= f.end) else {
                // Between folds: `zj` / `zk` go to the fold below / above.
                if updown {
                    let below = list.partition_point(|f| f.start <= l);
                    if fwd && below < list.len() {
                        found = list[below].start;
                    } else if !fwd && below > 0 {
                        found = list[below - 1].end;
                    }
                }
                break;
            };
            let f = &list[i];
            let last = is_closed(f, opt, level, &mut use_level);
            if last && !updown {
                break;
            }
            if updown {
                if fwd {
                    if let Some(n) = list.get(i + 1).filter(|n| n.start > l) {
                        found = n.start;
                    }
                } else if let Some(p) = i.checked_sub(1).map(|j| &list[j]).filter(|p| p.end < l) {
                    found = p.end;
                }
            } else if fwd {
                if f.end > l {
                    found = f.end;
                }
            } else if f.start < l {
                found = f.start;
            }
            if last {
                break;
            }
            list = &f.nested;
            level += 1;
        }
        (found != l).then_some(found)
    }
}

/// The fold at `path` (indexes from the top).
fn at<'a>(list: &'a mut [Fold], path: &[usize]) -> &'a mut Fold {
    let (first, rest) = path.split_first().expect("a path");
    rest.iter().fold(&mut list[*first], |f, &i| &mut f.nested[i])
}

/// The fold of `list` that holds line `l`.
fn find(list: &[Fold], l: usize) -> Option<&Fold> {
    let i = list.partition_point(|f| f.end < l);
    list.get(i).filter(|f| f.start <= l)
}

fn is_closed(f: &Fold, opt: &WinOpts, level: usize, use_level: &mut bool) -> bool {
    let closed = if *use_level || f.flag == Flag::Level {
        *use_level = true;
        level >= opt.foldlevel
    } else {
        f.flag == Flag::Closed
    };
    // A small fold is not closed ('foldminlines'; lines, not screen rows).
    closed && f.end - f.start + 1 > opt.foldminlines
}

fn walk_closed(list: &[Fold], opt: &WinOpts, level: usize, use_level: bool, out: &mut Vec<(usize, usize)>) {
    for f in list {
        let mut u = use_level;
        if is_closed(f, opt, level, &mut u) {
            out.push((f.start, f.end));
        } else {
            walk_closed(&f.nested, opt, level + 1, u, out);
        }
    }
}

fn open_nested(list: &mut [Fold]) {
    for f in list {
        f.flag = Flag::Open;
        open_nested(&mut f.nested);
    }
}

/// The fold level of every line: the indent in 'shiftwidth's, at most
/// 'foldnestmax'. Blank lines and lines starting with a 'foldignore'
/// character take the lower level of the lines around them (0 past the
/// ends).
fn levels(b: &Buffer, m: &Made) -> Vec<usize> {
    const UNDEF: usize = usize::MAX;
    // Over the bytes of the rope's chunks: a line at a time through ropey
    // took 2ms for 10,000 lines. ('foldignore' characters are ASCII here.)
    let mut v: Vec<usize> = Vec::with_capacity(b.line_count());
    let (mut w, mut level) = (0, None);
    for chunk in b.text.chunks() {
        for &c in chunk.as_bytes() {
            if c == b'\n' {
                v.push(level.unwrap_or(UNDEF));
                (w, level) = (0, None);
            } else if level.is_none() {
                match c {
                    b' ' => w += 1,
                    b'\t' => w += m.ts - w % m.ts,
                    c if c < 128 && m.ignore.as_bytes().contains(&c) => level = Some(UNDEF),
                    _ => level = Some((w / m.sw).min(m.nestmax)),
                }
            }
        }
    }
    v.push(level.unwrap_or(UNDEF));
    let mut next = vec![0; v.len()];
    let mut after = 0;
    for i in (0..v.len()).rev() {
        next[i] = after;
        if v[i] != UNDEF {
            after = v[i];
        }
    }
    let mut before = 0;
    for i in 0..v.len() {
        if v[i] == UNDEF {
            v[i] = before.min(next[i]);
        } else {
            before = v[i];
        }
    }
    v
}

/// The folds of depth `depth` in lines `lo..hi`.
fn build(levels: &[usize], lo: usize, hi: usize, depth: usize) -> Vec<Fold> {
    let mut out = Vec::new();
    let mut i = lo;
    while i < hi {
        if levels[i] < depth {
            i += 1;
            continue;
        }
        let start = i;
        while i < hi && levels[i] >= depth {
            i += 1;
        }
        out.push(Fold { start, end: i - 1, flag: Flag::Level, nested: build(levels, start, i, depth + 1) });
    }
    out
}

/// Give the new folds the flags of the old ones (see the module comment).
fn carry(old: &[Fold], new: &mut [Fold], map: &dyn Fn(usize) -> usize, top: Flag) {
    for i in 0..new.len() {
        let (s, e) = (new[i].start, new[i].end);
        // (`map` keeps the order: the first old fold that ends at or after
        // `s`, by a binary search.)
        let j = old.partition_point(|o| map(o.end) < s);
        match old.get(j).filter(|o| map(o.start) <= e) {
            Some(o) => {
                new[i].flag = o.flag;
                let flag = o.flag;
                carry(&o.nested, &mut new[i].nested, map, flag);
            }
            None => {
                new[i].flag = if top == Flag::Open || i == 0 { top } else { new[i - 1].flag };
            }
        }
    }
}

/// Vim's default 'foldtext' and the fill of 'fillchars' "fold": the text of
/// the row of a closed fold at depth `level` (from 1), `width` cells.
pub fn text(b: &Buffer, s: usize, e: usize, level: usize) -> String {
    let n = e - s + 1;
    let line: String = b.line_cow(s).trim().chars().map(|c| if c == '\t' { ' ' } else { c }).collect();
    format!("+-{}{n:>3} line{}: {line}", "-".repeat(level), if n == 1 { "" } else { "s" })
}

/// The depth (from 1) of the closed fold starting at `s`.
pub fn depth_at(f: &Folds, s: usize) -> usize {
    let (mut list, mut d) = (&f.list, 1);
    while let Some(x) = find(list, s) {
        if x.start == s {
            return d;
        }
        list = &x.nested;
        d += 1;
    }
    d
}

/// The closed fold of a sorted list of them that holds line `l`.
pub fn lookup(closed: &[(usize, usize)], l: usize) -> Option<(usize, usize)> {
    let i = closed.partition_point(|&(_, e)| e < l);
    closed.get(i).copied().filter(|&(s, _)| s <= l)
}

/// Screen rows of line `l` when closed folds are one row: 1 for the first
/// line of one, 0 for its other lines, else `rows(l)`.
pub fn rows(closed: &[(usize, usize)], l: usize, rows: impl Fn(usize) -> usize) -> usize {
    match lookup(closed, l) {
        Some((s, _)) => usize::from(s == l),
        None => rows(l),
    }
}

impl Editor {
    /// Make the active window's folds up to date with its buffer.
    pub(crate) fn fold_sync(&mut self) {
        let i = self.win_idx(self.win);
        let w = &mut self.wins[i];
        w.folds.update(&self.bufs[self.cur], &w.opt);
    }

    /// The closed fold at line `l` of the active window.
    pub(crate) fn closed_fold(&mut self, l: usize) -> Option<(usize, usize)> {
        self.fold_sync();
        let w = &self.wins[self.win_idx(self.win)];
        if w.folds.list.is_empty() {
            return None;
        }
        w.folds.closed_at(&w.opt, l)
    }

    /// The closed folds of the active window (empty without folds).
    pub(crate) fn closed_folds(&mut self) -> Vec<(usize, usize)> {
        self.fold_sync();
        let w = &self.wins[self.win_idx(self.win)];
        if w.folds.list.is_empty() {
            return Vec::new();
        }
        w.folds.closed_list(&w.opt)
    }

    /// `zv`: open the folds that hide the cursor line.
    pub(crate) fn fold_open_cursor(&mut self) {
        if self.closed_fold(self.buf().cursor.line).is_none() {
            return;
        }
        let l = self.buf().cursor.line;
        let i = self.win_idx(self.win);
        let w = &mut self.wins[i];
        while w.folds.set_manual(l, true, false, w.opt.foldlevel).1 {}
    }

    /// 'foldlevel' was set (`:set`, `zm`, ...): the folds follow it again.
    pub(crate) fn fold_level_set(&mut self) {
        let i = self.win_idx(self.win);
        self.wins[i].folds.reset();
    }

    /// The fold commands after `z`.
    pub(crate) fn fold_cmd(&mut self, c: char, count: Option<usize>) {
        self.fold_sync();
        let n = count.unwrap_or(1).max(1);
        let l = self.buf().cursor.line;
        let i = self.win_idx(self.win);
        let w = &mut self.wins[i];
        let fdl = w.opt.foldlevel;
        let closed = w.folds.closed_at(&w.opt, l).is_some();
        // `count` times, while something is done (Vim's `setFoldRepeat`).
        let repeat = |w: &mut crate::window::Window, open: bool, n: usize| {
            let mut any = false;
            for _ in 0..n {
                let (found, done) = w.folds.set_manual(l, open, false, fdl);
                any |= found;
                if !done {
                    break;
                }
            }
            any
        };
        let found = match c {
            'o' => repeat(w, true, n),
            'O' => w.folds.set_manual(l, true, true, fdl).0,
            'c' => {
                w.opt.foldenable = true;
                repeat(w, false, n)
            }
            'C' => {
                w.opt.foldenable = true;
                w.folds.set_manual(l, false, true, fdl).0
            }
            'a' if closed => repeat(w, true, n),
            'a' => {
                w.opt.foldenable = true;
                repeat(w, false, n)
            }
            'A' if closed => w.folds.set_manual(l, true, true, fdl).0,
            'A' => {
                w.opt.foldenable = true;
                w.folds.set_manual(l, false, true, fdl).0
            }
            'v' => {
                self.fold_open_cursor();
                true
            }
            'M' | 'R' | 'm' | 'r' => {
                let deepest = w.folds.deepest();
                w.opt.foldlevel = match c {
                    'M' => 0,
                    'R' => deepest,
                    'm' => fdl.saturating_sub(n),
                    _ => (fdl + n).min(deepest),
                };
                if c != 'R' && c != 'r' {
                    w.opt.foldenable = true;
                }
                w.folds.reset();
                true
            }
            'i' => {
                w.opt.foldenable = !w.opt.foldenable;
                true
            }
            _ => true,
        };
        if !found {
            self.error("E490: No fold found");
        }
    }

    /// CTRL-E, CTRL-D, `zz`, ... with closed folds: counted in the lines
    /// shown, a closed fold one ('wrap' is not counted here; the cursor is
    /// then kept in view as usual).
    pub(crate) fn scroll_folded(&mut self, s: crate::parser::Scroll, count: Option<usize>, closed: &[(usize, usize)]) {
        use crate::parser::Scroll::*;
        let h = self.text_height.max(1);
        let so = self.set.scrolloff.min((h - 1) / 2);
        let ts = self.buf().opt.tabstop;
        let b = self.bufm();
        let last = b.last_line();
        let start = |l: usize| lookup(closed, l).map_or(l, |f| f.0);
        let down = |l: usize, k: usize| {
            let mut l = start(l);
            for _ in 0..k {
                let n = lookup(closed, l).map_or(l, |f| f.1) + 1;
                if n > last {
                    break;
                }
                l = n;
            }
            l
        };
        let up = |l: usize, k: usize| {
            let mut l = start(l);
            for _ in 0..k {
                if l == 0 {
                    break;
                }
                l = start(l - 1);
            }
            l
        };
        let (top, cur) = (start(b.top.min(last)), start(b.cursor.line));
        let max_top = up(last, h - 1).max(top);
        let n = count.unwrap_or(1).max(1);
        let (new_top, new_cur) = match s {
            HalfDown | HalfUp => {
                let d = count.unwrap_or(h / 2).max(1);
                if s == HalfDown {
                    if down(cur, 1) == cur {
                        return;
                    }
                    (down(top, d).min(max_top), down(cur, d))
                } else {
                    if cur == 0 {
                        return;
                    }
                    (up(top, d), up(cur, d))
                }
            }
            PageDown => {
                let t = down(top, h.saturating_sub(2).max(1) * n).min(max_top);
                (t, if t == top { start(last) } else { cur.max(down(t, so)) })
            }
            PageUp => {
                let t = up(top, h.saturating_sub(2).max(1) * n);
                (t, if t == top { 0 } else { cur.min(up(down(t, h - 1), so)) })
            }
            LineDown => {
                let t = down(top, n);
                (t, cur.max(down(t, so)))
            }
            LineUp => {
                let t = up(top, n);
                (t, cur.min(up(down(t, h - 1), so)))
            }
            Center => (up(cur, h / 2), cur),
            Top => (up(cur, so), cur),
            Bottom => (up(down(cur, so), h - 1), cur),
        };
        b.top = new_top;
        b.skip = 0;
        if new_cur != cur {
            b.cursor = Pos::new(new_cur, b.col_for_display(new_cur, b.want_col, ts));
        }
    }

    /// `zj` `zk` `]z` `[z`, `n` times: the line to go to.
    pub(crate) fn fold_motion(&mut self, updown: bool, fwd: bool, n: usize) -> Option<Pos> {
        self.fold_sync();
        let w = &self.wins[self.win_idx(self.win)];
        let mut l = self.buf().cursor.line;
        let mut moved = false;
        for _ in 0..n {
            match w.folds.move_to(&w.opt, l, updown, fwd) {
                Some(t) => {
                    l = t;
                    moved = true;
                }
                None => break,
            }
        }
        moved.then_some(Pos::new(l, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folds(text: &str) -> (Buffer, Folds, WinOpts) {
        let mut b = Buffer::from_text(text);
        b.opt.shiftwidth = 2;
        let opt = WinOpts { foldmethod: "indent".into(), ..WinOpts::default() };
        let mut f = Folds::default();
        f.update(&b, &opt);
        (b, f, opt)
    }

    #[test]
    fn levels_by_indent() {
        let (b, f, opt) = folds("\na\n  b\n\n  c\n    d\n    e\n  # f\n  g\nh\n  i\n\n\n");
        let m = f.made.clone().unwrap();
        assert_eq!(levels(&b, &m), [0, 0, 1, 1, 1, 2, 2, 1, 1, 0, 1, 0, 0]);
        // `i` alone is too small to close.
        assert_eq!(f.closed_list(&opt), [(2, 8)]);
        let (b, _, _) = folds("\n  x\n  y\n\nz\n      w\n      v\nu\n  t\n  s\n");
        let m = Made { nestmax: 2, ..m };
        assert_eq!(levels(&b, &m), [0, 1, 1, 0, 0, 2, 2, 0, 1, 1]);
    }

    /// Typing in a 10,000-line file with folds makes them again for every
    /// key (`cargo test --release ten_thousand -- --nocapture` prints it).
    #[test]
    fn ten_thousand_lines() {
        let text: String = (0..10_000).map(|i| format!("{}line {i}\n", " ".repeat(4 * (i % 7)))).collect();
        for fdm in ["manual", "indent"] {
            let mut e = Editor::new();
            e.bufs[0] = Buffer::from_text(&text);
            e.feed_str(&format!(":set fdm={fdm} sw=4<CR>5000Gzoo"));
            let t = std::time::Instant::now();
            for _ in 0..50 {
                e.feed_str("x");
            }
            eprintln!("'foldmethod' {fdm}: {:?} a key", t.elapsed() / 50);
            assert_eq!(e.closed_folds().is_empty(), fdm == "manual");
            assert_eq!(e.mode, crate::editor::Mode::Insert);
        }
    }

    #[test]
    fn open_close_and_carry() {
        let (mut b, mut f, mut opt) = folds("a\n  b\n  c\nd\n  e\n    f\n    g\n  h\ni");
        assert_eq!(f.closed_list(&opt), [(1, 2), (4, 7)]);
        f.set_manual(5, true, false, 0);
        assert_eq!(f.closed_list(&opt), [(1, 2), (5, 6)]);
        assert_eq!(f.move_to(&opt, 0, true, true), Some(1));
        assert_eq!(f.move_to(&opt, 8, true, false), Some(7));
        assert_eq!(f.move_to(&opt, 5, false, false), Some(4));
        // A line added above: the folds keep their state.
        b.insert(0, "x\n");
        f.update(&b, &opt);
        assert_eq!(f.closed_list(&opt), [(2, 3), (6, 7)]);
        opt.foldlevel = 2;
        f.reset();
        assert!(f.closed_list(&opt).is_empty());
    }
}
