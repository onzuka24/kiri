//! Rendering: build a cell grid from editor state, then emit only rows that
//! changed since the previous frame (inside a synchronized update).

use std::io::{self, Write};

use crossterm::cursor::{Hide, MoveTo, SetCursorStyle, Show};
use crossterm::style::{Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor};
use crossterm::terminal::{BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate};
use crossterm::queue;
use unicode_width::UnicodeWidthStr;

use crate::buffer::{char_width, Buffer, Pos};
#[cfg(feature = "diff")]
use crate::builtin::diffview;
use crate::builtin::highlight::{Hl, Palette};
use crate::editor::{CmdKind, Editor, Mode};
use crate::mist::{self, Paint};
use crate::search;
use crate::settings::ListChars;
use crate::syntax::{self, Tok};
use crate::window::{self, Rect, View};
use crate::wrap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: bool,
    pub reverse: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

impl Style {
    /// `top` drawn over this: its colours where it has them, its
    /// attributes added.
    pub fn over(self, top: Style) -> Style {
        Style {
            fg: top.fg.or(self.fg),
            bg: top.bg.or(self.bg),
            bold: self.bold || top.bold,
            reverse: self.reverse || top.reverse,
            italic: self.italic || top.italic,
            underline: self.underline || top.underline,
            strike: self.strike || top.strike,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// Empty string marks the right half of a wide character.
    pub sym: String,
    pub style: Style,
}

impl Default for Cell {
    fn default() -> Self {
        Cell { sym: " ".into(), style: Style::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Block,
    Bar,
    Underline,
}

#[derive(Clone)]
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub cells: Vec<Cell>,
    pub cursor: (usize, usize),
    pub shape: Shape,
    /// The fog drawn as a picture over the cells (#171, 'fogstyle'
    /// `image`); none while there is no such fog.
    pub fog: Option<Box<mist::Fog>>,
}

impl Frame {
    pub(crate) fn new(w: usize, h: usize, style: Style) -> Frame {
        Frame { w, h, cells: vec![Cell { sym: " ".into(), style }; w * h], cursor: (0, 0), shape: Shape::Block, fog: None }
    }

    /// Cells (`xs` of `rows`) in fog (its kind and thickness), for the
    /// picture: all but those drawn other than `base` (a search match,
    /// the selection: they show through).
    fn fog(&mut self, pal: &Palette, drift: bool, rows: std::ops::Range<usize>, xs: std::ops::Range<usize>, base: Style, (kind, thick): (mist::Kind, u8)) {
        let (w, h) = (self.w, self.h);
        let fog = self.fog.get_or_insert_with(|| {
            let color = |g: Hl| mist::rgb(pal.get(g).fg.unwrap_or(Color::AnsiValue(244)));
            Box::new(mist::Fog::new(w, h, [color(Hl::KiriFog), color(Hl::KiriFogOfWar), color(Hl::KiriDeepFog)], drift))
        });
        for y in rows.filter(|&y| y < h) {
            for x in xs.clone().filter(|&x| x < w) {
                let st = self.cells[y * w + x].style;
                let hole = st.bg != base.bg || st.reverse != base.reverse;
                fog.cells[y * w + x] = if hole { 0 } else { mist::byte(kind, thick) };
            }
        }
    }

    /// No fog over cells `xs` of `rows` (a popup, the cursor).
    fn clear_fog(&mut self, rows: std::ops::Range<usize>, xs: std::ops::Range<usize>) {
        let w = self.w;
        if let Some(fog) = self.fog.as_mut() {
            for y in rows {
                for x in xs.clone() {
                    if let Some(c) = fog.cells.get_mut(y * w + x) {
                        *c = 0;
                    }
                }
            }
        }
    }

    fn put(&mut self, x: usize, y: usize, sym: &str, style: Style) {
        if x < self.w && y < self.h {
            self.cells[y * self.w + x] = Cell { sym: sym.to_string(), style };
        }
    }

    /// Write a string; returns the next x.
    fn text(&mut self, x: usize, y: usize, s: &str, style: Style) -> usize {
        self.text_until(x, y, s, style, self.w)
    }

    /// Write a string, clipped before column `end`; returns the next x.
    pub(crate) fn text_until(&mut self, mut x: usize, y: usize, s: &str, style: Style, end: usize) -> usize {
        for c in s.chars() {
            let w = char_width(c, 0, 1).max(1);
            if x + w > end.min(self.w) {
                break;
            }
            self.put(x, y, c.encode_utf8(&mut [0; 4]), style);
            if w == 2 {
                self.put(x + 1, y, "", style);
            }
            x += w;
        }
        x
    }

    fn fill_row(&mut self, y: usize, style: Style) {
        for x in 0..self.w {
            self.put(x, y, " ", style);
        }
    }

    pub fn row_text(&self, y: usize) -> String {
        self.cells[y * self.w..(y + 1) * self.w].iter().map(|c| c.sym.as_str()).collect()
    }
}

/// The highlight group of a syntax token (none for plain text).
pub(crate) fn tok_hl(t: Tok) -> Option<Hl> {
    Some(match t {
        Tok::Normal => return None,
        Tok::Keyword => Hl::Keyword,
        Tok::Type => Hl::Type,
        Tok::Str => Hl::String,
        Tok::Comment => Hl::Comment,
        Tok::Number => Hl::Number,
        Tok::Function => Hl::Function,
        Tok::Heading => Hl::Title,
        Tok::Added => Hl::Added,
        Tok::Removed => Hl::Removed,
    })
}

const MAX_HL_LEN: usize = 5000;

pub fn build(ed: &Editor, w: usize, h: usize) -> Frame {
    let pal = ed.hl.palette(ed.set.termguicolors);
    let normal = pal.get(Hl::Normal);
    let mut f = Frame::new(w, h, normal);
    if w < 4 || h < 3 {
        return f;
    }
    // The tab line: a label per tab page, the current one plain and the
    // others on the bar, as in Vim.
    if ed.tabline_rows() > 0 {
        let fill = pal.full(Hl::TabLineFill);
        for x in 0..w {
            f.put(x, 0, " ", fill);
        }
        let mut x = 0;
        for i in 0..ed.tabs.len() {
            let st = pal.full(if i == ed.tab { Hl::TabLineSel } else { Hl::TabLine });
            x = f.text_until(x, 0, &format!(" {} ", ed.tab_label(i)), st, w);
        }
    }
    for (id, r) in ed.rects() {
        if r.text_w() == 0 || r.h == 0 {
            continue;
        }
        let (bi, view) = ed.win_state(id);
        draw_window(&mut f, ed, &ed.bufs[bi], view, r, id);
    }

    // Command / message line(s).
    let cy = h - 1;
    match ed.mode {
        Mode::Command => {
            let prefix = match ed.cmd_kind {
                CmdKind::Ex => ":",
                CmdKind::Search(true) => "/",
                CmdKind::Search(false) => "?",
                CmdKind::Prompt => prompt(ed),
            };
            let s = format!("{prefix}{}", ed.cmdline);
            let sw = s.width();
            let start = sw.saturating_sub(w - 1);
            let visible: String = {
                let mut acc = 0;
                s.chars()
                    .skip_while(|c| {
                        let skip = acc < start;
                        acc += char_width(*c, 0, 1);
                        skip
                    })
                    .collect()
            };
            let x = f.text(0, cy, &visible, normal);
            f.cursor = (x.min(w - 1), cy);
            f.shape = Shape::Bar;
            return f;
        }
        _ => {
            // Columns used on the last row, so the pending keys do not cover them.
            let mut used = 0;
            if let Some((m, err)) = &ed.msg {
                let st = if *err { pal.full(Hl::ErrorMsg) } else { normal };
                let lines: Vec<&str> = m.lines().collect();
                let start_row = h - lines.len().min(h);
                for (k, line) in lines.iter().enumerate().skip(lines.len().saturating_sub(h)) {
                    let y = start_row + k - lines.len().saturating_sub(h);
                    if lines.len() > 1 {
                        f.fill_row(y, normal);
                    }
                    let st = if lines.len() > 1 && k == lines.len() - 1 { pal.full(Hl::Question) } else { st };
                    used = f.text(0, y, line, st);
                }
            } else if let Some(s) = passthrough_label(ed) {
                used = f.text(0, cy, s, pal.full(Hl::ModeMsg));
            } else if matches!(ed.mode, Mode::Insert | Mode::Replace | Mode::Visual | Mode::VisualLine | Mode::VisualBlock) {
                let s = match ed.mode {
                    Mode::Insert => "-- INSERT --",
                    Mode::Replace => "-- REPLACE --",
                    Mode::Visual => "-- VISUAL --",
                    Mode::VisualBlock => "-- VISUAL BLOCK --",
                    _ => "-- VISUAL LINE --",
                };
                used = f.text(0, cy, s, pal.full(Hl::ModeMsg));
            }
            if let Some((r, _)) = &ed.recording {
                if ed.msg.is_none() {
                    let x = if matches!(ed.mode, Mode::Normal) { 0 } else { 20 };
                    used = f.text(x, cy, &format!("recording @{r}"), normal);
                }
            }
            // Pending keys (Vim's 'showcmd') near the right, after what is there.
            let pend: String = ed.pending_display().chars().take(10).collect();
            let x = w.saturating_sub(12).max(used + 1);
            if !pend.is_empty() && x + pend.width() <= w {
                f.text(x, cy, &pend, normal);
            }
        }
    }

    let c = cursor_cell(ed);
    f.cursor = (c.col.min(w - 1), c.line.min(h - 1));
    f.clear_fog(f.cursor.1..f.cursor.1 + 1, f.cursor.0..f.cursor.0 + 1);
    f.shape = match ed.mode {
        Mode::Insert => Shape::Bar,
        Mode::Replace => Shape::Underline,
        _ => Shape::Block,
    };
    if let Some(p) = &ed.popup {
        draw_popup(&mut f, &pal, p);
    }
    f
}

/// The pass-through mode of the input line (#91), where the mode would be.
fn passthrough_label(ed: &Editor) -> Option<&'static str> {
    #[cfg(feature = "ghostty")]
    return crate::builtin::inputline::label(ed);
    #[cfg(not(feature = "ghostty"))]
    {
        let _ = ed;
        None
    }
}

/// A popup (#33): a box in the middle of the screen, above the last row.
/// The title is on the top border, what is typed on the first row (the
/// cursor there), then the items with the chosen one marked, and the
/// count on the bottom border (`…` while the list is still coming).
fn draw_popup(f: &mut Frame, pal: &Palette, p: &crate::popup::Popup) {
    let (w, h) = (f.w, f.h);
    let bw = (w * 6 / 10).max(40).min(w.saturating_sub(4)).max(10).min(w);
    let rows = p.shown.len().clamp(1, (h * 6 / 10).max(1));
    let bh = (rows + 3).min(h.saturating_sub(1));
    if bw < 6 || bh < 4 {
        return;
    }
    let rows = bh - 3;
    let (x0, y0) = ((w - bw) / 2, (h - 1 - bh) / 2);
    let (body, border, title, sel) = (pal.full(Hl::Pmenu), pal.full(Hl::FloatBorder), pal.full(Hl::FloatTitle), pal.full(Hl::PmenuSel));
    // A wide character half under the box would be cut in two: blank it.
    for y in y0..y0 + bh {
        if x0 > 0 && f.cells[y * w + x0].sym.is_empty() {
            f.put(x0 - 1, y, " ", f.cells[y * w + x0 - 1].style);
        }
        if x0 + bw < w && f.cells[y * w + x0 + bw].sym.is_empty() {
            f.put(x0 + bw, y, " ", f.cells[y * w + x0 + bw].style);
        }
    }
    let line = |f: &mut Frame, y: usize, l: &str, mid: &str, r: &str| {
        f.put(x0, y, l, border);
        for x in x0 + 1..x0 + bw - 1 {
            f.put(x, y, mid, if mid == " " { body } else { border });
        }
        f.put(x0 + bw - 1, y, r, border);
    };
    f.clear_fog(y0..y0 + bh, x0..x0 + bw);
    line(f, y0, "┌", "─", "┐");
    f.text_until(x0 + 2, y0, &format!(" {} ", p.title), title, x0 + bw - 2);
    line(f, y0 + 1, "│", " ", "│");
    let qx = f.text_until(x0 + 2, y0 + 1, &format!("> {}", fit_tail(&p.query, bw.saturating_sub(6))), body, x0 + bw - 1);
    let top = if p.sel < rows { 0 } else { p.sel + 1 - rows };
    for k in 0..rows {
        let y = y0 + 2 + k;
        line(f, y, "│", " ", "│");
        let Some(&i) = p.shown.get(top + k) else { continue };
        let st = if top + k == p.sel { sel } else { body };
        if st == sel {
            for x in x0 + 1..x0 + bw - 1 {
                f.put(x, y, " ", sel);
            }
        }
        let item = if p.tail { fit_tail(&p.items[i], bw - 4) } else { fit_head(&p.items[i], bw - 4) };
        f.text_until(x0 + 2, y, &item, st, x0 + bw - 1);
    }
    let yb = y0 + bh - 1;
    line(f, yb, "└", "─", "┘");
    let count = format!(" {}/{}{} ", p.shown.len(), p.items.len(), if p.loading { "…" } else { "" });
    if count.width() + 4 < bw {
        f.text_until(x0 + bw - 2 - count.width(), yb, &count, border, x0 + bw - 1);
    }
    f.cursor = (qx.min(x0 + bw - 2), y0 + 1);
    f.shape = Shape::Bar;
}

/// `s` in `width` columns: whole if it fits, else `…` and its end (a path
/// keeps its file name).
fn fit_tail(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let mut out: Vec<char> = Vec::new();
    let mut used = 1;
    for c in s.chars().rev() {
        let cw = char_width(c, 0, 1).max(1);
        if used + cw > width {
            break;
        }
        used += cw;
        out.push(c);
    }
    std::iter::once('…').chain(out.into_iter().rev()).collect()
}

/// `s` in `width` columns: whole if it fits, else its start and `…`.
fn fit_head(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in s.chars() {
        let cw = char_width(c, 0, 1).max(1);
        if used + cw > width {
            break;
        }
        used += cw;
        out.push(c);
    }
    out.push('…');
    out
}

/// Draw one window (text, status line, separator) into its rectangle.
/// What 'list' shows in place of a blank: the first cell, the cells after
/// it, and the last one (a tab given three characters).
type ListSym = (char, char, Option<char>);

/// The 'listchars' symbols for the characters of a line (`None`: as it is).
fn list_syms(chars: &[char], lc: &ListChars) -> Vec<Option<ListSym>> {
    let blank = |c: &char| *c == ' ' || *c == '\t';
    let first = chars.iter().position(|c| !blank(c)).unwrap_or(chars.len());
    let last = chars.iter().rposition(|c| !blank(c));
    let one = |c: Option<char>| c.map(|c| (c, c, None));
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| match c {
            '\t' => lc.tab,
            // Trailing wins over leading (a line of blanks is all trailing).
            ' ' if last.is_none_or(|l| i > l) && lc.trail.is_some() => one(lc.trail),
            ' ' if i < first && lc.lead.is_some() => one(lc.lead),
            ' ' => one(lc.space),
            '\u{a0}' | '\u{202f}' => one(lc.nbsp),
            _ => None,
        })
        .collect()
}

/// The symbol for cell `k` of the `width` cells of a blank.
fn list_cell((first, fill, last): ListSym, k: usize, width: usize) -> char {
    match last {
        Some(z) if k + 1 == width => z,
        _ if k == 0 => first,
        _ => fill,
    }
}

/// The question of whichever feature asks on the command line (#39, #14).
/// The features may be left out of the build: hence the allows.
#[allow(unreachable_code, unused_variables)]
fn prompt(ed: &Editor) -> &str {
    #[cfg(feature = "lsp")]
    if let Some(p) = crate::builtin::lsp::prompt(ed) {
        return p;
    }
    #[cfg(feature = "gaslight")]
    if let Some(p) = ed.gaslight.prompt() {
        return p;
    }
    #[cfg(feature = "explorer")]
    return ed.explorer.prompt();
    ""
}

/// The group of a sign: errors, warnings, the others.
fn sign_hl(kind: char) -> Hl {
    match kind {
        'E' => Hl::KiriSignError,
        'W' => Hl::KiriSignWarning,
        _ => Hl::KiriSignInfo,
    }
}

fn draw_window(f: &mut Frame, ed: &Editor, b: &Buffer, view: View, r: Rect, id: usize) {
    let active = id == ed.win;
    // Diff mode (#15): shown against another window.
    #[cfg(feature = "diff")]
    let diff = diffview::shown(ed, id);
    let pal = ed.hl.palette(ed.set.termguicolors);
    let normal = pal.get(Hl::Normal);
    let ts = b.opt.tabstop;
    let list = ed.set.list.then(|| ListChars::parse(&ed.set.listchars).unwrap_or_default());
    let (ox, oy) = (r.x, r.y);
    let text_h = r.text_h();
    let text_w = r.text_w();
    // 'foldcolumn' (#61): the leftmost cells of the gutter.
    let fdc = ed.wins[ed.win_idx(id)].fold_width().min(text_w);
    let gw = window::gutter_width(b, &ed.set, fdc).min(text_w);
    let tw = text_w - gw;
    let nlines = b.line_count();
    let hl = ed.highlight_regex();
    let lang = b.lang.filter(|_| ed.set.syntax);
    // 'showmarks': the lines with marks, the first mark of each in order
    // (`a`-`z`, then the file marks of this buffer).
    let marks: Vec<(usize, char)> = if ed.set.showmarks {
        let mut v: Vec<(usize, char)> = b.marks.iter().filter(|(c, _)| c.is_ascii_lowercase()).map(|(&c, p)| (p.line, c)).collect();
        v.extend(ed.file_marks.iter().filter(|(_, m)| m.buf == b.id).map(|(&c, m)| (m.pos.line, c)));
        v.sort_by_key(|&(l, c)| (l, c.is_ascii_uppercase(), c));
        v
    } else {
        Vec::new()
    };
    // The sign column (#16): 'signcolumn', and the buffer has signs.
    let signs = window::shows_signs(b, &ed.set);
    // Deep fog: the line ranges changed from outside (few: one per edit).
    let fog: Vec<(usize, usize)> = if ed.set.deepfog { b.fog_spans() } else { Vec::new() };
    // `:Fog` and `:FogOfWar` (#41).
    #[cfg(feature = "fogofwar")]
    let shaded = {
        let shade = crate::builtin::fogofwar::shade(ed, b, view.cursor.line, view.top, text_h);
        move |l: usize| shade.as_ref().and_then(|s| s.kind(l))
    };
    #[cfg(not(feature = "fogofwar"))]
    let shaded = |_: usize| None;
    // The fog of a line, the deep fog first; how it is drawn (#171).
    let fog_kind = |l: usize| if fog.iter().any(|&(a, z)| a <= l && l <= z) { Some(mist::Kind::Deep) } else { shaded(l) };
    let paint = mist::paint(ed);
    let mut fogged = false;
    // A directory listing (#14): per line, a directory? marked? Its
    // cursor line is always drawn (#99).
    #[cfg(feature = "explorer")]
    let entries = ed.explorer.line_kinds(b.id);
    #[cfg(not(feature = "explorer"))]
    let entries: Option<Vec<(bool, bool)>> = None;
    // A Markdown preview (#35): its colours, per line.
    #[cfg(feature = "preview")]
    let preview = crate::builtin::preview::doc(ed, b.id);
    // Pictures (#34): their lines are placeholder cells.
    #[cfg(feature = "image")]
    let pictures = crate::builtin::picture::placed(ed, id, b, r);
    #[cfg(feature = "image")]
    let mut past_end = 0;
    let visual = (active && matches!(ed.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock)).then(|| ed.visual_bounds());
    let block = (active && ed.mode == Mode::VisualBlock).then(|| ed.block());
    let inc_match = if active { ed.inc_match } else { None };
    // Another window may have shortened the buffer since this view was fixed.
    let top = view.top.min(b.last_line());
    let cursor = view.cursor;
    // Closed folds (#61): one row each. (Made here if the text changed
    // since the window's were, as by an edit from outside.)
    let folds = {
        let w = &ed.wins[ed.win_idx(id)];
        (crate::fold::makes_folds(&w.opt) || !w.folds.list.is_empty()).then(|| {
            let mut f = w.folds.clone();
            f.update(b, &w.opt);
            let closed = f.closed_list(&w.opt);
            (f, closed)
        })
    };
    let closed: &[(usize, usize)] = folds.as_ref().map_or(&[], |f| &f.1);
    let fold_column = |l: usize| {
        let w = &ed.wins[ed.win_idx(id)];
        folds.as_ref().map_or(&w.folds, |f| &f.0).column(&w.opt, l, fdc)
    };
    let fold_st = normal.over(pal.get(Hl::FoldColumn));

    // Recover block-comment state from a bounded window above the viewport.
    let mut in_block = false;
    if let Some(lang) = lang.filter(|l| l.block_comment.is_some()) {
        for l in top.saturating_sub(500)..top.min(nlines) {
            if b.line_len(l) <= MAX_HL_LEN {
                let chars: Vec<char> = b.line_slice(l).chars().collect();
                syntax::advance_state(lang, &chars, &mut in_block);
            }
        }
    }

    let wrap = ed.set.wrap;
    let x0 = ox + gw;
    let nontext = pal.full(Hl::NonText);
    let (mut row, mut l) = (0, top);
    #[cfg(feature = "diff")]
    let mut filled = None;
    while row < text_h {
        let y = oy + row;
        // Diff mode: filler rows above the line, where the other side has
        // lines this one has not.
        #[cfg(feature = "diff")]
        if let Some(d) = diff.as_ref().filter(|_| filled != Some(l)) {
            filled = Some(l);
            let n = if l == top { d.topfill } else { d.align.fill_above(d.side, l) }.min(text_h - row);
            for k in 0..n {
                for x in x0..ox + text_w {
                    f.put(x, y + k, "-", pal.full(Hl::DiffDelete));
                }
            }
            row += n;
            continue;
        }
        if l >= nlines {
            // An image buffer's picture is in the rows under its text.
            #[cfg(feature = "image")]
            {
                let at = l + past_end;
                past_end += 1;
                if let Some(p) = pictures.iter().find(|p| p.row(at).is_some()) {
                    draw_picture_row(f, p, at, x0, y, if wrap { 0 } else { view.left }, tw, normal.bg);
                    row += 1;
                    continue;
                }
            }
            f.put(ox, y, "~", pal.full(Hl::EndOfBuffer));
            row += 1;
            continue;
        }
        if let Some((s, e)) = crate::fold::lookup(closed, l) {
            // Neovim's default 'foldtext', then 'fillchars' "fold".
            if fdc > 0 {
                f.text_until(ox, y, &fold_column(s), fold_st, ox + fdc);
            }
            if gw > fdc {
                let num = format!("{:>width$} ", s + 1, width = gw - fdc - 1);
                f.text_until(ox + fdc, y, &num, normal.over(pal.get(Hl::LineNr)), ox + gw);
            }
            let st = pal.full(Hl::Folded);
            let depth = folds.as_ref().map_or(1, |(fs, _)| crate::fold::depth_at(fs, s));
            let mut x = f.text_until(x0, y, &crate::fold::text(b, s, e, depth), st, ox + text_w);
            while x < ox + text_w {
                f.put(x, y, "·", st);
                x += 1;
            }
            row += 1;
            l = e + 1;
            continue;
        }
        let is_cur = l == cursor.line;
        let cul = (ed.set.cursorline || entries.is_some()) && is_cur;
        // Under the text: Normal, the cursor line, then (over the syntax
        // colours, as in Vim) the colour of a diff line.
        let line_st = if cul { normal.over(pal.get(Hl::CursorLine)) } else { normal };
        #[cfg(feature = "diff")]
        let kind = diff.as_ref().and_then(|d| d.align.kind(d.side, l));
        #[cfg(feature = "diff")]
        let diff_top = kind.map(|k| pal.get(if k == diffview::Kind::Added { Hl::DiffAdd } else { Hl::DiffChange }));
        #[cfg(not(feature = "diff"))]
        let diff_top: Option<Style> = None;
        let text_st = diff_top.map_or(line_st, |d| line_st.over(d));
        // Screen rows of this line in the window: all of it, less the rows
        // scrolled off the top line, cut at the bottom.
        let skip = if wrap && l == top { view.skip } else { 0 };
        let line_rows = if wrap { wrap::rows(b, l, tw, ts) } else { 1 };
        let shown = (line_rows - skip.min(line_rows - 1)).min(text_h - row);
        for k in 0..shown {
            if cul {
                for x in 0..text_w {
                    f.put(ox + x, y + k, " ", line_st);
                }
            }
            if diff_top.is_some() {
                for x in x0..ox + text_w {
                    f.put(x, y + k, " ", text_st);
                }
            }
        }
        // On every row of the line, as Neovim draws it.
        if fdc > 0 {
            let cells = fold_column(l);
            let st = if cul { line_st } else { fold_st };
            for k in 0..shown {
                f.text_until(ox, y + k, &cells, st, ox + fdc);
            }
        }
        // The sign column after it.
        let sx = ox + fdc;
        let mw = if ed.set.showmarks || signs { 2 } else { 0 };
        if gw > fdc + mw && skip == 0 {
            let num = if ed.set.relativenumber && !is_cur { l.abs_diff(cursor.line) } else { l + 1 };
            let s = format!("{:>width$} ", num, width = gw - fdc - mw - 1);
            let st = if is_cur { line_st.over(pal.get(Hl::CursorLineNr)) } else { normal.over(pal.get(Hl::LineNr)) };
            f.text_until(sx + mw, y, &s, st, ox + gw);
        }
        if mw > 0 && gw >= fdc + mw && skip == 0 {
            // A sign wins over a mark on the same line.
            let (s, h) = match window::sign_at(b, l).filter(|_| signs) {
                Some(k) => (format!("{k}>"), sign_hl(k)),
                None => (format!("{} ", marks.iter().find(|(ml, _)| *ml == l).map_or(' ', |&(_, c)| c)), Hl::KiriMark),
            };
            let under = if cul { line_st } else { normal.over(pal.get(Hl::SignColumn)) };
            f.text_until(sx, y, &s, under.over(pal.get(h)), sx + mw);
        }
        // A picture's line (blank) is a row of it.
        #[cfg(feature = "image")]
        if let Some(p) = pictures.iter().find(|p| p.row(l).is_some()) {
            draw_picture_row(f, p, l, x0, y, if wrap { 0 } else { view.left }, tw, normal.bg);
            row += 1;
            l += 1;
            continue;
        }
        let len = b.line_len(l);
        let chars: Vec<char> = b.line_slice(l).chars().collect();
        let mut styles = vec![text_st; len + 1];
        if let Some(lang) = lang {
            if len <= MAX_HL_LEN {
                for (i, t) in syntax::highlight(lang, &chars, &mut in_block).into_iter().enumerate() {
                    if let Some(h) = tok_hl(t) {
                        let st = line_st.over(pal.get(h));
                        styles[i] = diff_top.map_or(st, |d| st.over(d));
                    }
                }
            }
        }
        #[cfg(feature = "preview")]
        for &(s, e, h) in preview.and_then(|d| d.spans.get(l)).map_or(&[][..], |v| v) {
            let top = pal.get(h);
            for st in styles.iter_mut().take(e.min(len + 1)).skip(s) {
                *st = st.over(top);
            }
        }
        // The fogs (#171): their text still readable. Search matches and
        // the selection still show over them.
        let in_fog = fog_kind(l).map(|k| (k, mist::thickness(|x| fog_kind(x).is_some(), l, b.last_line())));
        if let Some((k, thick)) = in_fog {
            let top = pal.get(k.hl());
            match paint {
                Paint::Flat => styles.iter_mut().for_each(|st| *st = mist::flat(*st, top)),
                Paint::Cells => styles.iter_mut().enumerate().for_each(|(i, st)| *st = mist::cell(*st, top, thick, l, i)),
                // A picture over the text, made after its rows are drawn.
                Paint::Image => {}
            }
        }
        let in_fog = in_fog.filter(|_| paint == Paint::Image);
        fogged |= in_fog.is_some();
        // Directories, and marked entries.
        if let Some(&(_, marked)) = entries.as_ref().and_then(|v| v.get(l)).filter(|&&(d, m)| d || m) {
            let top = pal.get(if marked { Hl::KiriMarked } else { Hl::Directory });
            for st in styles.iter_mut() {
                *st = st.over(top);
            }
        }
        // Full-width spaces stand out ('ideographicspace'); a search match
        // or a selection on top of one still shows as such.
        if ed.set.ideographicspace {
            for (i, _) in chars.iter().enumerate().filter(|(_, c)| **c == '\u{3000}') {
                styles[i] = styles[i].over(pal.get(Hl::KiriIdeographicSpace));
            }
        }
        // The changed text of a changed line.
        #[cfg(feature = "diff")]
        if let (Some(d), Some(diffview::Kind::Changed(o))) = (&diff, kind) {
            if len <= MAX_HL_LEN {
                for r in diffview::inline(&b.line_cow(l), &ed.bufs[d.other].line_cow(o)).0 {
                    for st in styles.iter_mut().take(r.end.min(len)).skip(r.start) {
                        *st = st.over(pal.get(Hl::DiffText));
                    }
                }
            }
        }
        let mut mark = |s: usize, e: usize, st: Style| {
            for x in styles.iter_mut().take(e.min(len + 1)).skip(s) {
                *x = st;
            }
        };
        if let Some(re) = &hl {
            if len <= MAX_HL_LEN {
                let line = b.line_cow(l);
                for (s, e) in search::line_matches(&line, re) {
                    mark(s, e, pal.full(Hl::Search));
                }
            }
        }
        if let Some((s, e)) = inc_match {
            if s.line == l {
                let end = if e.line == l { e.col } else { len };
                mark(s.col, end.max(s.col + 1), pal.full(Hl::IncSearch));
            }
        }
        // Whether the selection takes in the line break (drawn as a cell).
        let mut sel_end = false;
        let visual_st = pal.get(Hl::Visual);
        if let Some(blk) = block.filter(|k| l >= k.top && l <= k.bot) {
            let (s, e) = ed.block_chars(&blk, l);
            sel_end = s <= len && e > len;
            for st in styles.iter_mut().take(e).skip(s) {
                *st = st.over(visual_st);
            }
        } else if let Some((vs, ve)) = visual {
            if l >= vs.line && l <= ve.line {
                let (s, e) = if ed.mode == Mode::VisualLine {
                    (0, len + 1)
                } else {
                    let s = if l == vs.line { vs.col } else { 0 };
                    let e = if l == ve.line { ve.col + 1 } else { len + 1 };
                    (s, e)
                };
                sel_end = s <= len && e > len;
                for st in styles.iter_mut().take(e.min(len + 1)).skip(s) {
                    *st = st.over(visual_st);
                }
            }
        }

        let syms = list.as_ref().map(|lc| list_syms(&chars, lc)).unwrap_or_default();
        let eol = list.as_ref().and_then(|lc| lc.eol);
        if wrap {
            draw_wrapped(f, b, l, &styles, WrapArea { x0, y0: y as isize - skip as isize, top: y, bottom: y + shown, width: tw, ts, sel_end, pal: &pal }, &syms, eol);
            if let Some(cloud) = in_fog {
                f.fog(&pal, ed.set.fogdrift, y..y + shown, x0..ox + text_w, text_st, cloud);
            }
            if skip > 0 {
                // Like Neovim: the line is shown from its middle.
                f.text_until(ox, y, "<<<", nontext, ox + text_w);
            }
            if l != top && skip.min(line_rows - 1) + shown < line_rows {
                // Neovim's 'display' "lastline": the rest does not fit (not
                // for the first line, which then fills the window).
                let at = (ox + text_w).saturating_sub(3).max(ox);
                f.text_until(at, y + shown - 1, "@@@", nontext, ox + text_w);
            }
            row += shown;
            l += 1;
            continue;
        }

        let mut d = 0usize;
        let left = view.left;
        let put_vis = |f: &mut Frame, from: usize, to: usize, sym: &str, st: Style| {
            for k in from.max(left)..to.min(left + tw) {
                f.put(x0 + k - left, y, sym, st);
            }
        };
        for (ci, &c) in chars.iter().enumerate() {
            let cw = char_width(c, d, ts);
            if d >= left + tw {
                break;
            }
            let st = styles[ci];
            if d + cw > left {
                if let Some(sym) = syms.get(ci).copied().flatten() {
                    for k in 0..cw {
                        put_vis(f, d + k, d + k + 1, list_cell(sym, k, cw).encode_utf8(&mut [0; 4]), st.over(pal.get(Hl::Whitespace)));
                    }
                } else if c == '\t' {
                    put_vis(f, d, d + cw, " ", st);
                } else if (c as u32) < 0x20 || c == '\u{7f}' {
                    let ctl = if c == '\u{7f}' { '?' } else { char::from_u32(c as u32 + 0x40).unwrap_or('?') };
                    let cs = st.over(pal.get(Hl::SpecialKey));
                    put_vis(f, d, d + 1, "^", cs);
                    put_vis(f, d + 1, d + 2, ctl.encode_utf8(&mut [0; 4]), cs);
                } else if cw == 0 {
                    if d > left && d - left <= tw && y < f.h {
                        let idx = y * f.w + x0 + d - left - 1;
                        if idx < f.cells.len() {
                            f.cells[idx].sym.push(c);
                        }
                    }
                } else if cw == 2 && (d < left || d + 2 > left + tw) {
                    put_vis(f, d, d + 2, " ", st);
                } else {
                    let x = x0 + d - left;
                    f.put(x, y, c.encode_utf8(&mut [0; 4]), st);
                    if cw == 2 {
                        f.put(x + 1, y, "", st);
                    }
                }
            }
            d += cw;
        }
        // Show selected / highlighted line ends (e.g. empty lines in visual mode).
        if d >= left && d < left + tw {
            if let Some(c) = eol {
                f.put(x0 + d - left, y, c.encode_utf8(&mut [0; 4]), styles[len].over(pal.get(Hl::NonText)));
            } else if sel_end {
                f.put(x0 + d - left, y, " ", styles[len]);
            }
        }
        if let Some(cloud) = in_fog {
            f.fog(&pal, ed.set.fogdrift, y..y + 1, x0..ox + text_w, text_st, cloud);
        }
        row += 1;
        l += 1;
    }
    // The window's picture of fog (#171): its text area.
    if let Some(fog) = f.fog.as_mut().filter(|_| fogged) {
        fog.layers.push(mist::Layer { win: id, x: x0, y: oy, w: ox + text_w - x0, h: text_h });
    }

    // Separator between side-by-side windows.
    if r.sep {
        for y in oy..oy + r.h {
            f.put(ox + r.w - 1, y, "│", pal.full(Hl::WinSeparator));
        }
    }

    // Status line.
    let sy = oy + text_h;
    let end = ox + text_w;
    let bar = pal.full(if active { Hl::StatusLine } else { Hl::StatusLineNC });
    for x in ox..end {
        f.put(x, sy, " ", bar);
    }
    let mut x = ox;
    if active {
        let badge = match ed.mode {
            Mode::Normal | Mode::Command => Hl::KiriModeNormal,
            Mode::Insert => Hl::KiriModeInsert,
            Mode::Replace => Hl::KiriModeReplace,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => Hl::KiriModeVisual,
        };
        x = f.text_until(x, sy, &format!(" {} ", ed.mode.name()), pal.full(badge), end);
    }
    let pct = if nlines <= text_h {
        "All".to_string()
    } else if top == 0 {
        "Top".to_string()
    } else if top + text_h >= nlines {
        "Bot".to_string()
    } else {
        format!("{}%", top * 100 / (nlines - text_h))
    };
    let right = format!(
        "{}  {}  {}:{}  {} ",
        b.lang.map_or("text", |l| l.name),
        if b.crlf { "dos" } else { "unix" },
        cursor.line + 1,
        cursor.col + 1,
        pct
    );
    let rw = right.width();
    // The fog, with its members once sessions have joined it (#88).
    let fog = match &ed.fog_peers.members {
        _ if !ed.set.deepfog => String::new(),
        Some(m) => format!(" [fog {}]", m.len()),
        None => " [fog]".to_string(),
    };
    #[cfg(feature = "fogofwar")]
    let war = crate::builtin::fogofwar::status(ed, b);
    #[cfg(not(feature = "fogofwar"))]
    let war = "";
    let flag = format!("{}{fog}{war}", if b.modified() { " [+]" } else { "" });
    // The agents working in this session now (#81), on the active window.
    let flag = if active && ed.set.showagents && ed.agents > 0 { format!("{flag} 霧 {}", ed.agents) } else { flag };
    // The Claude Code sessions waiting for the person (#104), where it stands out.
    let wait = if active && ed.set.showagents && ed.waiting > 0 { format!("!{}", ed.waiting) } else { String::new() };
    let wait_w = if wait.is_empty() { 0 } else { wait.width() + 1 };
    let mut name = b.display_name();
    // Room for " name[+]". Like Vim, a long name is cut from the left to keep
    // the right part; only when that would leave the name fewer than 8
    // columns (narrow windows) is the right part dropped instead.
    let room = text_w.saturating_sub(x - ox + flag.width() + wait_w + 1);
    let show_right = room >= rw + 1 + name.width().min(8);
    let avail = if show_right { room - rw - 1 } else { room };
    if name.width() > avail {
        // Keep the tail of long paths: "<…/dir/file.rs".
        let mut acc = 0;
        let tail: Vec<char> = name.chars().rev().take_while(|c| {
            acc += char_width(*c, 0, 1);
            acc < avail
        }).collect();
        name = std::iter::once('<').chain(tail.into_iter().rev()).collect();
    }
    x = f.text_until(x, sy, &format!(" {name}{flag}"), bar, end);
    if !wait.is_empty() {
        x = f.text_until(x + 1, sy, &wait, pal.full(Hl::KiriAgentsWaiting), end);
    }
    if show_right && x + rw < end {
        f.text_until(end - rw, sy, &right, bar, end);
    }
}

/// Line `l` of picture `p` (#34) at row `y`, from column `from`: the cell of
/// each column, in the colour that is the image's id (nothing over it, so
/// that the colour reaches the terminal as it is).
#[cfg(feature = "image")]
#[allow(clippy::too_many_arguments)]
fn draw_picture_row(f: &mut Frame, p: &crate::builtin::picture::Placed, l: usize, x0: usize, y: usize, from: usize, tw: usize, bg: Option<Color>) {
    use crate::builtin::picture;
    let st = Style { fg: Some(picture::color(p.id)), bg, ..Style::default() };
    let row = l - p.line;
    for c in from..p.cols.min(from + tw) {
        f.put(x0 + c - from, y, &picture::cell(row, c), st);
    }
}

/// Where a wrapped line goes: screen rows `top..bottom` are the window's,
/// `y0` is the screen row of the line's first row (negative when scrolled
/// off), `x0` the first text column; `sel_end`: the selection takes in the
/// line break.
struct WrapArea<'a> {
    x0: usize,
    y0: isize,
    top: usize,
    bottom: usize,
    width: usize,
    ts: usize,
    sel_end: bool,
    pal: &'a Palette,
}

