//! Windows: several views onto buffers, arranged by a layout tree.
//!
//! The *active* window's view state (cursor, desired column, scroll offsets)
//! lives in its `Buffer` (`cursor`, `want_col`, `want_dirty`, `top`, `left`),
//! so the editing code keeps working on `self.buf()` unchanged. Every other
//! window keeps its own copy in `Window::view`; switching windows swaps them
//! (`save_view` / `load_view`). A side effect matches Vim: a buffer that is
//! left with `:bnext` remembers where its cursor was.
//!
//! The layout is a tree like Vim's frames. A `vertical` split places its
//! children side by side (`:vsplit`); otherwise they are stacked (`:split`).
//! Each leaf's rectangle includes its status line (bottom row) and, unless it
//! touches the right edge of the screen, a separator column on its right.

use crate::buffer::{char_width, Buffer, Pos};
use crate::editor::Editor;
use crate::settings::{Opt, Options, Settings};
use crate::wrap;

/// Per-window view of a buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub cursor: Pos,
    pub want_col: usize,
    pub want_dirty: bool,
    pub top: usize,
    pub left: usize,
    pub skip: usize,
}

impl View {
    pub fn of(b: &Buffer) -> View {
        View { cursor: b.cursor, want_col: b.want_col, want_dirty: b.want_dirty, top: b.top, left: b.left, skip: b.skip }
    }

    pub fn apply(self, b: &mut Buffer) {
        b.cursor = self.cursor;
        b.want_col = self.want_col;
        b.want_dirty = self.want_dirty;
        b.top = self.top;
        b.left = self.left;
        b.skip = self.skip;
    }

    /// Keep the cursor inside the buffer (Normal-mode rules). Needed for
    /// windows whose buffer was changed from another window.
    pub fn clamp(&mut self, b: &Buffer) {
        let last = b.last_line();
        self.cursor.line = self.cursor.line.min(last);
        self.cursor.col = self.cursor.col.min(b.line_len(self.cursor.line).saturating_sub(1));
        self.top = self.top.min(last);
    }

    /// Scroll so the cursor is visible in a text area of `h` rows and `tw`
    /// columns (gutter excluded), keeping `scrolloff` lines of context.
    /// `closed`: the window's closed folds (#61), each one row.
    #[allow(clippy::too_many_arguments)]
    pub fn scroll_into_view(&mut self, b: &Buffer, h: usize, tw: usize, scrolloff: usize, ts: usize, wrap: bool, closed: &[(usize, usize)]) {
        if wrap {
            self.left = 0;
            return self.scroll_wrapped(b, h.max(1), tw.max(2), scrolloff, ts, closed, true);
        }
        let h = h.max(1);
        let tw = tw.max(1);
        let line = self.cursor.line;
        if closed.is_empty() {
            self.skip = 0;
            let so = scrolloff.min((h - 1) / 2);
            let last = b.last_line();
            if line < self.top + so {
                self.top = line.saturating_sub(so);
            }
            let want_bottom = (line + so).min(last);
            if want_bottom >= self.top + h {
                self.top = want_bottom + 1 - h;
            }
            self.top = self.top.min(last);
        } else {
            // Counted in rows, as with 'wrap', a row a line.
            self.scroll_wrapped(b, h, tw.max(2), scrolloff, ts, closed, false);
        }
        let d = b.display_col(line, self.cursor.col, ts);
        let cw = b.char_at(self.cursor).map_or(1, |c| char_width(c, d, ts).max(1));
        if d < self.left {
            self.left = d;
        } else if d + cw > self.left + tw {
            self.left = d + cw - tw;
        }
    }

    /// The other way round: `top` was set (by 'scrollbind'), so the cursor
    /// line moves into the window, `scrolloff` lines from an edge that has
    /// lines beyond it, and goes back to the desired column (Neovim's
    /// `scrollup` / `scrolldown`, then `cursor_correct`).
    pub fn follow_top(&mut self, b: &Buffer, h: usize, tw: usize, scrolloff: usize, ts: usize, wrap: bool) {
        let h = h.max(1);
        let so = scrolloff.min((h - 1) / 2);
        let last = b.last_line();
        self.top = self.top.min(last);
        self.skip = 0;
        let bottom = if wrap {
            let rows = |l: usize| wrap::rows(b, l, tw.max(2), ts);
            let (mut bottom, mut used) = (self.top, rows(self.top));
            while bottom < last && used + rows(bottom + 1) <= h {
                bottom += 1;
                used += rows(bottom);
            }
            bottom
        } else {
            (self.top + h - 1).min(last)
        };
        let lo = if self.top == 0 { 0 } else { (self.top + so).min(bottom) };
        let hi = if bottom == last { last } else { bottom.saturating_sub(so).max(self.top) };
        let line = self.cursor.line.max(lo).min(hi);
        if line != self.cursor.line {
            self.cursor.line = line;
            self.cursor.col = b.col_for_display(line, self.want_col, ts);
        }
        self.clamp(b);
    }
}

/// The options Vim keeps per window that kiri keeps per window too (the
/// others, such as 'number' and 'wrap', are still global in `Settings`).
/// `Settings::win` has the global values: what a window starts with when
/// it does not copy the window it was split from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinOpts {
    /// Scroll together with the other windows of the tab page that have it.
    pub scrollbind: bool,
    /// Keep the cursor on the same line as the other windows that have it.
    pub cursorbind: bool,
    /// Diff mode (#15, `builtin::diffview`): shown against the other
    /// window of the tab page that has it.
    pub diff: bool,
    /// Folding (#61, `fold.rs`): "indent" and "marker" make folds; the
    /// other values are taken and make none yet.
    pub foldmethod: String,
    pub foldenable: bool,
    pub foldlevel: usize,
    pub foldignore: String,
    pub foldminlines: usize,
    pub foldnestmax: usize,
    /// The start and end markers, "{{{,}}}".
    pub foldmarker: String,
    /// "0" to "9" cells, or "auto" / "auto:N" (`fold::column_width`).
    pub foldcolumn: String,
    /// Keep this window's height (width) when windows are made equal
    /// (#175): the input line of #91 and the quickfix window have it.
    pub winfixheight: bool,
    pub winfixwidth: bool,
}

impl Default for WinOpts {
    fn default() -> Self {
        WinOpts {
            scrollbind: false,
            cursorbind: false,
            diff: false,
            foldmethod: "manual".into(),
            foldenable: true,
            foldlevel: 0,
            foldignore: "#".into(),
            foldminlines: 1,
            foldnestmax: 20,
            foldmarker: "{{{,}}}".into(),
            foldcolumn: "0".into(),
            winfixheight: false,
            winfixwidth: false,
        }
    }
}

impl WinOpts {
    /// Whether `name` (full or short) is one of these.
    pub fn is_local(name: &str) -> bool {
        matches!(
            name,
            "scrollbind" | "scb" | "cursorbind" | "crb" | "diff" | "foldmethod" | "fdm" | "foldenable" | "fen" | "foldlevel" | "fdl" | "foldignore" | "fdi" | "foldminlines" | "fml" | "foldnestmax" | "fdn" | "foldmarker" | "fmr" | "foldcolumn" | "fdc"
                | "winfixheight" | "wfh" | "winfixwidth" | "wfw"
        )
    }
}

impl Options for WinOpts {
    fn opt(&mut self, name: &str) -> Option<(&'static str, Opt<'_>)> {
        Some(match name {
            "scrollbind" | "scb" => ("scrollbind", Opt::Bool(&mut self.scrollbind)),
            "cursorbind" | "crb" => ("cursorbind", Opt::Bool(&mut self.cursorbind)),
            "diff" => ("diff", Opt::Bool(&mut self.diff)),
            "foldmethod" | "fdm" => ("foldmethod", Opt::Str(&mut self.foldmethod)),
            "foldenable" | "fen" => ("foldenable", Opt::Bool(&mut self.foldenable)),
            "foldlevel" | "fdl" => ("foldlevel", Opt::Num(&mut self.foldlevel)),
            "foldignore" | "fdi" => ("foldignore", Opt::Str(&mut self.foldignore)),
            "foldminlines" | "fml" => ("foldminlines", Opt::Num(&mut self.foldminlines)),
            "foldnestmax" | "fdn" => ("foldnestmax", Opt::Num(&mut self.foldnestmax)),
            "foldmarker" | "fmr" => ("foldmarker", Opt::Str(&mut self.foldmarker)),
            "foldcolumn" | "fdc" => ("foldcolumn", Opt::Str(&mut self.foldcolumn)),
            "winfixheight" | "wfh" => ("winfixheight", Opt::Bool(&mut self.winfixheight)),
            "winfixwidth" | "wfw" => ("winfixwidth", Opt::Bool(&mut self.winfixwidth)),
            _ => return None,
        })
    }
}

