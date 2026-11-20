//! Rendering: build a cell grid from editor state, then emit only rows that
//! changed since the previous frame (inside a synchronized update).

use std::io::{self, Write};

use crossterm::cursor::{Hide, MoveTo, SetCursorStyle, Show};
use crossterm::style::{Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor};
use crossterm::terminal::{BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate};
use crossterm::queue;
use unicode_width::UnicodeWidthStr;

use crate::buffer::{char_width, Buffer, Pos};
use crate::builtin::diffview;
use crate::editor::{CmdKind, Editor, Mode};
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
}

impl Style {
    fn fg(c: Color) -> Style {
        Style { fg: Some(c), ..Default::default() }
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
}

impl Frame {
    fn new(w: usize, h: usize) -> Frame {
        Frame { w, h, cells: vec![Cell::default(); w * h], cursor: (0, 0), shape: Shape::Block }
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
    fn text_until(&mut self, mut x: usize, y: usize, s: &str, style: Style, end: usize) -> usize {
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

fn tok_style(t: Tok) -> Style {
    match t {
        Tok::Normal => Style::default(),
        Tok::Keyword => Style::fg(Color::Magenta),
        Tok::Type => Style::fg(Color::Yellow),
        Tok::Str => Style::fg(Color::Green),
        Tok::Comment => Style::fg(Color::DarkGrey),
        Tok::Number => Style::fg(Color::Cyan),
        Tok::Function => Style::fg(Color::Blue),
        Tok::Heading => Style { fg: Some(Color::Magenta), bold: true, ..Default::default() },
        Tok::Added => Style::fg(Color::Green),
        Tok::Removed => Style::fg(Color::Red),
    }
}

const MAX_HL_LEN: usize = 5000;

pub fn build(ed: &Editor, w: usize, h: usize) -> Frame {
    let mut f = Frame::new(w, h);
    if w < 4 || h < 3 {
        return f;
    }
    // The tab line: a label per tab page, the current one plain and the
    // others on the bar, as in Vim.
    if ed.tabline_rows() > 0 {
        let bar = Style { fg: Some(Color::Grey), bg: Some(Color::AnsiValue(238)), ..Default::default() };
        for x in 0..w {
            f.put(x, 0, " ", bar);
        }
        let mut x = 0;
        for i in 0..ed.tabs.len() {
            let st = if i == ed.tab { Style { bold: true, ..Default::default() } } else { bar };
            x = f.text_until(x, 0, &format!(" {} ", ed.tab_label(i)), st, w);
        }
    }
    for (id, r) in ed.rects() {
        if r.text_w() == 0 || r.h == 0 {
            continue;
        }
        let (bi, view) = ed.win_state(id);
        draw_window(&mut f, ed, &ed.bufs[bi], view, r, id == ed.win, diffview::shown(ed, id));
    }

    // Command / message line(s).
    let cy = h - 1;
    match ed.mode {
        Mode::Command => {
            let prefix = match ed.cmd_kind {
                CmdKind::Ex => ":",
                CmdKind::Search(true) => "/",
                CmdKind::Search(false) => "?",
                CmdKind::Prompt => ed.explorer.prompt(),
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
            let x = f.text(0, cy, &visible, Style::default());
            f.cursor = (x.min(w - 1), cy);
            f.shape = Shape::Bar;
            return f;
        }
        _ => {
            // Columns used on the last row, so the pending keys do not cover them.
            let mut used = 0;
            if let Some((m, err)) = &ed.msg {
                let st = if *err { Style { fg: Some(Color::Red), bold: true, ..Default::default() } } else { Style::default() };
                let lines: Vec<&str> = m.lines().collect();
                let start_row = h - lines.len().min(h);
                for (k, line) in lines.iter().enumerate().skip(lines.len().saturating_sub(h)) {
                    let y = start_row + k - lines.len().saturating_sub(h);
                    if lines.len() > 1 {
                        f.fill_row(y, Style::default());
                    }
                    let st = if lines.len() > 1 && k == lines.len() - 1 { Style::fg(Color::Green) } else { st };
                    used = f.text(0, y, line, st);
                }
            } else if matches!(ed.mode, Mode::Insert | Mode::Replace | Mode::Visual | Mode::VisualLine | Mode::VisualBlock) {
                let s = match ed.mode {
                    Mode::Insert => "-- INSERT --",
                    Mode::Replace => "-- REPLACE --",
                    Mode::Visual => "-- VISUAL --",
                    Mode::VisualBlock => "-- VISUAL BLOCK --",
                    _ => "-- VISUAL LINE --",
                };
                used = f.text(0, cy, s, Style { bold: true, ..Default::default() });
            }
            if let Some((r, _)) = &ed.recording {
                if ed.msg.is_none() {
                    let x = if matches!(ed.mode, Mode::Normal) { 0 } else { 20 };
                    used = f.text(x, cy, &format!("recording @{r}"), Style::default());
                }
            }
            // Pending keys (Vim's 'showcmd') near the right, after what is there.
            let pend: String = ed.pending_display().chars().take(10).collect();
            let x = w.saturating_sub(12).max(used + 1);
            if !pend.is_empty() && x + pend.width() <= w {
                f.text(x, cy, &pend, Style::default());
            }
        }
    }

    let c = cursor_cell(ed);
    f.cursor = (c.col.min(w - 1), c.line.min(h - 1));
    f.shape = match ed.mode {
        Mode::Insert => Shape::Bar,
        Mode::Replace => Shape::Underline,
        _ => Shape::Block,
    };
    f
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

/// The colour of the marks 'showmarks' shows.
const MARK: Color = Color::Cyan;

/// The colour of a sign: errors red, warnings yellow, the others blue.
fn sign_colour(kind: char) -> Color {
    match kind {
        'E' => Color::Red,
        'W' => Color::Yellow,
        _ => Color::Blue,
    }
}

/// The colour of text in the deep fog: grey, still readable.
const FOG: Color = Color::AnsiValue(244);

/// Diff mode: the backgrounds of added and changed lines and of the
/// changed text in them (Neovim's DiffAdd, DiffChange, DiffText), and the
/// filler rows (DiffDelete).
const DIFF_ADD: Color = Color::AnsiValue(22);
const DIFF_CHANGE: Color = Color::AnsiValue(239);
const DIFF_TEXT: Color = Color::AnsiValue(30);
const DIFF_DELETE: Style = Style { fg: Some(Color::Red), bg: None, bold: true, reverse: false };

fn list_style(st: Style) -> Style {
    Style { fg: Some(Color::DarkGrey), ..st }
}

fn draw_window(f: &mut Frame, ed: &Editor, b: &Buffer, view: View, r: Rect, active: bool, diff: Option<diffview::Shown>) {
    let ts = b.opt.tabstop;
    let list = ed.set.list.then(|| ListChars::parse(&ed.set.listchars).unwrap_or_default());
    let (ox, oy) = (r.x, r.y);
    let text_h = r.text_h();
    let text_w = r.text_w();
    let gw = window::gutter_width(b, &ed.set).min(text_w);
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
    // A directory listing (#14): per line, a directory? marked?
    let entries = ed.explorer.line_kinds(b.id);
    let visual = (active && matches!(ed.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock)).then(|| ed.visual_bounds());
    let block = (active && ed.mode == Mode::VisualBlock).then(|| ed.block());
    let inc_match = if active { ed.inc_match } else { None };
    // Another window may have shortened the buffer since this view was fixed.
    let top = view.top.min(b.last_line());
    let cursor = view.cursor;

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
    let nontext = Style::fg(Color::Blue);
    let (mut row, mut l) = (0, top);
    let mut filled = None;
    while row < text_h {
        let y = oy + row;
        // Diff mode: filler rows above the line, where the other side has
        // lines this one has not.
        if let Some(d) = diff.as_ref().filter(|_| filled != Some(l)) {
            filled = Some(l);
            let n = if l == top { d.topfill } else { d.align.fill_above(d.side, l) }.min(text_h - row);
            for k in 0..n {
                for x in x0..ox + text_w {
                    f.put(x, y + k, "-", DIFF_DELETE);
                }
            }
            row += n;
            continue;
        }
        if l >= nlines {
            f.put(ox, y, "~", nontext);
            row += 1;
            continue;
        }
        let is_cur = l == cursor.line;
        let line_bg = if ed.set.cursorline && is_cur { Some(Color::AnsiValue(236)) } else { None };
        let kind = diff.as_ref().and_then(|d| d.align.kind(d.side, l));
        let diff_bg = kind.map(|k| if k == diffview::Kind::Added { DIFF_ADD } else { DIFF_CHANGE });
        let text_bg = diff_bg.or(line_bg);
        // Screen rows of this line in the window: all of it, less the rows
        // scrolled off the top line, cut at the bottom.
        let skip = if wrap && l == top { view.skip } else { 0 };
        let line_rows = if wrap { wrap::rows(b, l, tw, ts) } else { 1 };
        let shown = (line_rows - skip.min(line_rows - 1)).min(text_h - row);
        for k in 0..shown {
            if let Some(bg) = line_bg {
                for x in 0..text_w {
                    f.put(ox + x, y + k, " ", Style { bg: Some(bg), ..Default::default() });
                }
            }
            if let Some(bg) = diff_bg {
                for x in x0..ox + text_w {
                    f.put(x, y + k, " ", Style { bg: Some(bg), ..Default::default() });
                }
            }
        }
        let mw = if ed.set.showmarks || signs { 2 } else { 0 };
        if gw > mw && skip == 0 {
            let num = if ed.set.relativenumber && !is_cur { l.abs_diff(cursor.line) } else { l + 1 };
            let s = format!("{:>width$} ", num, width = gw - mw - 1);
            let st = if is_cur { Style { fg: Some(Color::Yellow), bg: line_bg, ..Default::default() } } else { Style::fg(Color::DarkGrey) };
            f.text_until(ox + mw, y, &s, st, ox + gw);
        }
        if mw > 0 && gw >= mw && skip == 0 {
            // A sign wins over a mark on the same line.
            let (s, fg) = match b.signs.iter().find(|s| s.line == l).filter(|_| signs) {
                Some(s) => (format!("{}>", s.kind), sign_colour(s.kind)),
                None => (format!("{} ", marks.iter().find(|(ml, _)| *ml == l).map_or(' ', |&(_, c)| c)), MARK),
            };
            f.text_until(ox, y, &s, Style { fg: Some(fg), bg: line_bg, ..Default::default() }, ox + mw);
        }
        let len = b.line_len(l);
        let chars: Vec<char> = b.line_slice(l).chars().collect();
        let mut styles = vec![Style { bg: text_bg, ..Default::default() }; len + 1];
        if let Some(lang) = lang {
            if len <= MAX_HL_LEN {
                for (i, t) in syntax::highlight(lang, &chars, &mut in_block).into_iter().enumerate() {
                    styles[i] = Style { bg: text_bg, ..tok_style(t) };
                }
            }
        }
        // Deep fog: lines changed from outside are in fog, their text still
        // readable. Search matches and the selection still show over it.
        if fog.iter().any(|&(a, z)| a <= l && l <= z) {
            for st in styles.iter_mut() {
                st.fg = Some(FOG);
            }
        }
        // Directories in blue, marked entries in bold yellow.
        if let Some(&(_, marked)) = entries.get(l).filter(|&&(d, m)| d || m) {
            for st in styles.iter_mut() {
                st.fg = Some(if marked { Color::Yellow } else { Color::Blue });
                st.bold = marked;
            }
        }
        // Full-width spaces stand out ('ideographicspace'); a search match
        // or a selection on top of one still shows as such.
        if ed.set.ideographicspace {
            for (i, _) in chars.iter().enumerate().filter(|(_, c)| **c == '\u{3000}') {
                styles[i].bg = Some(Color::DarkGreen);
            }
        }
        // The changed text of a changed line.
        if let (Some(d), Some(diffview::Kind::Changed(o))) = (&diff, kind) {
            if len <= MAX_HL_LEN {
                for r in diffview::inline(&b.line_cow(l), &ed.bufs[d.other].line_cow(o)).0 {
                    for st in styles.iter_mut().take(r.end.min(len)).skip(r.start) {
                        st.bg = Some(DIFF_TEXT);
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
                    mark(s, e, Style { fg: Some(Color::Black), bg: Some(Color::Yellow), ..Default::default() });
                }
            }
        }
        if let Some((s, e)) = inc_match {
            if s.line == l {
                let end = if e.line == l { e.col } else { len };
                mark(s.col, end.max(s.col + 1), Style { fg: Some(Color::Black), bg: Some(Color::DarkYellow), ..Default::default() });
            }
        }
        if let Some(blk) = block.filter(|k| l >= k.top && l <= k.bot) {
            let (s, e) = ed.block_chars(&blk, l);
            for st in styles.iter_mut().take(e).skip(s) {
                st.reverse = true;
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
                for st in styles.iter_mut().take(e.min(len + 1)).skip(s) {
                    st.reverse = true;
                }
            }
        }

        let syms = list.as_ref().map(|lc| list_syms(&chars, lc)).unwrap_or_default();
        let eol = list.as_ref().and_then(|lc| lc.eol);
        if wrap {
            draw_wrapped(f, b, l, &styles, WrapArea { x0, y0: y as isize - skip as isize, top: y, bottom: y + shown, width: tw, ts }, &syms, eol);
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
                        put_vis(f, d + k, d + k + 1, list_cell(sym, k, cw).encode_utf8(&mut [0; 4]), list_style(st));
                    }
                } else if c == '\t' {
                    put_vis(f, d, d + cw, " ", st);
                } else if (c as u32) < 0x20 || c == '\u{7f}' {
                    let ctl = if c == '\u{7f}' { '?' } else { char::from_u32(c as u32 + 0x40).unwrap_or('?') };
                    let cs = Style { fg: Some(Color::Blue), ..st };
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
                f.put(x0 + d - left, y, c.encode_utf8(&mut [0; 4]), Style { fg: Some(Color::Blue), ..styles[len] });
            } else if styles[len].reverse {
                f.put(x0 + d - left, y, " ", styles[len]);
            }
        }
        row += 1;
        l += 1;
    }

    // Separator between side-by-side windows.
    if r.sep {
        for y in oy..oy + r.h {
            f.put(ox + r.w - 1, y, "│", Style::fg(Color::DarkGrey));
        }
    }

    // Status line.
    let sy = oy + text_h;
    let end = ox + text_w;
    let bar = if active {
        Style { reverse: true, ..Default::default() }
    } else {
        Style { fg: Some(Color::Grey), bg: Some(Color::AnsiValue(238)), ..Default::default() }
    };
    for x in ox..end {
        f.put(x, sy, " ", bar);
    }
    let mut x = ox;
    if active {
        let mode_bg = match ed.mode {
            Mode::Normal | Mode::Command => Color::Blue,
            Mode::Insert => Color::Green,
            Mode::Replace => Color::Red,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => Color::Magenta,
        };
        x = f.text_until(x, sy, &format!(" {} ", ed.mode.name()), Style { fg: Some(Color::Black), bg: Some(mode_bg), bold: true, reverse: false }, end);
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
    let flag = match (b.modified(), ed.set.deepfog) {
        (true, true) => " [+] [fog]",
        (false, true) => " [fog]",
        (true, false) => " [+]",
        (false, false) => "",
    };
    // The agents working in this session now (#81), on the active window.
    let flag = if active && ed.set.showagents && ed.agents > 0 { format!("{flag} 霧 {}", ed.agents) } else { flag.to_string() };
    let mut name = b.display_name();
    // Room for " name[+]". Like Vim, a long name is cut from the left to keep
    // the right part; only when that would leave the name fewer than 8
    // columns (narrow windows) is the right part dropped instead.
    let room = text_w.saturating_sub(x - ox + flag.width() + 1);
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
    if show_right && x + rw < end {
        f.text_until(end - rw, sy, &right, bar, end);
    }
}

/// Where a wrapped line goes: screen rows `top..bottom` are the window's,
/// `y0` is the screen row of the line's first row (negative when scrolled
/// off), `x0` the first text column.
struct WrapArea {
    x0: usize,
    y0: isize,
    top: usize,
    bottom: usize,
    width: usize,
    ts: usize,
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
                    put(f, at + k, list_cell(sym, k, cell.width).encode_utf8(&mut [0; 4]), list_style(st));
                }
            } else if c == '\t' {
                for k in 0..cell.width {
                    put(f, at + k, " ", st);
                }
            } else if (c as u32) < 0x20 || c == '\u{7f}' {
                let ctl = if c == '\u{7f}' { '?' } else { char::from_u32(c as u32 + 0x40).unwrap_or('?') };
                let cs = Style { fg: Some(Color::Blue), ..st };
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
        put(f, cell, ">", Style::fg(Color::Blue));
    }
    // Show selected / highlighted line ends (e.g. empty lines in visual mode).
    let len = styles.len() - 1;
    // (A line that fills its last row has no cell left for 'listchars' eol:
    // Vim gives it one more row, this does not.)
    let fits = len == 0 || end.1 > 0;
    if let Some(c) = eol.filter(|_| fits) {
        put(f, end.0 * w + end.1, c.encode_utf8(&mut [0; 4]), Style { fg: Some(Color::Blue), ..styles[len] });
    } else if styles[len].reverse {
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
    let fill = diffview::fill_rows(ed, ed.win, b.top, cur.line);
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
}

impl Terminal {
    pub fn invalidate(&mut self) {
        self.prev = None;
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
                    cur = cell.style;
                }
                queue!(out, Print(&cell.sym))?;
            }
            queue!(out, SetAttribute(Attribute::Reset))?;
        }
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