/// Draw line `l` wrapped at `a.width` cells (see `wrap::walk`).
fn draw_wrapped(f: &mut Frame, b: &Buffer, l: usize, styles: &[Style], a: WrapArea, syms: &[Option<ListSym>], eol: Option<char>) {
    let w = a.width.max(2);
    // Put `sym` at cell `cell` of the line (counted from its start), if the
    // row is in the window.
    let put = |f: &mut Frame, cell: usize, sym: &str, st: Style| -> Option<usize> {
        let y = a.y0 + (cell / w) as isize;
        if y < a.top as isize || y >= a.bottom as isize {
            return None;
        }
        let (x, y) = (a.x0 + cell % w, y as usize);
        f.put(x, y, sym, st);
        Some(y * f.w + x)
    };
    let mut prev: Option<usize> = None;
    let mut fillers = Vec::new();
    let end = wrap::walk(
        b,
        l,
        w,
        a.ts,
        |r, c| fillers.push(r * w + c),
        |ci, c, cell| {
            if a.y0 + cell.row as isize >= a.bottom as isize {
                return false;
            }
            let at = cell.row * w + cell.col;
            let st = styles[ci];
            if let Some(sym) = syms.get(ci).copied().flatten() {
                for k in 0..cell.width {
                    put(f, at + k, list_cell(sym, k, cell.width).encode_utf8(&mut [0; 4]), st.over(a.pal.get(Hl::Whitespace)));
                }
            } else if c == '\t' {
                for k in 0..cell.width {
                    put(f, at + k, " ", st);
                }
            } else if (c as u32) < 0x20 || c == '\u{7f}' {
                let ctl = if c == '\u{7f}' { '?' } else { char::from_u32(c as u32 + 0x40).unwrap_or('?') };
                let cs = st.over(a.pal.get(Hl::SpecialKey));
                put(f, at, "^", cs);
                put(f, at + 1, ctl.encode_utf8(&mut [0; 4]), cs);
            } else if cell.width == 0 {
                // A combining char joins the cell before it.
                if let Some(i) = prev {
                    f.cells[i].sym.push(c);
                }
                return true;
            } else {
                prev = put(f, at, c.encode_utf8(&mut [0; 4]), st);
                if cell.width == 2 {
                    put(f, at + 1, "", st);
                }
                return true;
            }
            prev = None;
            true
        },
    );
    // A double-width char moved to the next row leaves this in its place.
    for cell in fillers {
        put(f, cell, ">", a.pal.full(Hl::NonText));
    }
    // Show selected / highlighted line ends (e.g. empty lines in visual mode).
    let len = styles.len() - 1;
    // (A line that fills its last row has no cell left for 'listchars' eol:
    // Vim gives it one more row, this does not.)
    let fits = len == 0 || end.1 > 0;
    if let Some(c) = eol.filter(|_| fits) {
        put(f, end.0 * w + end.1, c.encode_utf8(&mut [0; 4]), styles[len].over(a.pal.get(Hl::NonText)));
    } else if a.sel_end {
        put(f, end.0 * w + end.1, " ", styles[len]);
    }
}