impl View {
    /// `scroll_into_view` with 'wrap': the same, counted in screen rows. The
    /// window starts at the beginning of line `top`, except that a line
    /// taller than the window may be shown from row `skip` (Vim's skipcol).
    /// Without `wrap`, a line is a row; a closed fold is always one.
    #[allow(clippy::too_many_arguments)]
    fn scroll_wrapped(&mut self, b: &Buffer, h: usize, w: usize, scrolloff: usize, ts: usize, closed: &[(usize, usize)], wrap: bool) {
        let so = scrolloff.min((h - 1) / 2);
        let last = b.last_line();
        let rows = |l: usize| crate::fold::rows(closed, l, |l| if wrap { wrap::rows(b, l, w, ts) } else { 1 });
        let fold = |l: usize| crate::fold::lookup(closed, l);
        let (cl, crow) = match fold(self.cursor.line) {
            Some((s, _)) => (s, 0),
            None if wrap => (self.cursor.line, wrap::place(b, self.cursor.line, self.cursor.col, w, ts).0),
            None => (self.cursor.line, 0),
        };
        if let Some((s, _)) = fold(self.top.min(last)) {
            self.top = s;
        }
        // Context that exists: rows above the cursor row, and below it.
        let need_above = {
            let (mut n, mut l) = (crow, cl);
            while n < so && l > 0 {
                l -= 1;
                n += rows(l);
            }
            n.min(so)
        };
        let cl_rows = rows(cl).max(crow + 1);
        let rest = cl_rows - 1 - crow;
        let need_below = {
            let (mut n, mut l) = (rest, cl);
            while n < so && l < last {
                l += 1;
                n += rows(l);
            }
            // Like Vim, a cursor line that fits is shown whole.
            let n = n.min(so);
            if cl_rows <= h { n.max(rest) } else { n }
        };
        self.top = self.top.min(last);
        if rows(self.top) <= h {
            self.skip = 0;
        }
        // Rows from the window's first row down to the cursor row. Every line
        // takes a row at least, so a cursor `h` lines down is below the
        // window without counting (`G` in a long file).
        let dist = if cl < self.top {
            None
        } else if cl - self.top > h && closed.is_empty() {
            Some(usize::MAX / 2)
        } else {
            // (With folds, counted only as far as the window goes; the
            // rows of the top line above `skip` are not in it.)
            let mut before = 0;
            for l in self.top..cl {
                before += rows(l);
                if before > h + self.skip {
                    break;
                }
            }
            (before + crow).checked_sub(self.skip)
        };
        // A cursor line taller than the window is shown from the window's top
        // (Vim), starting no later than needed to show the cursor row.
        let tall = cl_rows > h;
        match dist {
            Some(d) if d >= need_above && d + 1 + need_below <= h && (!tall || cl == self.top) => {}
            Some(d) if d >= need_above => {
                if tall {
                    self.top = cl;
                    self.skip = (crow + 1 + need_below).saturating_sub(h);
                    return;
                }
                // Below the window: the earliest whole line that still
                // shows the cursor row and the context under it.
                let (mut top, mut acc) = (cl, crow);
                while top > 0 && acc + rows(top - 1) + 1 + need_below <= h {
                    top -= 1;
                    acc += rows(top);
                }
                // Not inside a closed fold: past it, which takes no row.
                if let Some((s, e)) = fold(top).filter(|&(s, _)| s != top) {
                    top = if e < cl { e + 1 } else { s };
                }
                self.top = top;
                self.skip = 0;
            }
            _ => {
                // Above the window: the latest whole line with enough rows
                // above the cursor.
                let (mut top, mut acc) = (cl, crow);
                while acc < need_above && top > 0 {
                    top -= 1;
                    acc += rows(top);
                }
                if acc + 1 + need_below > h {
                    // The lines above are too tall to keep as context: start
                    // at the cursor line, from row `skip` if it is taller
                    // than the window itself.
                    // Show as much of a tall line as fits (Neovim): end it at
                    // the bottom unless that would hide the cursor row.
                    self.top = cl;
                    self.skip = if tall { crow.saturating_sub(need_above).min(cl_rows - h) } else { 0 };
                } else {
                    self.top = top;
                    self.skip = 0;
                }
            }
        }
    }
}

pub struct Window {
    pub id: usize,
    /// Index into `Editor::bufs`. Stale for the active window (`Editor::cur`
    /// is authoritative) until `save_view`.
    pub buf: usize,
    /// Stale for the active window (the buffer holds it) until `save_view`.
    pub view: View,
    /// This window's jump list (`CTRL-O`), live for the active one too.
    pub jumps: crate::jumps::JumpList,
    /// The alternate file (`#`, `CTRL-^`): the buffer (`Buffer::id`) this
    /// window showed before.
    pub alt: Option<usize>,
    /// This window's own options, live for the active one too.
    pub opt: WinOpts,
    /// Where 'scrollbind' wants this window's top line, which can be past
    /// either end of its buffer (Vim's `w_scbind_pos`).
    pub scb_pos: isize,
    /// Its folds (#61), live for the active one too.
    pub folds: crate::fold::Folds,
}

impl Window {
    /// The cells of its 'foldcolumn' (#61).
    pub fn fold_width(&self) -> usize {
        crate::fold::column_width(&self.opt, &self.folds)
    }
}

/// Screen rectangle of a window, including its status line and separator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    /// Has a separator column on its right (not at the screen's right edge).
    pub sep: bool,
}

impl Rect {
    pub fn text_h(&self) -> usize {
        self.h.saturating_sub(1)
    }

    pub fn text_w(&self) -> usize {
        self.w.saturating_sub(usize::from(self.sep))
    }
}

#[derive(Clone, Debug)]
enum Node {
    Leaf(usize),
    Split { vertical: bool, kids: Vec<Layout> },
}

/// A frame of the layout tree with its size in cells.
#[derive(Clone, Debug)]
pub struct Layout {
    node: Node,
    w: usize,
    h: usize,
}

/// Smallest leaf: one text cell plus a status line / separator.
const MIN_LEAF: (usize, usize) = (2, 2);

impl Layout {
    pub fn new(id: usize, w: usize, h: usize) -> Layout {
        Layout { node: Node::Leaf(id), w, h }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    fn along(&self, vertical: bool) -> usize {
        if vertical {
            self.w
        } else {
            self.h
        }
    }

    fn min_along(&self, vertical: bool) -> usize {
        let (w, h) = self.min_size();
        if vertical {
            w
        } else {
            h
        }
    }

    fn min_size(&self) -> (usize, usize) {
        match &self.node {
            Node::Leaf(_) => MIN_LEAF,
            Node::Split { vertical, kids } => {
                let ms: Vec<(usize, usize)> = kids.iter().map(|k| k.min_size()).collect();
                let sum_w = ms.iter().map(|m| m.0).sum();
                let sum_h = ms.iter().map(|m| m.1).sum();
                let max_w = ms.iter().map(|m| m.0).max().unwrap_or(0);
                let max_h = ms.iter().map(|m| m.1).max().unwrap_or(0);
                if *vertical {
                    (sum_w, max_h)
                } else {
                    (max_w, sum_h)
                }
            }
        }
    }

    /// Number of windows lined up in the given direction.
    fn count(&self, vertical: bool) -> usize {
        match &self.node {
            Node::Leaf(_) => 1,
            Node::Split { vertical: v, kids } => {
                let it = kids.iter().map(|k| k.count(vertical));
                if *v == vertical {
                    it.sum()
                } else {
                    it.max().unwrap_or(1)
                }
            }
        }
    }

    /// Window ids with their rectangles, in Vim's window order (top-left first).
    pub fn rects(&self) -> Vec<(usize, Rect)> {
        let mut out = Vec::new();
        self.collect(0, 0, self.w, &mut out);
        out
    }

    fn collect(&self, x: usize, y: usize, screen_w: usize, out: &mut Vec<(usize, Rect)>) {
        match &self.node {
            Node::Leaf(id) => out.push((*id, Rect { x, y, w: self.w, h: self.h, sep: x + self.w < screen_w })),
            Node::Split { vertical, kids } => {
                let (mut x, mut y) = (x, y);
                for k in kids {
                    k.collect(x, y, screen_w, out);
                    if *vertical {
                        x += k.w;
                    } else {
                        y += k.h;
                    }
                }
            }
        }
    }

    pub fn ids(&self) -> Vec<usize> {
        self.rects().into_iter().map(|(id, _)| id).collect()
    }

    fn path(&self, id: usize) -> Option<Vec<usize>> {
        match &self.node {
            Node::Leaf(i) => (*i == id).then(Vec::new),
            Node::Split { kids, .. } => kids.iter().enumerate().find_map(|(i, k)| {
                let mut p = k.path(id)?;
                p.insert(0, i);
                Some(p)
            }),
        }
    }

    fn at(&self, path: &[usize]) -> &Layout {
        match (path.split_first(), &self.node) {
            (Some((&i, rest)), Node::Split { kids, .. }) => kids[i].at(rest),
            _ => self,
        }
    }

    fn at_mut(&mut self, path: &[usize]) -> &mut Layout {
        let Some((&i, rest)) = path.split_first() else { return self };
        // Checked first: returning `self` after a conditional mutable borrow
        // of `self.node` is rejected by the borrow checker.
        if !matches!(self.node, Node::Split { .. }) {
            return self;
        }
        match &mut self.node {
            Node::Split { kids, .. } => kids[i].at_mut(rest),
            Node::Leaf(_) => unreachable!(),
        }
    }

    /// Change the size, giving or taking the difference at the last children
    /// (like Vim when the terminal is resized).
    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        let Node::Split { vertical, kids } = &mut self.node else { return };
        let v = *vertical;
        let total = if v { w } else { h };
        let mut sizes: Vec<usize> = kids.iter().map(|k| k.along(v)).collect();
        let sum: usize = sizes.iter().sum();
        if total >= sum {
            if let Some(s) = sizes.last_mut() {
                *s += total - sum;
            }
        } else {
            let mut excess = sum - total;
            for (k, s) in kids.iter().zip(sizes.iter_mut()).rev() {
                let take = excess.min(s.saturating_sub(k.min_along(v)));
                *s -= take;
                excess -= take;
            }
            // The screen is smaller than the minimum: squeeze the last ones.
            for s in sizes.iter_mut().rev() {
                let take = excess.min(*s);
                *s -= take;
                excess -= take;
            }
        }
        for (k, s) in kids.iter_mut().zip(sizes) {
            if v {
                k.resize(s, h);
            } else {
                k.resize(w, s);
            }
        }
    }

