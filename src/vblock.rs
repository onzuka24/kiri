//! Visual block mode (`CTRL-V`): the block is a range of lines and of
//! display columns. Rules follow Neovim (checked with it):
//!
//! - A char cut by the block's left or right edge (a tab, a double-width
//!   char) counts by its cells: the cells inside are yanked as spaces, and
//!   deleting or replacing leaves spaces for the cells outside.
//! - Lines that end before the block ("short" lines) are left alone by `d`,
//!   `c`, `I`, `r`, `>`; `A` pads them with spaces up to the block's end.
//! - Yanking pads only lines that end before the block, to the block's
//!   width (to the longest line after `$`); the register keeps the width,
//!   used to line up text after a put block.

use crate::buffer::{char_width, Buffer, Pos};
use crate::editor::{Editor, Want};
use crate::parser::{Op, VForce};
use crate::register::Reg;

/// Lines `top..=bot`, display columns `left..right` (`None`: to the end of
/// each line, after `$`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub top: usize,
    pub bot: usize,
    pub left: usize,
    pub right: Option<usize>,
}

/// What of one line the block covers.
struct Part {
    /// Chars `start..end` overlap the block.
    start: usize,
    end: usize,
    /// Cells of the first / last of those chars outside the block.
    pre: usize,
    post: usize,
    /// The covered text, cut chars counted as spaces.
    inside: String,
    /// Cells covered (up to the line end).
    cells: usize,
    /// The line ends before the block.
    short: bool,
    /// Display width of the line.
    width: usize,
}

fn spaces(n: usize) -> String {
    " ".repeat(n)
}

fn part(b: &Buffer, line: usize, left: usize, right: Option<usize>, ts: usize) -> Part {
    let mut p = Part { start: b.line_len(line), end: 0, pre: 0, post: 0, inside: String::new(), cells: 0, short: false, width: 0 };
    let mut first = true;
    let mut v = 0;
    for (i, c) in b.line_slice(line).chars().enumerate() {
        let w = char_width(c, v, ts);
        let (cs, ce) = (v, v + w);
        v = ce;
        if ce <= left || right.is_some_and(|r| cs >= r) {
            continue;
        }
        if first {
            p.start = i;
            p.pre = left.saturating_sub(cs);
            first = false;
        }
        p.end = i + 1;
        let (from, to) = (cs.max(left), right.map_or(ce, |r| ce.min(r)));
        if from == cs && to == ce {
            p.inside.push(c);
        } else {
            p.inside.push_str(&spaces(to - from));
        }
        p.cells += to - from;
        p.post = right.map_or(0, |r| ce.saturating_sub(r));
    }
    p.width = v;
    p.short = v <= left;
    p.end = p.end.max(p.start);
    p
}

/// Make display column `vcol` of `line` a char boundary (a tab across it
/// becomes spaces; a double-width char across it is moved after it, with a
/// space before), pad a shorter line with spaces, and return the char index
/// at `vcol`.
fn split_at(b: &mut Buffer, line: usize, vcol: usize, ts: usize) -> usize {
    let mut v = 0;
    for (i, c) in b.line_slice(line).chars().enumerate() {
        if v == vcol {
            return i;
        }
        let w = char_width(c, v, ts);
        if v + w > vcol {
            let at = b.line_start(line) + i;
            let (before, new) = if c == '\t' {
                (vcol - v, spaces(v + w - v))
            } else {
                (vcol - v, format!("{}{c}", spaces(vcol - v)))
            };
            b.replace(at..at + 1, &new);
            return i + before;
        }
        v += w;
    }
    let len = b.line_len(line);
    if v < vcol {
        let at = b.line_end(line);
        b.insert(at, &spaces(vcol - v));
        return len + vcol - v;
    }
    len
}

/// Text typed by `I`, `A` or `c` in a block, to repeat on the other lines
/// when Insert mode ends.
#[derive(Clone, Debug)]
pub(crate) struct BlockInsert {
    /// Where typing started, and the line count then.
    start: Pos,
    line_count: usize,
    /// Lines to repeat it on.
    lines: Vec<usize>,
    /// Display column to insert at (`None`: the end of each line).
    vcol: Option<usize>,
    /// Pad lines shorter than `vcol` (`A`).
    pad: bool,
    /// The block's top line and left column: where the cursor ends.
    top: usize,
    left: usize,
}