/// Screen cell of the active window's cursor (also for tests and RPC).
pub fn cursor_cell(ed: &Editor) -> Pos {
    let r = ed.win_rect(ed.win);
    let b = ed.buf();
    let ts = b.opt.tabstop;
    let gw = ed.gutter_width().min(r.text_w());
    let cur = b.cursor;
    let mut dcol = b.display_col(cur.line, cur.col, ts);
    // Like Vim, a Normal-mode cursor on a tab sits on its last cell; with
    // 'list', where the tab is drawn, on its first.
    let tab_end = !ed.set.list && !matches!(ed.mode, Mode::Insert | Mode::Replace) && b.char_at(cur) == Some('\t');
    if tab_end {
        dcol += char_width('\t', dcol, ts) - 1;
    }
    // Diff mode: the filler rows above it.
    #[cfg(feature = "diff")]
    let fill = diffview::fill_rows(ed, ed.win, b.top, cur.line);
    #[cfg(not(feature = "diff"))]
    let fill = 0;
    // Closed folds (#61): a row each; the cursor in one is at its start.
    let w = &ed.wins[ed.win_idx(ed.win)];
    let closed = if w.folds.list.is_empty() { Vec::new() } else { w.folds.closed_list(&w.opt) };
    if !closed.is_empty() {
        let tw = r.text_w().saturating_sub(gw).max(2);
        let wrap = ed.set.wrap;
        let rows = |l: usize| crate::fold::rows(&closed, l, |l| if wrap { wrap::rows(b, l, tw, ts) } else { 1 });
        let (line, at) = match crate::fold::lookup(&closed, cur.line) {
            Some((s, _)) => (s, 0),
            None if wrap => {
                let (crow, ccol) = wrap::place(b, cur.line, cur.col, tw, ts);
                (cur.line, crow * tw + ccol)
            }
            None => (cur.line, dcol.saturating_sub(b.left)),
        };
        let above: usize = (b.top.min(line)..line).map(rows).sum();
        let y = (above + fill + at / tw).saturating_sub(b.skip).min(r.text_h().saturating_sub(1));
        return Pos::new(r.y + y, r.x + (gw + at % tw).min(r.text_w().saturating_sub(1)));
    }
    if ed.set.wrap {
        let tw = r.text_w().saturating_sub(gw).max(2);
        let (crow, ccol) = wrap::place(b, cur.line, cur.col, tw, ts);
        let mut at = crow * tw + ccol;
        if tab_end {
            let d = b.display_col(cur.line, cur.col, ts);
            at += char_width('\t', d, ts) - 1;
        }
        let above: usize = (b.top..cur.line).map(|l| wrap::rows(b, l, tw, ts)).sum();
        let y = (above + fill + at / tw).saturating_sub(b.skip).min(r.text_h().saturating_sub(1));
        return Pos::new(r.y + y, r.x + gw + at % tw);
    }
    let x = (gw + dcol.saturating_sub(b.left)).min(r.text_w().saturating_sub(1));
    let y = (cur.line.saturating_sub(b.top) + fill).min(r.text_h().saturating_sub(1));
    Pos::new(r.y + y, r.x + x)
}

