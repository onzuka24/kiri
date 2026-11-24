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
//!
//! Stage 3: folds by markers ('foldmethod' "marker", 'foldmarker'), made
//! the same way from a level per line and the number of folds that start
//! on it (Vim's `foldlevelMarker`), `zf` / `zd` that add and remove the
//! markers, and 'foldcolumn' (`column_width`, `Folds::column`).

use crate::buffer::{Buffer, Change, Pos};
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
    method: String,
    marker: String,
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
    /// Manual folds ('foldmethod' "manual", stage 2): of this buffer id.
    manual: Option<usize>,
    pub list: Vec<Fold>,
}

/// Whether the window makes folds at all.
pub fn makes_folds(opt: &WinOpts) -> bool {
    matches!(opt.foldmethod.as_str(), "indent" | "marker")
}

impl Folds {
    /// Make the folds again if the text or the options changed.
    pub fn update(&mut self, b: &Buffer, opt: &WinOpts) {
        if !makes_folds(opt) {
            if opt.foldmethod == "manual" {
                self.update_manual(b);
            } else if self.made.is_some() || self.manual.is_some() {
                *self = Folds::default();
            }
            return;
        }
        self.manual = None;
        let ts = b.opt.tabstop.max(1);
        let made = Made { method: opt.foldmethod.clone(), marker: opt.foldmarker.clone(), buf: b.id, version: b.version, sw: if b.opt.shiftwidth == 0 { ts } else { b.opt.shiftwidth }, ts, ignore: opt.foldignore.clone(), nestmax: opt.foldnestmax };
        if self.made.as_ref() == Some(&made) {
            return;
        }
        let mut list = match made.method.as_str() {
            "marker" => marker_folds(b, &made.marker),
            _ => {
                let levels = levels(b, &made);
                build(&levels, 0, levels.len(), 1)
            }
        };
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

    /// The `fdc` cells of 'foldcolumn' on the row of line `l` (the first
    /// line of a closed fold for its row), as Neovim's `fill_foldcolumn`
    /// draws them with the default 'fillchars': `-` where a fold starts,
    /// `+` for a closed one, `│` in a fold, and the depths when the column
    /// is too narrow for them.
    pub fn column(&self, opt: &WinOpts, l: usize, fdc: usize) -> String {
        // The depth at `l`, the lowest depth of a fold that starts there,
        // and the start of the innermost fold (or the closed one).
        let (mut list, mut level, mut use_level) = (&self.list, 0, false);
        let (mut low, mut top, mut closed) = (0, l, false);
        while let Some(f) = find(list, l) {
            if f.start == l && low == 0 {
                low = level + 1;
            }
            top = f.start;
            closed = opt.foldenable && is_closed(f, opt, level, &mut use_level);
            level += 1;
            if closed {
                break;
            }
            list = &f.nested;
        }
        if low == 0 {
            low = level;
        }
        let first = (level + 1).saturating_sub(fdc + usize::from(closed)).max(1);
        let closed_col = fdc.min(level);
        (0..fdc)
            .map(|i| match first + i {
                _ if i >= level => ' ',
                _ if closed && i + 1 == closed_col => '+',
                d if top == l && d >= low => '-',
                _ if first == 1 => '│',
                d if d <= 9 => char::from(b'0' + d as u8),
                _ => '>',
            })
            .collect()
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

/// Whether the fold options of a window have valid values (`:set`); the
/// error otherwise.
pub fn check_opts(opt: &WinOpts) -> Result<(), &'static str> {
    if !matches!(opt.foldmethod.as_str(), "manual" | "indent" | "expr" | "marker" | "syntax" | "diff") {
        return Err("E474: Invalid argument");
    }
    match opt.foldmarker.split_once(',') {
        None => return Err("E536: Comma required"),
        Some((a, z)) if a.is_empty() || z.is_empty() => return Err("E474: Invalid argument"),
        _ => {}
    }
    column_spec(&opt.foldcolumn).map(|_| ()).ok_or("E474: Invalid argument")
}

/// 'foldcolumn': "0" to "9" cells, or "auto" / "auto:1" to "auto:9" (as
/// many as the deepest fold needs, at most that many). (auto, cells)
fn column_spec(s: &str) -> Option<(bool, usize)> {
    let digit = |d: &str, min: u8| match d.as_bytes() {
        &[c] if (b'0' + min..=b'9').contains(&c) => Some(usize::from(c - b'0')),
        _ => None,
    };
    match s {
        "auto" => Some((true, 1)),
        _ => match s.strip_prefix("auto:") {
            Some(n) => digit(n, 1).map(|n| (true, n)),
            None => digit(s, 0).map(|n| (false, n)),
        },
    }
}

/// The cells of the window's 'foldcolumn' (Neovim's `win_fdccol_count`).
pub fn column_width(opt: &WinOpts, folds: &Folds) -> usize {
    match column_spec(&opt.foldcolumn) {
        Some((false, n)) => n,
        Some((true, n)) => n.min(folds.deepest()),
        None => 0,
    }
}

/// The lines of a rope, without the line breaks (a line at a time through
/// ropey is slow: over the chunks, copying only the lines cut by one).
fn for_lines(text: &Rope, mut f: impl FnMut(&str)) {
    let mut carry = String::new();
    for chunk in text.chunks() {
        let mut rest = chunk;
        while let Some(i) = rest.find('\n') {
            if carry.is_empty() {
                f(&rest[..i]);
            } else {
                carry.push_str(&rest[..i]);
                f(&carry);
                carry.clear();
            }
            rest = &rest[i + 1..];
        }
        carry.push_str(rest);
    }
    f(&carry);
}

/// Folds by markers ('foldmethod' "marker"): every line gets a level and
/// the number of folds that start on it, so that a `{{{1` after a fold of
/// level 1 ends it and starts another.
fn marker_folds(b: &Buffer, fmr: &str) -> Vec<Fold> {
    let (start, end) = fmr.split_once(',').unwrap_or(("{{{", "}}}"));
    let (mut levels, mut starts) = (Vec::with_capacity(b.line_count()), Vec::with_capacity(b.line_count()));
    let mut next = 0;
    for_lines(&b.text, |line| {
        let (l, s, n) = marker_level(line, start, end, next);
        levels.push(l);
        starts.push(s);
        next = n;
    });
    build_marked(&levels, &starts, 0, levels.len(), 1)
}

/// The deepest level a marker gives (Vim has none; this keeps the folds
/// from being too deep to make).
const MAX_MARKER_LEVEL: usize = 100;

/// Vim's `foldlevelMarker`: the level of a line, the number of folds that
/// start on it, and the level of the next line, from the level `prev` the
/// line before gave it. A marker with a number (`{{{2`, `}}}2`) sets the
/// level; `}}}2` makes its own line level 2.
fn marker_level(line: &str, start: &str, end: &str, prev: usize) -> (usize, usize, usize) {
    let (mut lvl, mut next, mut starts) = (prev, prev as isize, 0);
    let mut s = line;
    loop {
        // The first marker, the start one if both are there.
        let (at, is_start) = match (s.find(start), s.find(end)) {
            (Some(a), Some(z)) if z < a => (z, false),
            (Some(a), _) => (a, true),
            (None, Some(z)) => (z, false),
            (None, None) => break,
        };
        s = &s[at + if is_start { start.len() } else { end.len() }..];
        let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let n = s[..digits].parse::<usize>().map_or(if digits > 0 { MAX_MARKER_LEVEL } else { 0 }, |n| n.min(MAX_MARKER_LEVEL));
        match (is_start, n) {
            (true, 0) if digits == 0 => {
                lvl = (lvl + 1).min(MAX_MARKER_LEVEL);
                next += 1;
                starts += 1;
            }
            (true, n) if n > 0 => {
                lvl = n;
                next = n as isize;
                starts = if n <= prev { 1 } else { n - prev };
            }
            (false, 0) if digits == 0 => next -= 1,
            (false, n) if n > 0 => {
                lvl = n;
                // A fold never starts at an end marker.
                next = (n as isize - 1).min(prev as isize);
            }
            _ => {}
        }
    }
    (lvl, starts.min(lvl), next.clamp(0, MAX_MARKER_LEVEL as isize) as usize)
}

/// `build` with the folds that start on a line: a line with level `l` and
/// `n` starts begins new folds of depths `l - n + 1` to `l`.
fn build_marked(levels: &[usize], starts: &[usize], lo: usize, hi: usize, depth: usize) -> Vec<Fold> {
    let mut out = Vec::new();
    let mut i = lo;
    while i < hi {
        if levels[i] < depth {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < hi && levels[i] >= depth && depth + starts[i] <= levels[i] {
            i += 1;
        }
        out.push(Fold { start, end: i - 1, flag: Flag::Level, nested: build_marked(levels, starts, start, i, depth + 1) });
    }
    out
}

/// Whether `line` ends in a comment: has a leader of 'comments' (a 'b' one
/// followed by a blank or the end) anywhere in it (Vim's `skip_comment`;
/// the three-part comments are not handled, as in `format.rs`).
fn ends_in_comment(line: &str, comments: crate::format::Comments) -> bool {
    comments.iter().any(|&(s, flags)| {
        line.match_indices(s).any(|(i, _)| !flags.contains('b') || line[i + s.len()..].chars().next().is_none_or(|c| c == ' ' || c == '\t'))
    })
}

/// Vim's `foldDelMarker`: remove the first `marker` of line `l`, with a
/// digit after it and the 'commentstring' around it.
fn delete_marker(b: &mut Buffer, l: usize, marker: &str, cms: &str) {
    let line = b.line_cow(l).into_owned();
    let Some(mut from) = line.find(marker) else { return };
    let mut to = from + marker.len();
    if line[to..].starts_with(|c: char| c.is_ascii_digit()) {
        to += 1;
    }
    if let Some((a, z)) = cms.split_once("%s") {
        if line[..from].ends_with(a) && line[to..].starts_with(z) {
            from -= a.len();
            to += z.len();
        }
    }
    let s = b.line_start(l);
    let (f, t) = (line[..from].chars().count(), line[..to].chars().count());
    b.replace(s + f..s + t, "");
}

/// The innermost fold at line `l`, or the closed one that holds it.
fn innermost<'a>(list: &'a [Fold], opt: &WinOpts, l: usize) -> Option<&'a Fold> {
    let (mut list, mut level, mut use_level, mut found) = (list, 0, false, None);
    while let Some(f) = find(list, l) {
        found = Some(f);
        if opt.foldenable && is_closed(f, opt, level, &mut use_level) {
            break;
        }
        list = &f.nested;
        level += 1;
    }
    found
}

/// The lines of the markers of fold `f` (`recursive`: and of all in it),
/// the start marker (true) or the end one, in Vim's order.
fn markers_of(f: &Fold, recursive: bool, out: &mut Vec<(usize, bool)>) {
    if recursive {
        for n in &f.nested {
            markers_of(n, true, out);
        }
    }
    out.push((f.start, true));
    out.push((f.end, false));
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
        // Manual folds follow the edits in `sync_other_views`, which runs
        // when a key is done: inside `:normal` or a macro, the edits of the
        // keys before must be applied first (else the second `dd` of
        // `:2,3normal dd` took a fold past the end of the buffer).
        if self.wins[i].folds.follows() && self.bufs[self.cur].changes.as_ref().is_some_and(|c| !c.is_empty()) {
            self.sync_other_views();
        }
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
            'n' | 'N' => {
                w.opt.foldenable = c == 'N';
                true
            }
            // 'foldlevel' again for every fold (`zx`: then open the cursor's).
            'x' | 'X' => {
                w.opt.foldenable = true;
                w.folds.reset();
                if c == 'x' {
                    self.fold_open_cursor();
                }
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

impl Editor {
    /// `zo` `zO` `zc` `zC` in Visual mode: on the selected lines, as
    /// `:foldopen` / `:foldclose` (`fold_open_range`), then Normal mode at
    /// the start of the area. The other fold commands keep Visual mode
    /// (`fold_cmd`).
    pub(crate) fn fold_visual(&mut self, c: char) {
        let (s, e) = self.visual_bounds();
        let start = match self.mode {
            crate::editor::Mode::VisualLine => Pos::new(s.line, 0),
            crate::editor::Mode::VisualBlock => Pos::new(s.line, s.col.min(e.col)),
            _ => s,
        };
        self.exit_visual();
        self.bufm().cursor = start;
        let opening = c == 'o' || c == 'O';
        if !opening {
            let i = self.win_idx(self.win);
            self.wins[i].opt.foldenable = true;
        }
        self.fold_open_range(s.line, e.line, opening, c == 'O' || c == 'C');
    }

    /// `zf` with 'foldmethod' "marker": a start marker at the end of line
    /// `s` and an end marker at the end of line `e`, in 'commentstring'
    /// unless the line ends in a comment (Vim's `foldCreateMarkers`). The
    /// markers then make the fold.
    pub(crate) fn fold_add_markers(&mut self, s: usize, e: usize) {
        let fmr = self.wins[self.win_idx(self.win)].opt.foldmarker.clone();
        let (start, end) = fmr.split_once(',').unwrap_or(("{{{", "}}}"));
        let b = self.bufm();
        let comments = crate::format::comments_for(b.lang, b.path.as_deref());
        let cms = b.opt.commentstring.clone();
        for (l, m) in [(s.min(e), start), (s.max(e), end)] {
            let text = match cms.split_once("%s") {
                Some((a, z)) if !ends_in_comment(&b.line_cow(l), comments) => format!("{a}{m}{z}"),
                _ => m.to_string(),
            };
            b.insert(b.line_end(l), &text);
        }
    }

    /// `zd` / `zD` / `zE` with 'foldmethod' "marker": remove the markers of
    /// the folds at lines `s..=e` (the innermost fold at a line, or the
    /// closed one; `recursive`: and the folds in it), and the
    /// 'commentstring' around them (Vim's `deleteFold`). False when there
    /// was no fold.
    pub(crate) fn fold_delete_markers(&mut self, s: usize, e: usize, recursive: bool) -> bool {
        self.fold_sync();
        let w = &self.wins[self.win_idx(self.win)];
        let mut marks = Vec::new();
        let mut l = s;
        while l <= e {
            match innermost(&w.folds.list, &w.opt, l) {
                Some(f) => {
                    markers_of(f, recursive, &mut marks);
                    l = f.end + 1;
                }
                None => l += 1,
            }
        }
        let fmr = w.opt.foldmarker.clone();
        let (start, end) = fmr.split_once(',').unwrap_or(("{{{", "}}}"));
        let cms = self.buf().opt.commentstring.clone();
        let b = self.bufm();
        for &(l, is_start) in &marks {
            delete_marker(b, l, if is_start { start } else { end }, &cms);
        }
        let c = b.cursor;
        b.cursor.col = c.col.min(b.line_len(c.line).saturating_sub(1));
        !marks.is_empty()
    }
}

// Manual folds (stage 2, 'foldmethod' "manual"): made by hand (`zf`,
// `:fold`), kept per window, and moved with the edits as Vim's
// `foldMarkAdjust` moves them (`Folds::follow`, fed with the buffer's
// `Change`s by `sync_other_views`, for the active window too).

impl Folds {
    /// 'foldmethod' "manual": the folds are kept, not made. Folds made by
    /// another method stay, as manual ones (as in Vim); a window that shows
    /// another buffer starts without folds.
    fn update_manual(&mut self, b: &Buffer) {
        if self.manual == Some(b.id) {
            return;
        }
        if !self.made.as_ref().is_some_and(|m| m.buf == b.id) {
            self.list.clear();
        }
        (self.made, self.text, self.manual) = (None, None, Some(b.id));
    }

    /// Manual folds of a buffer other than `id` are dropped.
    pub fn forget_other(&mut self, id: usize) {
        if self.manual.is_some_and(|m| m != id) {
            *self = Folds::default();
        }
    }

    /// There are manual folds, which follow the edits.
    pub fn follows(&self) -> bool {
        self.manual.is_some() && !self.list.is_empty()
    }

    /// Move the manual folds with an edit, as Vim's `foldMarkAdjust`: lines
    /// added above a fold move it, lines added inside it make it longer
    /// (a line added just below it in Insert mode too), deleted lines make
    /// it shorter, and a fold whose lines are all deleted goes.
    pub fn follow(&mut self, c: &Change) {
        if !self.follows() {
            return;
        }
        let (s, e, n) = (c.start, c.end, c.new_end);
        if s.line == e.line && e.line == n.line {
            return;
        }
        let (sl, el, nl) = (s.line as isize, e.line as isize, n.line as isize);
        if c.whole {
            // Lines replaced by others (undo, `:s`): as Vim's undo does.
            mark_adjust(&mut self.list, sl, el - 1, None, nl - el, false);
            return;
        }
        if c.ngone > 0 {
            let (g, k) = (c.gone as isize, c.ngone as isize);
            mark_adjust(&mut self.list, g, g + k - 1, None, -k, false);
        }
        if nl > sl {
            // Whole lines put before line `sl` (`P`, `O`), else after it.
            let at = if !c.split && s.col == 0 && e.col == 0 && n.col == 0 { sl } else { sl + 1 };
            mark_adjust(&mut self.list, at, isize::MAX, Some(nl - sl), 0, c.split);
        }
    }

    /// Vim's `foldCreate`: a new closed fold of lines `start..=end`, inside
    /// the folds that hold all of it. The folds it overlaps go into it, and
    /// it grows to hold them whole.
    pub fn create(&mut self, mut start: usize, mut end: usize, fdl: usize) {
        let (mut path, mut level, mut use_level, mut closed) = (Vec::new(), 0, false, false);
        loop {
            let list = if path.is_empty() { &mut self.list } else { &mut at(&mut self.list, &path).nested };
            let i = list.partition_point(|f| f.end < start);
            let Some(f) = list.get_mut(i).filter(|f| f.start <= start && f.end >= end) else { break };
            if use_level || f.flag == Flag::Level {
                use_level = true;
                f.flag = if level >= fdl { Flag::Closed } else { Flag::Open };
            } else if f.flag == Flag::Closed {
                closed = true;
            }
            path.push(i);
            level += 1;
        }
        let list = if path.is_empty() { &mut self.list } else { &mut at(&mut self.list, &path).nested };
        let i = list.partition_point(|f| f.end < start);
        let n = list[i..].iter().take_while(|f| f.start <= end).count();
        if n > 0 {
            start = start.min(list[i].start);
            end = end.max(list[i + n - 1].end);
        }
        let nested = list.drain(i..i + n).collect();
        list.insert(i, Fold { start, end, flag: Flag::Open, nested });
        path.push(i);
        // Closed even where 'foldlevel' would open it.
        if use_level && !closed && level < fdl {
            self.set_manual(start, false, false, fdl);
        }
        at(&mut self.list, &path).flag = Flag::Closed;
    }

    /// Vim's `deleteFold` of manual folds: at each line of `start..=end`,
    /// the innermost fold, or the closed one there. Without `recursive`,
    /// the folds in it take its place. False when there was none.
    pub fn delete(&mut self, opt: &WinOpts, start: usize, end: usize, recursive: bool) -> bool {
        let (mut l, mut did) = (start, false);
        while l <= end {
            let (mut path, mut level, mut use_level) = (Vec::new(), 0, false);
            let mut list = &self.list;
            while let Some(f) = find(list, l) {
                path.push(list.partition_point(|g| g.end < l));
                if is_closed(f, opt, level, &mut use_level) {
                    break;
                }
                list = &f.nested;
                level += 1;
            }
            let Some((&i, up)) = path.split_last() else {
                l += 1;
                continue;
            };
            let list = if up.is_empty() { &mut self.list } else { &mut at(&mut self.list, up).nested };
            let f = list.remove(i);
            l = f.end + 1;
            if !recursive {
                let by_level = f.flag == Flag::Level;
                for (k, mut n) in f.nested.into_iter().enumerate() {
                    if by_level {
                        n.flag = Flag::Level;
                    }
                    list.insert(i + k, n);
                }
            }
            did = true;
        }
        did
    }
}

/// Vim's `foldMarkAdjust`, lines from 0: lines `line1..=line2` were
/// deleted (`amount` None) or moved by `amount`, and the lines after
/// `line2` moved by `after`. `insert`: a line added in Insert mode, which
/// joins the fold of the line above it.
fn mark_adjust(list: &mut Vec<Fold>, mut line1: isize, mut line2: isize, amount: Option<isize>, after: isize, insert: bool) {
    // When only some of the lines go, only those lose their folds.
    if amount.is_none() && line2 >= line1 && line2 - line1 >= -after {
        line2 = line1 - after - 1;
    }
    let insert = insert && amount == Some(1) && line2 == isize::MAX;
    if insert {
        line1 -= 1;
    }
    adjust(list, line1, line2, amount, after, if insert { line1 + 1 } else { line1 });
}

/// Vim's `foldMarkAdjustRecurse`, with the lines of nested folds counted
/// from the top of the buffer (Vim counts them from the fold's start).
fn adjust(list: &mut Vec<Fold>, line1: isize, line2: isize, amount: Option<isize>, after: isize, top: isize) {
    let mut i = 0;
    while i < list.len() {
        let f = &mut list[i];
        let (s, e) = (f.start as isize, f.end as isize);
        if e < line1 {
            // Above the lines.
        } else if s > line2 {
            if after == 0 {
                break;
            }
            shift(f, after);
        } else if s >= top && e <= line2 {
            // All in the lines.
            match amount {
                None => {
                    list.remove(i);
                    continue;
                }
                Some(a) => shift(f, a),
            }
        } else if s < top {
            // Holds the first line.
            adjust(&mut f.nested, line1, line2, amount, after, top);
            f.end = if e > line2 { e + after } else { amount.map_or(line1 - 1, |a| e + a) } as usize;
        } else {
            // Holds the last line, starts in the lines.
            adjust(&mut f.nested, line1, line2, amount, after, top);
            f.start = amount.map_or(line1, |a| s + a) as usize;
            f.end = (e + after) as usize;
        }
        i += 1;
    }
}

fn shift(f: &mut Fold, d: isize) {
    f.start = (f.start as isize + d) as usize;
    f.end = (f.end as isize + d) as usize;
    for n in &mut f.nested {
        shift(n, d);
    }
}

impl Editor {
    /// The active window's folds, up to date (manual ones with the edits
    /// made so far, as in the middle of `:normal`).
    fn manual_folds(&mut self) -> &mut crate::window::Window {
        self.fold_sync();
        let i = self.win_idx(self.win);
        if self.wins[i].folds.follows() && self.buf().changes.as_ref().is_some_and(|c| !c.is_empty()) {
            self.sync_other_views();
        }
        &mut self.wins[i]
    }

    /// 'foldmethod' lets `zf` and `zd` make and delete folds (Vim's
    /// `foldManualAllowed`).
    pub(crate) fn folds_by_hand(&self) -> bool {
        matches!(self.wins[self.win_idx(self.win)].opt.foldmethod.as_str(), "manual" | "marker")
    }

    /// `zf`, `zF`, `:fold`: a fold of lines `a..=z` (Vim's E350 when
    /// 'foldmethod' makes the folds).
    pub(crate) fn fold_create(&mut self, a: usize, z: usize) {
        match self.manual_folds().opt.foldmethod.clone().as_str() {
            "manual" => {
                let w = self.manual_folds();
                let fdl = w.opt.foldlevel;
                w.folds.create(a.min(z), a.max(z), fdl);
                // From now on the folds follow the edits.
                self.bufm().changes.get_or_insert_with(Vec::new);
            }
            "marker" => self.fold_add_markers(a, z),
            _ => self.error("E350: Cannot create fold with current 'foldmethod'"),
        }
    }

    /// `zd`, `zD` (`recursive`), in Visual mode over lines `a..=z`.
    pub(crate) fn fold_delete(&mut self, a: usize, z: usize, recursive: bool) {
        let found = match self.manual_folds().opt.foldmethod.clone().as_str() {
            "manual" => {
                let w = self.manual_folds();
                let opt = w.opt.clone();
                w.folds.delete(&opt, a, z, recursive)
            }
            "marker" => self.fold_delete_markers(a, z, recursive),
            _ => return self.error("E351: Cannot delete fold with current 'foldmethod'"),
        };
        if !found {
            self.error("E490: No fold found");
        }
    }

    /// `zE`: no folds left.
    pub(crate) fn fold_erase(&mut self) {
        match self.manual_folds().opt.foldmethod.clone().as_str() {
            "manual" => self.manual_folds().folds.list.clear(),
            "marker" => {
                let last = self.buf().last_line();
                self.fold_delete_markers(0, last, true);
            }
            _ => self.error("E352: Cannot erase folds with current 'foldmethod'"),
        }
    }

    /// `:foldopen[!]`, `:foldclose[!]` (`recurse`) over lines `a..=z`:
    /// Vim's `opFoldRange`, one fold a line.
    pub(crate) fn fold_open_range(&mut self, a: usize, z: usize, opening: bool, recurse: bool) {
        let w = self.manual_folds();
        let fdl = w.opt.foldlevel;
        let (mut l, mut found) = (a, false);
        while l <= z {
            let mut next = l;
            if opening && !recurse {
                next = w.folds.closed_at(&w.opt, l).map_or(l, |f| f.1);
            }
            found |= w.folds.set_manual(l, opening, recurse, fdl).0;
            if !opening && !recurse {
                next = w.folds.closed_at(&w.opt, l).map_or(l, |f| f.1);
            }
            l = next + 1;
        }
        if !found {
            self.error("E490: No fold found");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        let b = Buffer::from_text("a {{{\nb\nc {{{\nd\ne }}}\nf\ng }}}\nh\ni {{{1\nj\nk {{{2\nl\nm\nn {{{1\no\np }}}1\nq");
        let mut opt = WinOpts { foldmethod: "marker".into(), ..WinOpts::default() };
        let mut f = Folds::default();
        f.update(&b, &opt);
        // `{{{1` after a fold of level 2 ends both.
        let tops: Vec<_> = f.list.iter().map(|x| (x.start, x.end, x.nested.iter().map(|n| (n.start, n.end)).collect::<Vec<_>>())).collect();
        assert_eq!(tops, [(0, 6, vec![(2, 4)]), (8, 12, vec![(10, 12)]), (13, 15, vec![])]);
        assert_eq!(marker_level("x }}}2 {{{", "{{{", "}}}", 3), (3, 1, 2));
        assert_eq!(f.column(&opt, 0, 2), "+ ");
        assert_eq!(f.column(&opt, 7, 2), "  ");
        opt.foldlevel = 2;
        assert_eq!((f.column(&opt, 2, 2), f.column(&opt, 3, 1), f.column(&opt, 3, 2)), ("│-".into(), "2".into(), "││".into()));
        for (fmr, fdc, ok) in [("[,]", "auto:3", true), ("[", "0", false), ("[,", "0", false), ("{{{,}}}", "10", false), ("{{{,}}}", "auto:0", false)] {
            let o = WinOpts { foldmarker: fmr.into(), foldcolumn: fdc.into(), ..WinOpts::default() };
            assert_eq!(check_opts(&o).is_ok(), ok, "{fmr} {fdc}");
        }
    }

    fn folds(text: &str) -> (Buffer, Folds, WinOpts) {
        let mut b = Buffer::from_text(text);
        b.opt.shiftwidth = 2;
        let opt = WinOpts { foldmethod: "indent".into(), ..WinOpts::default() };
        let mut f = Folds::default();
        f.update(&b, &opt);
        (b, f, opt)
    }

    /// Manual folds (stage 2): made, nested, deleted, and moved with edits.
    #[test]
    fn manual_folds() {
        let text: String = (1..=15).map(|i| format!("line {i}\n")).collect();
        let run = |keys: &str| {
            let mut e = Editor::new();
            e.bufs[0] = Buffer::from_text(&text);
            e.feed_str(keys);
            e.closed_folds()
        };
        assert_eq!(run("jzfj"), [(1, 2)]);
        assert_eq!(run("jzfjggOx<Esc>"), [(2, 3)]);
        assert_eq!(run("jzfjzojyyp:%foldc<CR>"), [(1, 2)]);
        assert_eq!(run("jzfjzojyypu:%foldc<CR>"), [(1, 2)]);
        assert_eq!(run("jzfjzojA<CR>x<Esc>zc"), [(1, 3)]);
        assert_eq!(run("jzfjzfjzo"), [(1, 2)]);
        assert_eq!(run("jzfjzfjzd"), [(1, 2)]);
        assert_eq!(run("jzfjjjzfjzE"), []);
        assert_eq!(run("jzf3jzojjdd:%foldc<CR>"), [(1, 3)]);
        assert_eq!(run("jzfjdd"), []);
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