    /// Make all windows (about) the same size, like `CTRL-W =`, but for the
    /// windows `fixed` says keep their width (`true`) or height (`false`):
    /// 'winfixwidth' and 'winfixheight' (#175).
    pub fn equalize(&mut self, fixed: &dyn Fn(usize, bool) -> bool) {
        let (w, h) = (self.w, self.h);
        self.equalize_to(w, h, true, None, fixed);
    }

    /// Whether this frame keeps its size along `v` when windows are made
    /// equal (Vim's `frame_fixed_width` / `frame_fixed_height`): a window
    /// that is fixed; of frames lined up along `v`, all of them; of frames
    /// across it, any of them.
    fn fixed_along(&self, v: bool, fixed: &dyn Fn(usize, bool) -> bool) -> bool {
        match &self.node {
            Node::Leaf(id) => fixed(*id, v),
            Node::Split { vertical, kids } if *vertical == v => kids.iter().all(|k| k.fixed_along(v, fixed)),
            Node::Split { kids, .. } => kids.iter().any(|k| k.fixed_along(v, fixed)),
        }
    }

    /// `dir`: equalize only along one direction (`true`: the widths), the
    /// sizes across it kept, as Vim does after closing a window ('eadirection'
    /// "both": the direction of the frame it was in).
    fn equalize_to(&mut self, w: usize, h: usize, right_edge: bool, dir: Option<bool>, fixed: &dyn Fn(usize, bool) -> bool) {
        self.w = w;
        self.h = h;
        let Node::Split { vertical, kids } = &mut self.node else { return };
        let v = *vertical;
        let n = kids.len();
        if dir.is_some_and(|d| d != v) {
            // Not this direction: each keeps its size along it.
            for (i, k) in kids.iter_mut().enumerate() {
                let edge = right_edge && (!v || i == n - 1);
                let (kw, kh) = if v { (k.w, h) } else { (w, k.h) };
                k.equalize_to(kw, kh, edge, dir, fixed);
            }
            return;
        }
        // The fixed frames keep their size; if all are fixed, none is.
        let mut keep: Vec<bool> = kids.iter().map(|k| k.fixed_along(v, fixed)).collect();
        if keep.iter().all(|&k| k) {
            keep = vec![false; n];
        }
        // Every window lined up in this direction costs one status line
        // (stacked) or separator column (side by side), except that a window
        // at the screen's right edge has no separator. The rest is shared out
        // evenly per window, the first ones getting the remainder (Vim gives
        // `:vsplit` of 80 columns 40 + separator + 39).
        let weights: Vec<usize> = kids.iter().zip(&keep).map(|(k, &f)| if f { 0 } else { k.count(v) }).collect();
        let overhead: Vec<usize> = weights
            .iter()
            .enumerate()
            .map(|(i, &c)| if v && right_edge && i == n - 1 { c.saturating_sub(1) } else { c })
            .collect();
        let total = if v { w } else { h };
        let kept: usize = kids.iter().zip(&keep).filter(|(_, &f)| f).map(|(k, _)| k.along(v)).sum();
        let content = total.saturating_sub(kept + overhead.iter().sum::<usize>());
        let wsum: usize = weights.iter().sum::<usize>().max(1);
        let mut sizes: Vec<usize> = weights.iter().map(|&c| content * c / wsum).collect();
        let mut rest = content - sizes.iter().sum::<usize>();
        for (s, _) in sizes.iter_mut().zip(&keep).filter(|(_, &f)| !f) {
            if rest == 0 {
                break;
            }
            *s += 1;
            rest -= 1;
        }
        for (i, k) in kids.iter_mut().enumerate() {
            let s = if keep[i] { k.along(v) } else { sizes[i] + overhead[i] };
            let edge = right_edge && (!v || i == n - 1);
            if v {
                k.equalize_to(s, h, edge, dir, fixed);
            } else {
                k.equalize_to(w, s, edge, dir, fixed);
            }
        }
    }

    /// Split window `target`, adding window `new` after (below / right of) it
    /// or before it. All windows are then made equal (Vim's 'equalalways'),
    /// but for the `fixed` ones.
    pub fn split(&mut self, target: usize, new: usize, vertical: bool, after: bool, fixed: &dyn Fn(usize, bool) -> bool) -> Result<(), String> {
        let path = self.path(target).ok_or("E957: Invalid window number")?;
        let mut next = self.clone();
        let leaf = Layout::new(new, 0, 0);
        let pair = |old: Layout, leaf: Layout| {
            let (w, h) = (old.w, old.h);
            let kids = if after { vec![old, leaf] } else { vec![leaf, old] };
            Layout { node: Node::Split { vertical, kids }, w, h }
        };
        match path.split_last() {
            None => next = pair(next, leaf),
            Some((&last, parent)) => {
                let p = next.at_mut(parent);
                if let Node::Split { vertical: pv, kids } = &mut p.node {
                    if *pv == vertical {
                        kids.insert(last + usize::from(after), leaf);
                    } else {
                        let old = kids[last].clone();
                        kids[last] = pair(old, leaf);
                    }
                }
            }
        }
        let (mw, mh) = next.min_size();
        if mw > self.w || mh > self.h {
            return Err("E36: Not enough room".into());
        }
        next.equalize(fixed);
        *self = next;
        Ok(())
    }

    /// Add window `new` along a whole edge of the screen (Vim's `:topleft`
    /// and `:botright`): before (left / top) or after everything else,
    /// `size` cells wide (high), its separator or status line included. The
    /// other windows keep their sizes as far as they can.
    pub fn split_edge(&mut self, new: usize, vertical: bool, after: bool, size: usize) -> Result<(), String> {
        let (w, h) = (self.w, self.h);
        let size = size.max(if vertical { MIN_LEAF.0 } else { MIN_LEAF.1 });
        if self.along(vertical) < size + self.min_along(vertical) {
            return Err("E36: Not enough room".into());
        }
        let mut rest = self.clone();
        let leaf = if vertical {
            rest.resize(w - size, h);
            Layout::new(new, size, h)
        } else {
            rest.resize(w, h - size);
            Layout::new(new, w, size)
        };
        let kids = match rest.node {
            Node::Split { vertical: v, mut kids } if v == vertical => {
                kids.insert(if after { kids.len() } else { 0 }, leaf);
                kids
            }
            _ if after => vec![rest, leaf],
            _ => vec![leaf, rest],
        };
        *self = Layout { node: Node::Split { vertical, kids }, w, h };
        Ok(())
    }