#[derive(Default)]
pub struct Terminal {
    prev: Option<Frame>,
    /// The pictures of fog on the terminal (#171).
    mist: mist::Painter,
}

impl Terminal {
    pub fn invalidate(&mut self) {
        self.prev = None;
    }

    /// A picture of fog is shown and drifts ('fogdrift'): the screen loop
    /// calls `drift` now and then.
    pub fn drifting(&self) -> bool {
        self.mist.drifting()
    }

    /// Move the fog of the last frame on (its pictures only: the cells
    /// are as they were).
    pub fn drift<W: Write>(&mut self, out: &mut W) -> io::Result<()> {
        let Some(f) = &self.prev else { return Ok(()) };
        let fog = self.mist.paint(f.fog.as_deref(), f.w, false);
        queue!(out, BeginSynchronizedUpdate)?;
        out.write_all(fog.as_bytes())?;
        queue!(out, MoveTo(f.cursor.0 as u16, f.cursor.1 as u16), EndSynchronizedUpdate)?;
        out.flush()
    }

    /// On quit: what deletes the pictures of fog.
    pub fn clear_fog(&mut self) -> String {
        self.mist.clear()
    }

    pub fn draw<W: Write>(&mut self, out: &mut W, f: &Frame) -> io::Result<()> {
        queue!(out, BeginSynchronizedUpdate, Hide)?;
        let full = self.prev.as_ref().is_none_or(|p| p.w != f.w || p.h != f.h);
        if full {
            queue!(out, SetAttribute(Attribute::Reset), Clear(ClearType::All))?;
        }
        for y in 0..f.h {
            let row = &f.cells[y * f.w..(y + 1) * f.w];
            if !full {
                if let Some(p) = &self.prev {
                    if &p.cells[y * f.w..(y + 1) * f.w] == row {
                        continue;
                    }
                }
            }
            queue!(out, MoveTo(0, y as u16), SetAttribute(Attribute::Reset))?;
            let mut cur = Style::default();
            for cell in row {
                if cell.sym.is_empty() {
                    continue;
                }
                if cell.style != cur {
                    queue!(out, SetAttribute(Attribute::Reset))?;
                    if let Some(c) = cell.style.fg {
                        queue!(out, SetForegroundColor(c))?;
                    }
                    if let Some(c) = cell.style.bg {
                        queue!(out, SetBackgroundColor(c))?;
                    }
                    if cell.style.bold {
                        queue!(out, SetAttribute(Attribute::Bold))?;
                    }
                    if cell.style.reverse {
                        queue!(out, SetAttribute(Attribute::Reverse))?;
                    }
                    if cell.style.italic {
                        queue!(out, SetAttribute(Attribute::Italic))?;
                    }
                    if cell.style.underline {
                        queue!(out, SetAttribute(Attribute::Underlined))?;
                    }
                    if cell.style.strike {
                        queue!(out, SetAttribute(Attribute::CrossedOut))?;
                    }
                    cur = cell.style;
                }
                queue!(out, Print(&cell.sym))?;
            }
            queue!(out, SetAttribute(Attribute::Reset))?;
        }
        // The fog over the text (#171), in the same frame.
        out.write_all(self.mist.paint(f.fog.as_deref(), f.w, full).as_bytes())?;
        let shape = match f.shape {
            Shape::Block => SetCursorStyle::SteadyBlock,
            Shape::Bar => SetCursorStyle::SteadyBar,
            Shape::Underline => SetCursorStyle::SteadyUnderScore,
        };
        queue!(out, MoveTo(f.cursor.0 as u16, f.cursor.1 as u16), shape, Show, EndSynchronizedUpdate)?;
        out.flush()?;
        self.prev = Some(f.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;

    #[test]
    fn renders_wide_and_tabs() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("\tあい\nx");
        ed.set.number = false;
        ed.resize(20, 5);
        let f = build(&ed, 20, 5);
        assert_eq!(f.row_text(0).trim_end(), "        あい");
        assert_eq!(f.row_text(1).trim_end(), "x");
        assert_eq!(f.row_text(2).trim_end(), "~");
        assert!(f.row_text(3).contains("NORMAL"));
        assert_eq!(f.cursor, (7, 0));
    }

    #[test]
    fn visual_cursor_on_line_break() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text("abc\nde");
        ed.set.number = false;
        ed.resize(10, 5);
        ed.feed_str("v$");
        let f = build(&ed, 10, 5);
        // The line break is selected and the cursor sits on it.
        assert_eq!(f.cursor, (3, 0));
        assert!(f.cells[3].style.reverse);
        ed.feed_str("<Esc>");
        assert_eq!(build(&ed, 10, 5).cursor, (2, 0));
    }

    #[test]
    fn horizontal_scroll() {
        let mut ed = Editor::new();
        ed.bufs[0] = Buffer::from_text(&"0123456789".repeat(5));
        ed.set.number = false;
        ed.set.wrap = false;
        ed.resize(10, 4);
        ed.feed_str("$");
        let f = build(&ed, 10, 4);
        assert_eq!(f.row_text(0), "0123456789");
        assert_eq!(f.cursor, (9, 0));
    }
}