impl Editor {
    /// The block of the current Visual block area.
    pub fn block(&self) -> Block {
        let (s, e) = self.visual_bounds();
        let b = self.buf();
        let ts = self.buf().opt.tabstop;
        let span = |p: Pos| {
            let v = b.display_col(p.line, p.col, ts);
            (v, v + b.char_at(p).map_or(1, |c| char_width(c, v, ts).max(1)))
        };
        let (a, c) = (self.vanchor_in_buffer(), b.cursor);
        let ((av, ae), (cv, ce)) = (span(a), span(c));
        let dollar = b.want(ts) == usize::MAX;
        Block { top: s.line, bot: e.line, left: av.min(cv), right: (!dollar).then_some(ae.max(ce)) }
    }

    /// Chars of `line` that block `blk` covers, as `(start, end)` indices.
    pub fn block_chars(&self, blk: &Block, line: usize) -> (usize, usize) {
        let p = part(self.buf(), line, blk.left, blk.right, self.buf().opt.tabstop);
        (p.start, p.end)
    }

    /// Keys that select, from the cursor, a block as large as `blk`.
    pub(crate) fn block_dot_keys(blk: &Block) -> String {
        let down = if blk.bot > blk.top { format!("{}j", blk.bot - blk.top) } else { String::new() };
        let across = match blk.right {
            None => "$".to_string(),
            Some(r) if r - blk.left > 1 => format!("{}l", r - blk.left - 1),
            Some(_) => String::new(),
        };
        format!("<C-v>{down}{across}")
    }

    pub(crate) fn block_reg(&self, blk: &Block) -> Reg {
        let b = self.buf();
        let ts = self.buf().opt.tabstop;
        let parts: Vec<Part> = (blk.top..=blk.bot).map(|l| part(b, l, blk.left, blk.right, ts)).collect();
        let longest = parts.iter().map(|p| p.width).max().unwrap_or(0);
        let width = blk.right.map_or(longest.saturating_sub(blk.left), |r| r - blk.left);
        let lines: Vec<String> = parts
            .into_iter()
            .map(|p| match blk.right {
                // A line that ends before the block (Vim's block_prep).
                Some(r) if p.width < blk.left => spaces(r - blk.left),
                // To the line ends: spaces from its end to the longest line's.
                None if p.width < blk.left => spaces(longest - p.width),
                _ => p.inside,
            })
            .collect();
        Reg { text: lines.join("\n"), linewise: false, block: Some(width) }
    }

    /// Put the cursor on the block's top left.
    fn cursor_to_block_start(&mut self, blk: &Block) {
        let ts = self.buf().opt.tabstop;
        let b = self.bufm();
        let col = b.col_for_display(blk.top, blk.left, ts);
        b.cursor = Pos::new(blk.top, col);
    }