    /// Remove window `id` (never the last one) and equalize the windows in
    /// the direction of the frame it was in, the sizes across it kept (Vim:
    /// closing a window beside the others evens out the widths only), but for
    /// the `fixed` ones (#175).
    pub fn remove(&mut self, id: usize, fixed: &dyn Fn(usize, bool) -> bool) {
        let Some(path) = self.path(id) else { return };
        let Some((&last, parent)) = path.split_last() else { return };
        let p = self.at_mut(parent);
        let mut dir = None;
        let only = match &mut p.node {
            Node::Split { kids, vertical } => {
                dir = Some(*vertical);
                kids.remove(last);
                if kids.len() == 1 {
                    kids.pop()
                } else {
                    None
                }
            }
            Node::Leaf(_) => None,
        };
        if let Some(only) = only {
            p.node = only.node;
        }
        self.normalize();
        let (w, h) = (self.w, self.h);
        self.equalize_to(w, h, true, dir, fixed);
    }

    /// Merge a split into its parent when both go the same direction.
    fn normalize(&mut self) {
        let Node::Split { vertical, kids } = &mut self.node else { return };
        let v = *vertical;
        let mut out = Vec::with_capacity(kids.len());
        for mut k in kids.drain(..) {
            k.normalize();
            match k.node {
                Node::Split { vertical: kv, kids: kk } if kv == v => out.extend(kk),
                node => out.push(Layout { node, w: k.w, h: k.h }),
            }
        }
        *kids = out;
    }

    /// Set the size of window `id` along one direction (its frame size, i.e.
    /// including the status line or separator), taking the room from the
    /// windows after it first, then from those before it (like Vim).
    pub fn set_win_size(&mut self, id: usize, vertical: bool, want: usize) {
        let Some(path) = self.path(id) else { return };
        // The nearest split in this direction; between it and the window
        // there are only perpendicular splits, which share the same size.
        let Some(d) = (0..path.len())
            .rev()
            .find(|&d| matches!(&self.at(&path[..d]).node, Node::Split { vertical: v, .. } if *v == vertical))
        else {
            return;
        };
        let p = self.at_mut(&path[..d]);
        let (pw, ph) = (p.w, p.h);
        let Node::Split { kids, .. } = &mut p.node else { return };
        let i = path[d];
        let n = kids.len();
        let mut sizes: Vec<usize> = kids.iter().map(|k| k.along(vertical)).collect();
        let mins: Vec<usize> = kids.iter().map(|k| k.min_along(vertical)).collect();
        let total: usize = sizes.iter().sum();
        let others_min: usize = mins.iter().enumerate().filter(|&(j, _)| j != i).map(|(_, m)| m).sum();
        if total < others_min + mins[i] {
            return;
        }
        let want = want.clamp(mins[i], total - others_min);
        let cur = sizes[i];
        sizes[i] = want;
        if want > cur {
            let mut need = want - cur;
            for j in (i + 1..n).chain((0..i).rev()) {
                let take = need.min(sizes[j] - mins[j]);
                sizes[j] -= take;
                need -= take;
            }
        } else if want < cur {
            let j = if i + 1 < n { i + 1 } else { i - 1 };
            sizes[j] += cur - want;
        }
        for (k, s) in kids.iter_mut().zip(sizes) {
            if vertical {
                k.resize(s, ph);
            } else {
                k.resize(pw, s);
            }
        }
    }
}

/// Which of `wins` keep their width (`true`) or height (`false`) when
/// windows are made equal: 'winfixwidth', 'winfixheight' (#175).
pub fn fixed_sizes(wins: &[Window]) -> impl Fn(usize, bool) -> bool + '_ {
    move |id, vertical| wins.iter().find(|w| w.id == id).is_some_and(|w| if vertical { w.opt.winfixwidth } else { w.opt.winfixheight })
}

/// Whether the signs of buffer `b` are drawn ('signcolumn').
#[cfg(feature = "quickfix")]
pub fn shows_signs(b: &Buffer, set: &Settings) -> bool {
    match set.signcolumn.as_str() {
        "yes" => true,
        "no" => false,
        #[cfg(feature = "lsp")]
        _ if !b.diags.is_empty() => true,
        _ => !b.signs.is_empty(),
    }
}

/// The kind of the sign on line `l` of buffer `b` (`E`, `W`, `I`, and `H`
/// for a hint of a language server): the more severe of the quickfix
/// entry's and the diagnostics'.
#[cfg(feature = "quickfix")]
pub fn sign_at(b: &Buffer, l: usize) -> Option<char> {
    let qf = b.signs.iter().find(|s| s.line == l).map(|s| s.kind);
    #[cfg(feature = "lsp")]
    if let Some(d) = b.diags.iter().filter(|d| d.line == l).map(|d| d.kind).min_by_key(|k| "EWIH".find(*k)) {
        return Some(qf.filter(|k| "EWIH".find(*k) <= "EWIH".find(d)).unwrap_or(d));
    }
    qf
}

/// Without the quickfix feature there are no signs: the column is there
/// for 'showmarks' only.
#[cfg(not(feature = "quickfix"))]
pub fn shows_signs(_: &Buffer, _: &Settings) -> bool {
    false
}

#[cfg(not(feature = "quickfix"))]
pub fn sign_at(_: &Buffer, _: usize) -> Option<char> {
    None
}

/// Width of the gutter of a window that shows buffer `b`, with `fdc` cells
/// of 'foldcolumn' (`Window::fold_width`) on its left.
pub fn gutter_width(b: &Buffer, set: &Settings, fdc: usize) -> usize {
    // The sign column and 'showmarks' share two cells before the numbers:
    // a sign or a mark, and a blank.
    let marks = fdc + if set.showmarks || shows_signs(b, set) { 2 } else { 0 };
    if set.number || set.relativenumber {
        let mut n = b.line_count();
        let mut digits = 1;
        while n >= 10 {
            n /= 10;
            digits += 1;
        }
        marks + digits.max(3) + 1
    } else {
        marks
    }
}

impl Editor {
    pub(crate) fn win_idx(&self, id: usize) -> usize {
        self.wins.iter().position(|w| w.id == id).expect("window id is valid")
    }

    pub fn win_rect(&self, id: usize) -> Rect {
        self.rects().into_iter().find(|&(i, _)| i == id).map(|(_, r)| r).unwrap_or_default()
    }

    /// Buffer index and view of window `id`.
    pub fn win_state(&self, id: usize) -> (usize, View) {
        if id == self.win {
            (self.cur, View::of(self.buf()))
        } else {
            let w = &self.wins[self.win_idx(id)];
            (w.buf, w.view)
        }
    }

    /// Move inactive windows' views along with the edits recorded in their
    /// buffers, and start recording for every buffer such a window shows.
    pub(crate) fn sync_other_views(&mut self) {
        let active = self.win;
        for bi in 0..self.bufs.len() {
            let Some(log) = self.bufs[bi].changes.take() else { continue };
            if log.is_empty() {
                continue;
            }
            let b = &self.bufs[bi];
            // (The windows of the other tab pages too.)
            let others = self.wins.iter_mut().filter(|w| w.id != active).chain(self.tabs.iter_mut().flat_map(|t| t.wins.iter_mut()));
            for w in others.filter(|w| w.buf == bi) {
                // `None` (whole text replaced) cannot be mapped: just clamp.
                for c in log.iter().flatten() {
                    w.view.cursor = c.shift(w.view.cursor);
                    w.view.top = c.shift(Pos::new(w.view.top, 0)).line;
                }
                w.view.clamp(b);
            }
            let id = b.id;
            // Manual folds (#61), the active window's too.
            let cur = self.cur;
            for w in self.wins.iter_mut().chain(self.tabs.iter_mut().flat_map(|t| t.wins.iter_mut())) {
                if (if w.id == active { cur } else { w.buf }) == bi && w.folds.follows() {
                    for c in log.iter().flatten() {
                        w.folds.follow(c);
                    }
                }
            }
            for c in log.iter().flatten() {
                self.shift_jumps(id, c);
            }
        }
        for w in self.wins.iter().filter(|w| w.id != active).chain(self.tabs.iter().flat_map(|t| t.wins.iter())) {
            self.bufs[w.buf].changes.get_or_insert_with(Vec::new);
        }
        let cur = self.cur;
        for w in self.wins.iter_mut().chain(self.tabs.iter_mut().flat_map(|t| t.wins.iter_mut())) {
            let bi = if w.id == active { cur } else { w.buf };
            w.folds.forget_other(self.bufs[bi].id);
            if w.folds.follows() {
                self.bufs[bi].changes.get_or_insert_with(Vec::new);
            }
        }
        // The jump lists and file marks follow their buffers' edits too.
        let ids = self.jump_buffers();
        for b in self.bufs.iter_mut().filter(|b| ids.binary_search(&b.id).is_ok()) {
            b.changes.get_or_insert_with(Vec::new);
        }
    }

    /// Copy the active window's buffer and view (held by the buffer) into it.
    pub(crate) fn save_view(&mut self) {
        // Edits so far were made from this window: apply them to the others
        // before it becomes one of them.
        self.sync_other_views();
        let v = View::of(self.buf());
        let (cur, i) = (self.cur, self.win_idx(self.win));
        self.wins[i].buf = cur;
        self.wins[i].view = v;
    }

    /// Make `self.win`'s buffer current and move its view into the buffer.
    pub(crate) fn load_view(&mut self) {
        let w = &self.wins[self.win_idx(self.win)];
        let (bi, mut v) = (w.buf, w.view);
        v.clamp(&self.bufs[bi]);
        self.cur = bi;
        v.apply(&mut self.bufs[bi]);
    }

    /// After the layout or the active window changed: take the active
    /// window's text size and keep every window's cursor in view.
    pub(crate) fn sync_layout(&mut self) {
        self.sync_other_views();
        let so = self.set.scrolloff;
        for (id, r) in self.layout.rects() {
            if id == self.win {
                self.text_height = r.text_h().max(1);
                self.width = r.text_w().max(1);
                continue;
            }
            let i = self.win_idx(id);
            let b = &self.bufs[self.wins[i].buf];
            let mut v = self.wins[i].view;
            v.clamp(b);
            v.scroll_into_view(b, r.text_h(), r.text_w().saturating_sub(gutter_width(b, &self.set, self.wins[i].fold_width())), so, b.opt.tabstop, self.set.wrap, &self.wins[i].folds.closed_list(&self.wins[i].opt));
            self.wins[i].view = v;
        }
        self.scroll_to_cursor();
    }

    /// The terminal size changed (or was first known).
    pub fn resize(&mut self, width: usize, height: usize) {
        #[cfg(feature = "tabzoom")]
        let before = self.screen;
        self.screen = (width.max(1), height.max(2));
        // After the Ghostty zoom (#119): whether it went the way asked.
        #[cfg(feature = "tabzoom")]
        if self.screen != before {
            crate::builtin::tabzoom::resized(self);
        }
        self.relayout();
    }

    pub fn goto_win(&mut self, id: usize) {
        if id == self.win || !self.wins.iter().any(|w| w.id == id) {
            return;
        }
        self.save_view();
        self.prev_win = Some(self.win);
        self.win = id;
        self.load_view();
        self.sync_layout();
    }

    /// Split the active window. The new window shows `buf` (default: the same
    /// buffer, with the same view) and becomes active. `size` is its height
    /// (or width) in text cells.
    pub fn split_window(&mut self, vertical: bool, buf: Option<usize>, size: Option<usize>) -> Result<(), String> {
        // The input line of a Ghostty grid's cell is its kiri's one window (#103).
        #[cfg(feature = "ghostty")]
        if self.ghostty.grid.peer.is_some() {
            return Err("the input line of a cell has one window: split in the editing kiri".into());
        }
        let after = if vertical { self.set.splitright } else { self.set.splitbelow };
        let id = self.next_win;
        self.layout.split(self.win, id, vertical, after, &fixed_sizes(&self.wins))?;
        self.next_win += 1;
        self.save_view();
        let cur = &self.wins[self.win_idx(self.win)];
        let (bi, view) = match buf {
            Some(i) if i != cur.buf => (i, View::of(&self.bufs[i])),
            _ => (cur.buf, cur.view),
        };
        // The new window starts with a copy of the jump list (Vim), and of
        // the options when it shows the same buffer (others get the global
        // values, as `:new` does in Neovim).
        let (jumps, alt) = (cur.jumps.clone(), cur.alt);
        let opt = if bi == cur.buf { cur.opt.clone() } else { self.set.win.clone() };
        // The folds too, open and closed as they are (Vim's `copyFoldingState`).
        let folds = if bi == cur.buf { cur.folds.clone() } else { Default::default() };
        self.wins.push(Window { id, buf: bi, view, jumps, alt, opt, scb_pos: view.top as isize, folds });
        self.prev_win = Some(self.win);
        self.win = id;
        self.load_view();
        if let Some(n) = size {
            self.resize_window(vertical, n);
        }
        self.sync_layout();
        Ok(())
    }

    /// Close window `id`. Focus goes to the previous window if it still
    /// exists, otherwise to the window that was before it in order.
    pub fn close_window(&mut self, id: usize) -> Result<(), String> {
        if self.wins.len() == 1 {
            // The last window of a tab page takes the tab page with it.
            if self.tabs.len() > 1 && id == self.win {
                return self.tab_close(self.tab);
            }
            return Err("E444: Cannot close last window".into());
        }
        self.save_view();
        let order = self.layout.ids();
        let pos = order.iter().position(|&i| i == id).unwrap_or(0);
        self.layout.remove(id, &fixed_sizes(&self.wins));
        let i = self.win_idx(id);
        self.wins.remove(i);
        if self.prev_win == Some(id) {
            self.prev_win = None;
        }
        if id == self.win {
            let fallback = if pos > 0 { order[pos - 1] } else { order[1] };
            self.win = self.prev_win.take().unwrap_or(fallback);
            self.load_view();
        }
        self.sync_layout();
        #[cfg(feature = "git")]
        crate::builtin::git::window_closed(self, id);
        Ok(())
    }

    /// 'scrollbind', after each command (Vim's `do_check_scrollbind`, with
    /// the default 'scrollopt' "ver,jump"). When the active window has it
    /// and its top line moved, the other windows of the tab page that have
    /// it move by as many lines. On coming to such a window from another,
    /// the others first move back by what this one could not follow past
    /// the ends of its buffer.
    pub(crate) fn check_scrollbind(&mut self) {
        let b = self.buf();
        let now = (self.win, b.id, b.top);
        let i = self.win_idx(self.win);
        if self.wins[i].opt.scrollbind {
            let diff = match self.scb_last {
                Some((w, id, top)) if w == now.0 => if id == now.1 { now.2 as isize - top as isize } else { 0 },
                _ => now.2 as isize - self.wins[i].scb_pos,
            };
            if diff != 0 {
                self.scroll_bound(diff);
            }
            self.wins[i].scb_pos = now.2 as isize;
        }
        self.scb_last = Some(now);
    }

    /// Move the top line of the other 'scrollbind' windows by `diff` lines;
    /// their cursors stay in view.
    fn scroll_bound(&mut self, diff: isize) {
        let (so, wrap) = (self.set.scrolloff, self.set.wrap);
        let in_diff = cfg!(feature = "diff") && self.wins[self.win_idx(self.win)].opt.diff;
        for (id, r) in self.layout.rects() {
            let i = self.win_idx(id);
            let w = &mut self.wins[i];
            // Two diff windows scroll through the diff (`diffview::scrolled`).
            if id == self.win || !w.opt.scrollbind || (in_diff && w.opt.diff) {
                continue;
            }
            w.scb_pos += diff;
            let b = &self.bufs[w.buf];
            w.view.top = w.scb_pos.clamp(0, b.last_line() as isize) as usize;
            let tw = r.text_w().saturating_sub(gutter_width(b, &self.set, w.fold_width()));
            w.view.follow_top(b, r.text_h(), tw, so, b.opt.tabstop, wrap);
        }
    }

    /// 'cursorbind', after each command (Vim's `do_check_cursorbind`): the
    /// other windows of the tab page that have it put their cursor on the
    /// same line (in diff mode, the line across from it), column and desired
    /// column.
    pub(crate) fn check_cursorbind(&mut self) {
        // After a whole command only (not after the `d` of `dp`).
        if self.mode == crate::editor::Mode::Command || !self.pending.is_empty() {
            return;
        }
        #[cfg(feature = "diff")]
        if std::mem::take(&mut self.diff.skip_bind) {
            return;
        }
        if !self.wins[self.win_idx(self.win)].opt.cursorbind {
            return;
        }
        let (cur, want) = (self.buf().cursor, self.buf().want_col);
        for i in 0..self.wins.len() {
            let id = self.wins[i].id;
            if id == self.win || !self.wins[i].opt.cursorbind {
                continue;
            }
            #[cfg(feature = "diff")]
            let line = crate::builtin::diffview::corresponding(self, id, cur.line);
            #[cfg(not(feature = "diff"))]
            let line = cur.line;
            let b = &self.bufs[self.wins[i].buf];
            let mut v = self.wins[i].view;
            v.cursor = Pos::new(line.min(b.last_line()), cur.col);
            (v.want_col, v.want_dirty) = (want, false);
            v.clamp(b);
            // Only scroll when 'scrollbind' has not done it.
            if !self.wins[i].opt.scrollbind {
                let r = self.win_rect(id);
                v.scroll_into_view(b, r.text_h(), r.text_w().saturating_sub(gutter_width(b, &self.set, self.wins[i].fold_width())), self.set.scrolloff, b.opt.tabstop, self.set.wrap, &self.wins[i].folds.closed_list(&self.wins[i].opt));
            }
            self.wins[i].view = v;
        }
    }