    /// An operator on the Visual block (`d`, `c`, `y`, `>`, `<`, case).
    pub(crate) fn block_op(&mut self, op: Op, force: VForce, reg: Option<char>, n: usize) {
        let mut blk = self.block();
        if force == VForce::LineOrEol {
            blk.right = None;
        }
        self.exit_visual();
        let ts = self.buf().opt.tabstop;
        match op {
            Op::Yank => {
                let r = self.block_reg(&blk);
                self.regs.yank(reg, r);
                self.cursor_to_block_start(&blk);
            }
            Op::Delete | Op::Change => {
                let r = self.block_reg(&blk);
                if !self.buf().empty {
                    self.regs.delete(reg, r);
                }
                let parts: Vec<(usize, Part)> = (blk.top..=blk.bot).map(|l| (l, part(self.buf(), l, blk.left, blk.right, ts))).collect();
                let b = self.bufm();
                for (l, p) in &parts {
                    if !p.short {
                        let s = b.line_start(*l);
                        b.replace(s + p.start..s + p.end, &spaces(p.pre + p.post));
                    }
                }
                self.cursor_to_block_start(&blk);
                if op == Op::Change {
                    let lines = parts.iter().skip(1).filter(|(_, p)| !p.short).map(|(l, _)| *l).collect();
                    self.start_block_insert(lines, Some(blk.left), false, &blk);
                }
            }
            Op::Indent | Op::Dedent => {
                let amount = self.buf().opt.shiftwidth.max(1) * n;
                for l in blk.top..=blk.bot {
                    let p = part(self.buf(), l, blk.left, blk.right, ts);
                    if p.short {
                        continue;
                    }
                    let mut at = p.start;
                    if op == Op::Dedent && p.pre > 0 {
                        // `<` (Vim's shift_block): a char cut by the left
                        // edge turns into spaces, then the shift starts there.
                        let b = self.bufm();
                        let s = b.line_start(l) + p.start;
                        let w = b.display_col(l, p.start + 1, ts) - b.display_col(l, p.start, ts);
                        b.replace(s..s + 1, &spaces(w));
                        at = p.start + p.pre;
                    }
                    self.block_shift(l, at, blk.left, amount, op == Op::Indent);
                }
                self.cursor_to_block_start(&blk);
            }
            // Formatting works on lines; `visual_key` sends it there.
            Op::Format | Op::FormatKeep | Op::Comment | Op::Fold | Op::FoldDelete(_) => {} // by lines: not here
            Op::Lower | Op::Upper | Op::Toggle => {
                for l in blk.top..=blk.bot {
                    let p = part(self.buf(), l, blk.left, blk.right, ts);
                    let b = self.bufm();
                    let s = b.line_start(l);
                    let old: Vec<char> = b.text.slice(s + p.start..s + p.end).chars().collect();
                    // Only whole chars inside the block change.
                    let first_cut = p.pre > 0;
                    let last_cut = p.post > 0;
                    let new: String = old
                        .iter()
                        .enumerate()
                        .map(|(i, &c)| {
                            if (i == 0 && first_cut) || (i + 1 == old.len() && last_cut) {
                                c.to_string()
                            } else {
                                crate::editor::case_map(c, op)
                            }
                        })
                        .collect();
                    if new != old.iter().collect::<String>() {
                        b.replace(s + p.start..s + p.end, &new);
                    }
                }
                self.cursor_to_block_start(&blk);
            }
        }
    }

    /// `>` / `<` on line `l` of a block whose first covered char is `at`:
    /// add whitespace there, or take some from the whitespace starting
    /// there.
    fn block_shift(&mut self, l: usize, at: usize, left: usize, amount: usize, right: bool) {
        let (ts, et) = (self.buf().opt.tabstop, self.buf().opt.expandtab);
        let b = self.bufm();
        let chars: Vec<char> = b.line_slice(l).chars().collect();
        let v0 = b.display_col(l, at, ts);
        let ws_end = (at..chars.len()).find(|&i| chars[i] != ' ' && chars[i] != '\t').unwrap_or(chars.len());
        let ws = b.display_col(l, ws_end, ts) - v0;
        let new_ws = if right { ws + amount } else { ws - amount.min(ws.saturating_sub(left.saturating_sub(v0))) };
        // Fill from column v0 to v0 + new_ws.
        let fill = if et {
            spaces(new_ws)
        } else {
            let mut s = String::new();
            let mut v = v0;
            while v + (ts - v % ts) <= v0 + new_ws {
                s.push('\t');
                v += ts - v % ts;
            }
            s + &spaces(v0 + new_ws - v)
        };
        let s = b.line_start(l);
        let old: String = chars[at..ws_end].iter().collect();
        if old != fill {
            b.replace(s + at..s + ws_end, &fill);
        }
    }

    /// `r{c}` on the Visual block: every covered cell becomes `c`.
    pub(crate) fn block_replace(&mut self, c: char) {
        let blk = self.block();
        self.exit_visual();
        let ts = self.buf().opt.tabstop;
        for l in blk.top..=blk.bot {
            let p = part(self.buf(), l, blk.left, blk.right, ts);
            if p.short {
                continue;
            }
            let new = format!("{}{}{}", spaces(p.pre), c.to_string().repeat(p.cells), spaces(p.post));
            let b = self.bufm();
            let s = b.line_start(l);
            b.replace(s + p.start..s + p.end, &new);
        }
        self.cursor_to_block_start(&blk);
    }

    /// `I` / `A` on the Visual block: type on the first line, then the text
    /// is repeated on the others (see `finish_block_insert`).
    pub(crate) fn block_insert(&mut self, append: bool) {
        let blk = self.block();
        self.exit_visual();
        let ts = self.buf().opt.tabstop;
        let (vcol, pad) = match (append, blk.right) {
            (false, _) => (Some(blk.left), false),
            (true, Some(r)) => (Some(r), true),
            (true, None) => (None, false),
        };
        let lines: Vec<usize> = (blk.top + 1..=blk.bot)
            .filter(|&l| append || !part(self.buf(), l, blk.left, blk.right, ts).short)
            .collect();
        let b = self.bufm();
        let col = match vcol {
            Some(v) => split_at(b, blk.top, v, ts),
            None => b.line_len(blk.top),
        };
        b.cursor = Pos::new(blk.top, col);
        self.start_block_insert(lines, vcol, pad, &blk);
    }