    /// `:only`: close every other window.
    pub fn only_window(&mut self) {
        self.save_view();
        let id = self.win;
        self.wins.retain(|w| w.id == id);
        self.prev_win = None;
        let (w, h) = self.layout_size();
        self.layout = Layout::new(id, w, h);
        self.sync_layout();
    }

    /// `:quit` for the active window: close it, or quit when it is the last.
    pub(crate) fn quit_window(&mut self, bang: bool) -> Result<(), String> {
        if self.wins.len() > 1 {
            self.close_window(self.win)
        } else if self.tabs.len() > 1 {
            // The last window of a tab page closes the tab page.
            self.tab_close(self.tab)
        } else {
            self.check_quit(bang)
        }
    }

    /// Delete buffer `i`: windows showing it are closed; if that would close
    /// them all, the remaining one switches to a neighbouring buffer.
    pub(crate) fn delete_buffer(&mut self, i: usize) {
        self.save_view();
        #[cfg(feature = "brainfog")]
        crate::builtin::brainfog::closed(self, &[i]);
        let showing: Vec<usize> = self.wins.iter().filter(|w| w.buf == i).map(|w| w.id).collect();
        for id in showing {
            if self.wins.len() > 1 {
                let _ = self.close_window(id);
            }
        }
        self.save_view();
        self.bufs.remove(i);
        if self.bufs.is_empty() {
            self.bufs.push(self.empty_buffer());
        }
        let n = self.bufs.len();
        // In the other tab pages its windows stay, on a neighbouring buffer
        // (Vim closes them).
        let views: Vec<View> = self.bufs.iter().map(View::of).collect();
        for w in self.tabs.iter_mut().flat_map(|t| t.wins.iter_mut()) {
            if w.buf == i {
                w.buf = i.min(n - 1);
                w.view = views[w.buf];
            } else if w.buf > i {
                w.buf -= 1;
            }
        }
        for w in &mut self.wins {
            if w.buf == i {
                w.buf = i.min(n - 1);
                w.view = View::of(&self.bufs[w.buf]);
            } else if w.buf > i {
                w.buf -= 1;
            }
        }
        self.load_view();
        self.sync_layout();
    }

    /// Whether buffer `i` is shown in a window other than the active one.
    pub(crate) fn shown_elsewhere(&self, i: usize) -> bool {
        self.other_wins().any(|w| w.buf == i)
    }

    /// Set the active window's height (or width) in text cells.
    pub fn resize_window(&mut self, vertical: bool, cells: usize) {
        let r = self.win_rect(self.win);
        let extra = if vertical { usize::from(r.sep) } else { 1 };
        self.layout.set_win_size(self.win, vertical, cells.min(100_000) + extra);
        self.sync_layout();
    }

    /// Screen cell of the active window's cursor.
    pub(crate) fn cursor_screen(&self) -> (usize, usize) {
        let r = self.win_rect(self.win);
        let b = self.buf();
        let gw = gutter_width(b, &self.set, self.wins[self.win_idx(self.win)].fold_width());
        let row = b.cursor.line.saturating_sub(b.top).min(r.text_h().saturating_sub(1));
        let col = (gw + b.display_col(b.cursor.line, b.cursor.col, b.opt.tabstop)).saturating_sub(b.left);
        (r.x + col.min(r.text_w().saturating_sub(1)), r.y + row)
    }

    /// The window next to the active one in direction `h`, `j`, `k` or `l`.
    /// Among several, the one beside the cursor wins (like Vim).
    fn neighbor(&self, dir: char) -> Option<usize> {
        let rects = self.layout.rects();
        let cur = self.win_rect(self.win);
        let (cx, cy) = self.cursor_screen();
        let horizontal = matches!(dir, 'h' | 'l');
        rects
            .iter()
            .filter(|(id, r)| {
                *id != self.win
                    && match dir {
                        'j' => r.y == cur.y + cur.h,
                        'k' => r.y + r.h == cur.y,
                        'l' => r.x == cur.x + cur.w,
                        _ => r.x + r.w == cur.x,
                    }
                    && if horizontal { r.y < cur.y + cur.h && cur.y < r.y + r.h } else { r.x < cur.x + cur.w && cur.x < r.x + r.w }
            })
            .min_by_key(|(_, r)| {
                let (lo, hi, p) = if horizontal { (r.y, r.y + r.h, cy) } else { (r.x, r.x + r.w, cx) };
                if p < lo {
                    lo - p
                } else if p >= hi {
                    p + 1 - hi
                } else {
                    0
                }
            })
            .map(|(id, _)| *id)
    }