    fn start_block_insert(&mut self, lines: Vec<usize>, vcol: Option<usize>, pad: bool, blk: &Block) {
        let start = self.buf().cursor;
        self.block_insert = Some(BlockInsert { start, line_count: self.buf().line_count(), lines, vcol, pad, top: blk.top, left: blk.left });
        self.start_insert_here();
    }

    /// When Insert mode started by `I`, `A` or `c` on a block ends: repeat
    /// what was typed on the first line, if it stayed on that line. Returns
    /// where the cursor goes: the block's top left.
    pub(crate) fn finish_block_insert(&mut self) -> Option<Pos> {
        let bi = self.block_insert.take()?;
        let ts = self.buf().opt.tabstop;
        let b = self.buf();
        let home = Pos::new(bi.top, b.col_for_display(bi.top, bi.left, ts));
        let cur = b.cursor;
        if cur.line != bi.start.line || cur.col < bi.start.col || b.line_count() != bi.line_count {
            return Some(home);
        }
        let s = b.line_start(cur.line);
        let text = b.text.slice(s + bi.start.col..s + cur.col).to_string();
        if text.is_empty() {
            return Some(home);
        }
        let b = self.bufm();
        for &l in &bi.lines {
            match bi.vcol {
                None => {
                    let at = b.line_end(l);
                    b.insert(at, &text);
                }
                Some(v) => {
                    let width = b.display_col(l, b.line_len(l), ts);
                    if width < v && !bi.pad {
                        continue;
                    }
                    let col = split_at(b, l, v, ts);
                    let at = b.line_start(l) + col;
                    b.insert(at, &text);
                }
            }
        }
        Some(home)
    }

    /// Put a blockwise register: line `i` of it goes into line `cursor + i`
    /// at the cursor's column (after the cursor char for `p`), adding lines
    /// at the end and padding short lines with spaces.
    pub(crate) fn put_block(&mut self, r: &Reg, after: bool, n: usize) {
        let ts = self.buf().opt.tabstop;
        let parts: Vec<&str> = r.text.split('\n').collect();
        let width = r.block.unwrap_or_else(|| parts.iter().map(|t| t.chars().fold(0, |v, c| v + char_width(c, v, ts))).max().unwrap_or(0));
        let b = self.bufm();
        let cur = b.cursor;
        let mut vcol = b.display_col(cur.line, cur.col, ts);
        if after && b.line_len(cur.line) > 0 {
            vcol += b.char_at(cur).map_or(0, |c| char_width(c, vcol, ts));
        }
        let mut start_col = 0;
        for (i, t) in parts.iter().enumerate() {
            let l = cur.line + i;
            if l > b.last_line() {
                let at = b.text.len_chars();
                b.insert(at, "\n");
            }
            let col = split_at(b, l, vcol, ts);
            // Text after the block keeps its column: pad each piece to the
            // block's width, except at the end of a line.
            let w = t.chars().fold(0, |v, c| v + char_width(c, v, ts));
            let piece = t.repeat(n);
            let piece = if col < b.line_len(l) { piece + &spaces(width.saturating_sub(w) * n) } else { piece };
            let at = b.line_start(l) + col;
            b.insert(at, &piece);
            if i == 0 {
                start_col = col;
            }
        }
        b.cursor = Pos::new(cur.line, start_col);
    }

    /// `O` in a block: to the other corner on the same line.
    pub(crate) fn block_swap_corner(&mut self) {
        let ts = self.buf().opt.tabstop;
        let a = self.vanchor_in_buffer();
        let b = self.bufm();
        let c = b.cursor;
        let (av, cv) = (b.display_col(a.line, a.col, ts), b.display_col(c.line, c.col, ts));
        let new_c = Pos::new(c.line, b.col_for_display(c.line, av, ts));
        let new_a = Pos::new(a.line, b.col_for_display(a.line, cv, ts));
        b.cursor = new_c;
        self.vanchor = new_a;
        self.want = Want::Update;
    }
}