    /// A `CTRL-W` command (also `:wincmd`).
    pub fn wincmd(&mut self, c: char, count: Option<usize>) -> Result<(), String> {
        let n = count.unwrap_or(1).max(1);
        let order = self.layout.ids();
        let pos = order.iter().position(|&i| i == self.win).unwrap_or(0);
        match c {
            's' | 'S' => self.split_window(false, None, count)?,
            'v' => self.split_window(true, None, count)?,
            'n' => {
                self.bufs.push(self.empty_buffer());
                let i = self.bufs.len() - 1;
                if let Err(e) = self.split_window(false, Some(i), count) {
                    self.bufs.pop();
                    return Err(e);
                }
            }
            'c' => self.close_window(self.win)?,
            'q' => self.quit_window(false)?,
            'o' => self.only_window(),
            'w' | 'W' => {
                // With one window there is nowhere to go: a failure (Vim).
                self.beeped |= order.len() == 1 && count.is_none();
                let target = match count {
                    Some(k) => order[(k - 1).min(order.len() - 1)],
                    None if c == 'w' => order[(pos + 1) % order.len()],
                    None => order[(pos + order.len() - 1) % order.len()],
                };
                self.goto_win(target);
            }
            't' => self.goto_win(order[0]),
            'b' => self.goto_win(order[order.len() - 1]),
            'T' => self.window_to_tab()?,
            'p' => {
                // Without a previous window Vim just beeps.
                if let Some(p) = self.prev_win {
                    self.goto_win(p);
                }
            }
            'h' | 'j' | 'k' | 'l' => {
                for _ in 0..n {
                    match self.neighbor(c) {
                        Some(id) => self.goto_win(id),
                        None => {
                            // On to the next cell of a Ghostty grid (#103).
                            #[cfg(feature = "ghostty")]
                            crate::builtin::grid::edge(self, c);
                            break;
                        }
                    }
                }
            }
            '=' => {
                self.layout.equalize(&fixed_sizes(&self.wins));
                self.sync_layout();
            }
            '+' | '-' => {
                let h = self.win_rect(self.win).text_h();
                let target = if c == '+' { h + n } else { h.saturating_sub(n) };
                self.resize_window(false, target);
            }
            '>' | '<' => {
                let w = self.win_rect(self.win).text_w();
                let target = if c == '>' { w + n } else { w.saturating_sub(n) };
                self.resize_window(true, target);
            }
            '_' => self.resize_window(false, count.unwrap_or(usize::MAX)),
            '|' => self.resize_window(true, count.unwrap_or(usize::MAX)),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(l: &Layout) -> Vec<(usize, usize, usize, usize, usize)> {
        l.rects().into_iter().map(|(id, r)| (id, r.x, r.y, r.text_w(), r.text_h())).collect()
    }

    // No window keeps its size.
    const NONE: fn(usize, bool) -> bool = |_, _| false;

    /// Closing a window evens out only its direction, and the fixed ones keep
    /// their size (#175). The sizes are Neovim 0.12's (80 x 24, `nvim_ui_attach`).
    #[test]
    fn close_and_equalize_as_neovim() {
        let heights = |l: &Layout| sizes(l).iter().map(|s| s.4).collect::<Vec<_>>();
        // `topleft 3split` over the main window (23 rows of windows + the command line).
        let top = |l: &mut Layout| {
            *l = Layout::new(2, 80, 23);
            l.split_edge(1, false, false, 4).unwrap();
        };
        let mut l = Layout::new(1, 80, 23);
        // A tree on the left of everything, closed: the heights stay (3, 18).
        top(&mut l);
        l.split_edge(3, true, false, 31).unwrap();
        l.remove(3, &NONE);
        assert_eq!(heights(&l), vec![3, 18]);
        assert_eq!(sizes(&l).iter().map(|s| s.3).collect::<Vec<_>>(), vec![80, 80]);
        // A window below split and closed: the heights are evened out. Neovim
        // gives the row left over to the current window (10, 11); kiri, as
        // everywhere, to the first (11, 10).
        top(&mut l);
        l.split(2, 3, false, true, &NONE).unwrap();
        l.remove(3, &NONE);
        assert_eq!(heights(&l), vec![11, 10]);
        // 'winfixheight' on the top one: 3 through split, close and CTRL-W =.
        let fix = |id: usize, v: bool| id == 1 && !v;
        top(&mut l);
        l.split(2, 3, false, true, &fix).unwrap();
        assert_eq!(heights(&l), vec![3, 9, 8]);
        l.equalize(&fix);
        assert_eq!(heights(&l), vec![3, 9, 8]);
        l.remove(3, &fix);
        assert_eq!(heights(&l), vec![3, 18]);
        // Without it, CTRL-W = takes it too.
        top(&mut l);
        l.split(2, 3, false, true, &NONE).unwrap();
        l.equalize(&NONE);
        assert_eq!(heights(&l), vec![7, 7, 6]);
    }

    #[test]
    fn split_sizes_match_vim() {
        // 80x24 terminal: 23 rows above the command line.
        let mut l = Layout::new(1, 80, 23);
        l.split(1, 2, true, false, &NONE).unwrap();
        // `:vsplit`: 40 columns + separator on the left, 39 on the right.
        assert_eq!(sizes(&l), vec![(2, 0, 0, 40, 22), (1, 41, 0, 39, 22)]);
        let mut l = Layout::new(1, 80, 23);
        l.split(1, 2, false, false, &NONE).unwrap();
        // `:split`: 11 + status, 10 + status.
        assert_eq!(sizes(&l), vec![(2, 0, 0, 80, 11), (1, 0, 12, 80, 10)]);
    }

    #[test]
    fn nested_split_and_remove() {
        let mut l = Layout::new(1, 80, 23);
        l.split(1, 2, true, true, &NONE).unwrap(); // 1 | 2
        l.split(2, 3, false, true, &NONE).unwrap(); // 1 | (2 / 3)
        assert_eq!(l.ids(), vec![1, 2, 3]);
        let r = l.rects();
        assert_eq!((r[1].1.x, r[1].1.y), (41, 0));
        assert_eq!((r[2].1.x, r[2].1.y), (41, 12));
        l.remove(2, &NONE); // back to 1 | 3, flattened
        assert_eq!(sizes(&l), vec![(1, 0, 0, 40, 22), (3, 41, 0, 39, 22)]);
        l.remove(3, &NONE);
        assert_eq!(sizes(&l), vec![(1, 0, 0, 80, 22)]);
    }

    #[test]
    fn same_direction_splits_are_flat() {
        let mut l = Layout::new(1, 80, 23);
        l.split(1, 2, false, true, &NONE).unwrap();
        l.split(2, 3, false, true, &NONE).unwrap();
        // Three stacked windows: 20 text rows shared 7/7/6.
        assert_eq!(sizes(&l).iter().map(|s| s.4).collect::<Vec<_>>(), vec![7, 7, 6]);
    }

    #[test]
    fn not_enough_room() {
        let mut l = Layout::new(1, 80, 5);
        l.split(1, 2, false, true, &NONE).unwrap();
        assert!(l.split(2, 3, false, true, &NONE).is_err());
        assert_eq!(l.ids(), vec![1, 2]);
    }

    #[test]
    fn set_win_size_takes_from_next_then_previous() {
        let mut l = Layout::new(1, 80, 23);
        l.split(1, 2, false, true, &NONE).unwrap();
        l.split(2, 3, false, true, &NONE).unwrap(); // frames 8, 8, 7
        l.set_win_size(2, false, 12);
        assert_eq!(sizes(&l).iter().map(|s| s.4).collect::<Vec<_>>(), vec![7, 11, 2]);
        l.set_win_size(3, false, 100); // as much as the others allow
        assert_eq!(sizes(&l).iter().map(|s| s.4).collect::<Vec<_>>(), vec![1, 1, 18]);
    }

    /// The input line of `:Ghostty` keeps its 3 rows when the tree is opened
    /// and closed, a window is closed, or CTRL-W = (#175).
    #[cfg(all(feature = "ghostty", feature = "explorer"))]
    #[test]
    fn input_line_keeps_its_height() {
        let mut e = Editor::new();
        e.resize(80, 24);
        crate::builtin::inputline::open(&mut e, crate::builtin::inputline::Owner::Ghostty).unwrap();
        let line = e.win;
        let h = |e: &Editor| e.win_rect(line).text_h();
        let three = h(&e);
        e.exec_ex("wincmd j").unwrap();
        e.exec_ex("Lexplore").unwrap();
        e.exec_ex("close").unwrap();
        assert_eq!(h(&e), three);
        e.exec_ex("split").unwrap();
        assert_eq!(h(&e), three);
        e.exec_ex("close").unwrap();
        assert_eq!(h(&e), three);
        e.exec_ex("split").unwrap();
        e.exec_ex("wincmd =").unwrap();
        assert_eq!(h(&e), three);
        assert!(e.wins.iter().find(|w| w.id == line).unwrap().opt.winfixheight);
    }

    fn ed(text: &str) -> Editor {
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.bufs[0] = Buffer::from_text(text);
        e
    }

    fn err(e: &Editor) -> Option<&str> {
        e.msg.as_ref().filter(|m| m.1).map(|m| m.0.as_str())
    }

    #[test]
    fn windows_share_a_buffer_with_own_cursors() {
        let mut e = ed("a\nb\nc\nd");
        e.feed_str("<C-w>s");
        assert_eq!(e.wins.len(), 2);
        e.feed_str("G");
        e.feed_str("<C-w>j");
        assert_eq!(e.buf().cursor, Pos::new(0, 0));
        e.feed_str("dd");
        e.feed_str("<C-w>k");
        // Same text in both windows; the old cursor line is gone, so clamp.
        assert_eq!(e.buf().contents(), "b\nc\nd\n");
        assert_eq!(e.buf().cursor, Pos::new(2, 0));
        // Undo and `.` work on the shared buffer from either window. The
        // undo puts "a" back above the other window's cursor, which stays
        // on "b" (as in Neovim).
        e.feed_str("u");
        assert_eq!(e.buf().contents(), "a\nb\nc\nd\n");
        e.feed_str("<C-w>j.");
        assert_eq!(e.buf().contents(), "a\nc\nd\n");
    }

    #[test]
    fn other_window_stays_on_its_text() {
        let mut e = ed("a\nb\nc\nd\ne");
        e.feed_str("<C-w>sGk"); // top window on "d"
        e.feed_str("<C-w>jggddOnew<Esc>jjx"); // bottom: delete "a", add a line, edit "c"
        e.feed_str("<C-w>k");
        assert_eq!(e.buf().line_string(e.buf().cursor.line), "d");
        // In batch execution too: `:normal` edits in the bottom window and
        // comes back, with no key boundary in between.
        e.run_ex("normal <C-w>jggddx<C-w>k");
        assert_eq!(e.buf().contents(), "\n\nd\ne\n");
        assert_eq!(e.buf().line_string(e.buf().cursor.line), "d");
    }

    #[test]
    fn quit_close_only() {
        let mut e = ed("x");
        e.feed_str("<C-w>v<C-w>s");
        assert_eq!(e.wins.len(), 3);
        e.feed_str(":q<CR>");
        assert_eq!((e.wins.len(), e.quit), (2, false));
        e.feed_str("<C-w>o");
        assert_eq!(e.wins.len(), 1);
        e.feed_str(":close<CR>");
        assert_eq!(err(&e), Some("E444: Cannot close last window"));
        // ZQ closes a window when there are several, quits on the last.
        e.feed_str("<C-w>sZQ");
        assert_eq!((e.wins.len(), e.quit), (1, false));
        e.feed_str("ZQ");
        assert!(e.quit);
    }

    #[test]
    fn quit_keeps_modified_buffer_in_other_window() {
        let mut e = ed("x");
        e.feed_str("<C-w>sdd:q<CR>");
        // Like Neovim ('hidden'): the window closes, the change is kept.
        assert_eq!((e.wins.len(), e.quit), (1, false));
        assert!(e.buf().modified());
        e.feed_str(":q<CR>");
        assert!(!e.quit);
        assert!(err(&e).unwrap().starts_with("E37"));
    }

    #[test]
    fn navigate_by_direction_and_order() {
        let mut e = ed("x");
        e.resize(80, 24);
        let first = e.win;
        e.feed_str("<C-w>v"); // new window on the left
        let left = e.win;
        e.feed_str("<C-w>l");
        assert_eq!(e.win, first);
        e.feed_str("<C-w>s"); // right column: new above `first`
        let top_right = e.win;
        e.feed_str("<C-w>h");
        assert_eq!(e.win, left);
        e.feed_str("<C-w>l");
        // From the left window the cursor is on row 0: the top-right one.
        assert_eq!(e.win, top_right);
        e.feed_str("<C-w>j");
        assert_eq!(e.win, first);
        e.feed_str("<C-w>p");
        assert_eq!(e.win, top_right);
        e.feed_str("<C-w>t");
        assert_eq!(e.win, left);
        e.feed_str("<C-w>b");
        assert_eq!(e.win, first);
        e.feed_str("2<C-w>w");
        assert_eq!(e.win, top_right);
        e.feed_str("<C-w>w<C-w>w");
        assert_eq!(e.win, left);
        e.feed_str("<C-w>W");
        assert_eq!(e.win, first);
    }

    #[test]
    fn resize_commands() {
        let mut e = ed("x");
        e.resize(80, 24);
        e.feed_str("<C-w>s");
        assert_eq!(e.text_height, 11);
        e.feed_str(":resize 5<CR>");
        assert_eq!(e.text_height, 5);
        e.feed_str("<C-w>3+");
        assert_eq!(e.text_height, 8);
        e.feed_str("2<C-w>-");
        assert_eq!(e.text_height, 6);
        e.feed_str("<C-w>_");
        assert_eq!(e.text_height, 20);
        e.feed_str("<C-w>=");
        assert_eq!(e.text_height, 11);
        e.feed_str(":vert new<CR>");
        assert_eq!(e.width, 40);
        e.feed_str(":vertical resize 20<CR>");
        assert_eq!(e.width, 20);
        e.feed_str("<C-w>5>");
        assert_eq!(e.width, 25);
        e.feed_str(":res +2<CR>");
        assert_eq!(e.text_height, 13);
    }

    #[test]
    fn new_window_and_bdelete() {
        let mut e = ed("x");
        e.feed_str(":new<CR>ihello<Esc>");
        assert_eq!((e.wins.len(), e.bufs.len()), (2, 2));
        assert_eq!(e.buf().contents(), "hello\n");
        // `:bd!` closes the windows showing the buffer.
        e.feed_str(":bd!<CR>");
        assert_eq!((e.wins.len(), e.bufs.len()), (1, 1));
        assert_eq!(e.buf().contents(), "x\n");
        // When every window shows it, the last one switches buffer instead.
        e.bufs.push(Buffer::from_text("y"));
        e.feed_str(":sp<CR>:bd<CR>");
        assert_eq!((e.wins.len(), e.bufs.len()), (1, 1));
        assert_eq!(e.buf().contents(), "y\n");
        assert!(e.wins.iter().all(|w| w.id == e.win || w.buf == 0));
    }

    #[test]
    fn split_opens_file() {
        let dir = std::env::temp_dir().join(format!("kiri-win-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.txt");
        std::fs::write(&p, "from file\n").unwrap();
        let mut e = Editor::new();
        e.run_ex(&format!("sp {}", p.display()));
        assert_eq!(e.wins.len(), 2);
        assert_eq!(e.bufs.len(), 2, "the empty buffer stays in the other window");
        assert_eq!(e.buf().line_string(0), "from file");
        e.feed_str("<C-w>j");
        assert_eq!(e.buf().contents(), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn renders_split_screen() {
        let mut e = ed("one\ntwo");
        e.set.number = false;
        e.resize(20, 8);
        e.feed_str("<C-w>vj");
        let f = crate::render::build(&e, 20, 8);
        // 20 columns: 10 + separator + 9, as in Vim.
        assert_eq!(f.row_text(0), "one       │one      ");
        assert_eq!(f.row_text(1), "two       │two      ");
        assert!(f.row_text(6).contains("NORMAL"));
        let right_status: String = f.row_text(6).chars().skip(11).collect();
        assert!(!right_status.contains("NORMAL"), "{right_status:?}");
        assert_eq!(f.cursor, (0, 1));
        e.feed_str("<C-w>l");
        let f = crate::render::build(&e, 20, 8);
        assert_eq!(f.cursor, (11, 0));
        e.feed_str("<C-w>s");
        let f = crate::render::build(&e, 20, 8);
        // Right column split in two (3 + status, 2 + status); the narrow
        // status lines drop the position part to keep the name.
        assert_eq!(f.row_text(3), "~         │ NORMAL  ");
        assert_eq!(f.row_text(5), "~         │two      ");
        assert_eq!(f.row_text(6), " [No Name]│ <o Name]");
    }

    #[test]
    fn terminal_resize_adjusts_last() {
        let mut l = Layout::new(1, 80, 23);
        l.split(1, 2, true, true, &NONE).unwrap();
        l.resize(100, 23);
        assert_eq!(sizes(&l), vec![(1, 0, 0, 40, 22), (2, 41, 0, 59, 22)]);
    }

    /// Window `id`'s top line and cursor line.
    fn top_and_line(e: &Editor, id: usize) -> (usize, usize) {
        let v = e.win_state(id).1;
        (v.top, v.cursor.line)
    }

    /// 'scrollbind', as Neovim 0.12 does it (each number checked there with
    /// two windows of 22 lines).
    #[test]
    fn scrollbind() {
        let hundred: Vec<String> = (1..=100).map(|i| i.to_string()).collect();
        let mut e = ed(&hundred.join("\n"));
        e.feed_str(":set so=0 scb<CR>:vsplit<CR>5<C-E>");
        let (a, b) = (e.win, e.wins.iter().find(|w| w.id != e.win).unwrap().id);
        assert_eq!((top_and_line(&e, a), top_and_line(&e, b)), ((5, 5), (5, 5)));
        e.feed_str("<C-w>w2<C-Y>");
        assert_eq!((top_and_line(&e, a), top_and_line(&e, b)), ((3, 5), (3, 5)));
        e.feed_str("G");
        assert_eq!((top_and_line(&e, a), top_and_line(&e, b)), ((78, 78), (78, 99)));
        // The cursor follows 'scrolloff' lines from the edges.
        let mut e = ed(&hundred.join("\n"));
        e.feed_str(":set so=3 scb<CR>:vsplit<CR>5<C-E>");
        let (a, b) = (e.win, e.wins.iter().find(|w| w.id != e.win).unwrap().id);
        assert_eq!((top_and_line(&e, a), top_and_line(&e, b)), ((5, 8), (5, 8)));
        e.feed_str("50G");
        let top = top_and_line(&e, a).0;
        assert_eq!(top_and_line(&e, b), (top, top + 3));
        e.feed_str("10G");
        let top = top_and_line(&e, a).0;
        assert_eq!(top_and_line(&e, b), (top, top + 21 - 3));
        // Without it a window stays where it is.
        e.feed_str(":setlocal noscb<CR>G");
        assert_eq!(top_and_line(&e, b), (top, top + 21 - 3));
    }

    /// A shorter buffer stops at its last line but remembers how far it
    /// should have gone; coming to its window brings the others back.
    #[test]
    fn scrollbind_past_the_end() {
        let hundred: Vec<String> = (1..=100).map(|i| i.to_string()).collect();
        let ten: Vec<String> = (1..=10).map(|i| i.to_string()).collect();
        let start = || {
            let mut e = ed(&hundred.join("\n"));
            e.feed_str(&format!(":set so=0 scb<CR>:vnew<CR>i{}<Esc>gg<C-w>w30<C-E>", ten.join("<CR>")));
            let short = e.wins.iter().find(|w| w.id != e.win).unwrap().id;
            (e, short)
        };
        let (mut e, short) = start();
        let long = e.win;
        assert_eq!((top_and_line(&e, short), top_and_line(&e, long)), ((9, 9), (30, 30)));
        e.feed_str("25<C-Y>");
        assert_eq!((top_and_line(&e, short), top_and_line(&e, long)), ((5, 9), (5, 26)));
        let (mut e, short) = start();
        e.feed_str("<C-w>w");
        assert_eq!((top_and_line(&e, short), top_and_line(&e, long)), ((9, 9), (9, 30)));
    }

    /// A window split from another copies its value; one on a new buffer
    /// takes the global value (Neovim).
    #[test]
    fn scrollbind_is_per_window() {
        let mut e = ed("x");
        e.feed_str(":set scb<CR>:split<CR>");
        assert!(e.wins.iter().all(|w| w.opt.scrollbind));
        e.feed_str(":setglobal noscb<CR>:vsplit<CR>");
        assert!(e.wins.iter().all(|w| w.opt.scrollbind) && !e.set.win.scrollbind);
        e.feed_str(":new<CR>");
        assert_eq!(e.wins.iter().filter(|w| w.opt.scrollbind).count(), 3);
        e.feed_str(":set scb?<CR>");
        assert_eq!(e.msg.clone().unwrap().0, "noscrollbind");
        e.feed_str(":setlocal scrollbind<CR>:set invscb<CR>:setglobal scb?<CR>");
        assert_eq!(e.msg.clone().unwrap().0, "noscrollbind");
        e.feed_str(":set scb<CR>:setglobal scb?<CR>");
        assert_eq!(e.msg.clone().unwrap().0, "  scrollbind");
    }
}
