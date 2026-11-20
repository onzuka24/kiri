//! Pure cursor-motion and text-object primitives over a rope (char indices).

use ropey::Rope;

use crate::buffer::{Buffer, Pos};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Space,
    Word,
    Punct,
    Hira,
    Kata,
    Kanji,
}

/// Character class used for word motions. Japanese scripts get their own
/// classes so `w` stops at hiragana / katakana / kanji boundaries like Vim.
pub fn class(c: char, big: bool) -> Class {
    if c.is_whitespace() {
        return Class::Space;
    }
    if big {
        return Class::Word;
    }
    match c as u32 {
        0x3005 | 0x3007 => Class::Kanji, // 々 〇
        0x3040..=0x309F => Class::Hira,
        0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Class::Kata,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FFFF => Class::Kanji,
        0x3000..=0x303F | 0xFF01..=0xFF0F | 0xFF1A..=0xFF20 | 0xFF3B..=0xFF40 | 0xFF5B..=0xFF65 => {
            Class::Punct
        }
        _ if c.is_alphanumeric() || c == '_' => Class::Word,
        _ => Class::Punct,
    }
}

pub fn is_keyword_char(c: char) -> bool {
    class(c, false) == Class::Word
}

/// True if `i` is the start of an empty line (including an empty last line).
fn at_empty_line(r: &Rope, i: usize) -> bool {
    let len = r.len_chars();
    let starts_line = i == 0 || r.char(i - 1) == '\n';
    starts_line && (i == len || r.char(i) == '\n')
}

pub fn next_word_start(r: &Rope, idx: usize, big: bool) -> usize {
    let len = r.len_chars();
    if idx >= len {
        return len;
    }
    let mut i = idx;
    let c0 = class(r.char(i), big);
    if c0 != Class::Space {
        while i < len && class(r.char(i), big) == c0 {
            i += 1;
        }
    }
    while i < len {
        let c = r.char(i);
        if !c.is_whitespace() {
            break;
        }
        i += 1;
        if c == '\n' && at_empty_line(r, i) {
            return i;
        }
    }
    i
}

/// `w` after an operator (Vim's `fwd_word` with `eol`): `count` words like
/// `next_word_start`, except that the last one stops at the end of its line
/// instead of going on to the next line. Only an empty line stops the
/// motion; a line of only blanks is skipped like any other blanks.
pub fn next_word_start_op(r: &Rope, idx: usize, big: bool, count: usize) -> usize {
    let len = r.len_chars();
    let nul = |i: usize| i == len || r.char(i) == '\n';
    let cls = |i: usize| if nul(i) { Class::Space } else { class(r.char(i), big) };
    // One character on (Vim's `inc`), and whether that reached the end of a
    // line or the next line; `None` at the end of the buffer.
    let inc = |i: usize| match i {
        _ if i == len => None,
        _ if r.char(i) == '\n' => Some((i + 1, true)),
        _ => Some((i + 1, nul(i + 1))),
    };
    let mut i = idx;
    for k in (0..count).rev() {
        let sclass = cls(i);
        let Some((j, eol)) = inc(i) else { return i };
        i = j;
        if i == len || (eol && k == 0) {
            return i;
        }
        while sclass != Class::Space && cls(i) == sclass {
            let Some((j, eol)) = inc(i) else { return i };
            i = j;
            if eol && k == 0 {
                return i;
            }
        }
        while cls(i) == Class::Space && !at_empty_line(r, i) {
            let Some((j, eol)) = inc(i) else { return i };
            i = j;
            if eol && k == 0 {
                return i;
            }
        }
    }
    i
}

pub fn word_end(r: &Rope, idx: usize, big: bool) -> usize {
    let len = r.len_chars();
    if len == 0 {
        return 0;
    }
    let mut i = idx + 1;
    while i < len && r.char(i).is_whitespace() {
        i += 1;
    }
    if i >= len {
        return len - 1;
    }
    let c = class(r.char(i), big);
    while i + 1 < len && class(r.char(i + 1), big) == c {
        i += 1;
    }
    i
}

pub fn at_word_end(r: &Rope, idx: usize, big: bool) -> bool {
    let len = r.len_chars();
    idx + 1 >= len || class(r.char(idx + 1), big) != class(r.char(idx), big)
}

pub fn prev_word_start(r: &Rope, idx: usize, big: bool) -> usize {
    if idx == 0 {
        return 0;
    }
    let mut i = idx - 1;
    loop {
        if !r.char(i).is_whitespace() {
            break;
        }
        if at_empty_line(r, i) || i == 0 {
            return i;
        }
        i -= 1;
    }
    let cl = class(r.char(i), big);
    while i > 0 && class(r.char(i - 1), big) == cl {
        i -= 1;
    }
    i
}

pub fn prev_word_end(r: &Rope, idx: usize, big: bool) -> usize {
    let len = r.len_chars();
    if idx == 0 || len == 0 {
        return 0;
    }
    let mut i = idx.min(len - 1);
    let c0 = class(r.char(i), big);
    if c0 != Class::Space {
        while i > 0 && class(r.char(i - 1), big) == c0 {
            i -= 1;
        }
    }
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && r.char(i).is_whitespace() {
        if at_empty_line(r, i) {
            return i;
        }
        i -= 1;
    }
    i
}

/// Find `c` in the current line. Returns the target column.
pub fn find_in_line(b: &Buffer, pos: Pos, c: char, fwd: bool, till: bool, count: usize, skip_adjacent: bool) -> Option<usize> {
    let chars: Vec<char> = b.line_slice(pos.line).chars().collect();
    let mut col = pos.col;
    for k in 0..count.max(1) {
        let skip = till && skip_adjacent && k == 0;
        if fwd {
            let start = col + 1 + usize::from(skip);
            let off = chars.get(start..)?.iter().position(|&x| x == c)?;
            col = start + off;
        } else {
            let end = col.checked_sub(usize::from(skip))?;
            col = chars[..end.min(chars.len())].iter().rposition(|&x| x == c)?;
        }
    }
    Some(if till {
        if fwd {
            col - 1
        } else {
            col + 1
        }
    } else {
        col
    })
}

pub fn para_fwd(b: &Buffer, line: usize, count: usize) -> Pos {
    let last = b.last_line();
    let mut l = line;
    for _ in 0..count.max(1) {
        while l < last && b.is_blank_line(l) {
            l += 1;
        }
        while l < last && !b.is_blank_line(l) {
            l += 1;
        }
    }
    if l == last && !b.is_blank_line(l) {
        Pos::new(l, b.line_len(l))
    } else {
        Pos::new(l, 0)
    }
}

pub fn para_back(b: &Buffer, line: usize, count: usize) -> Pos {
    let mut l = line;
    for _ in 0..count.max(1) {
        while l > 0 && b.is_blank_line(l) {
            l -= 1;
        }
        while l > 0 && !b.is_blank_line(l) {
            l -= 1;
        }
    }
    Pos::new(l, 0)
}

fn scan_back(r: &Rope, idx: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut it = r.chars_at(idx);
    let mut i = idx;
    while let Some(c) = it.prev() {
        i -= 1;
        if c == close {
            depth += 1;
        } else if c == open {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
        }
    }
    None
}

fn scan_fwd(r: &Rope, from: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in (from..).zip(r.chars_at(from)) {
        if c == open {
            depth += 1;
        } else if c == close {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
        }
    }
    None
}

const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// `%`: jump from the first bracket at/after the cursor to its partner.
pub fn match_pair(b: &Buffer, pos: Pos) -> Option<Pos> {
    let ls = b.line_start(pos.line);
    let (off, c) = b
        .line_slice(pos.line)
        .chars()
        .enumerate()
        .skip(pos.col)
        .find(|(_, c)| "()[]{}".contains(*c))?;
    let idx = ls + off;
    for (o, cl) in PAIRS {
        if c == o {
            return scan_fwd(&b.text, idx + 1, o, cl).map(|i| b.idx_to_pos(i));
        }
        if c == cl {
            return scan_back(&b.text, idx, o, cl).map(|i| b.idx_to_pos(i));
        }
    }
    None
}

/// Innermost (or `nth`) bracket pair enclosing `idx`: (open, close) indices.
pub fn find_enclosing(r: &Rope, idx: usize, open: char, close: char, nth: usize) -> Option<(usize, usize)> {
    let len = r.len_chars();
    let mut o = if idx < len && r.char(idx) == open {
        Some(idx)
    } else {
        scan_back(r, idx, open, close)
    }?;
    for _ in 1..nth.max(1) {
        o = scan_back(r, o, open, close)?;
    }
    let m = scan_fwd(r, o + 1, open, close)?;
    Some((o, m))
}

/// Range [s, e) of a word text object around `idx`.
pub fn obj_word(b: &Buffer, pos: Pos, big: bool, around: bool) -> Option<(usize, usize)> {
    let ls = b.line_start(pos.line);
    let le = ls + b.line_len(pos.line);
    let r = &b.text;
    if ls == le {
        // Vim's `end_word` from an empty line: `aw` takes the line break and
        // the next word with the blanks before it, or stops at the next empty
        // line (the end is then that line's start, as for an inclusive motion).
        if !around || pos.line == b.last_line() {
            return None;
        }
        let mut e = le + 1;
        while e < r.len_chars() && r.char(e).is_whitespace() {
            if r.char(e) == '\n' && r.char(e - 1) == '\n' {
                return Some((ls, e));
            }
            e += 1;
        }
        if e == r.len_chars() {
            return Some((ls, e));
        }
        let cl = class(r.char(e), big);
        while e < r.len_chars() && r.char(e) != '\n' && class(r.char(e), big) == cl {
            e += 1;
        }
        return Some((ls, e));
    }
    let idx = (ls + pos.col).min(le - 1);
    let cl = class(r.char(idx), big);
    let (mut s, mut e) = (idx, idx + 1);
    while s > ls && class(r.char(s - 1), big) == cl {
        s -= 1;
    }
    while e < le && class(r.char(e), big) == cl {
        e += 1;
    }
    if around {
        if cl != Class::Space {
            let mut e2 = e;
            while e2 < le && r.char(e2).is_whitespace() {
                e2 += 1;
            }
            if e2 > e {
                e = e2;
            } else {
                while s > ls && r.char(s - 1).is_whitespace() {
                    s -= 1;
                }
            }
        } else if e < le {
            let cl2 = class(r.char(e), big);
            while e < le && class(r.char(e), big) == cl2 {
                e += 1;
            }
        }
    }
    Some((s, e))
}

/// Quote text object within the current line.
pub fn obj_quote(b: &Buffer, pos: Pos, q: char, around: bool) -> Option<(usize, usize)> {
    let chars: Vec<char> = b.line_slice(pos.line).chars().collect();
    let quotes: Vec<usize> = (0..chars.len())
        .filter(|&i| chars[i] == q && (i == 0 || chars[i - 1] != '\\'))
        .collect();
    let col = pos.col;
    let pair = quotes
        .as_chunks::<2>().0.iter()
        .find(|p| p[0] <= col && col <= p[1])
        .or_else(|| quotes.as_chunks::<2>().0.iter().find(|p| p[0] > col))?;
    let (a, z) = (pair[0], pair[1]);
    let ls = b.line_start(pos.line);
    if !around {
        return Some((ls + a + 1, ls + z));
    }
    let (mut s, mut e) = (a, z + 1);
    let mut e2 = e;
    while e2 < chars.len() && (chars[e2] == ' ' || chars[e2] == '\t') {
        e2 += 1;
    }
    if e2 > e {
        e = e2;
    } else {
        while s > 0 && (chars[s - 1] == ' ' || chars[s - 1] == '\t') {
            s -= 1;
        }
    }
    Some((ls + s, ls + e))
}

/// Result of a text object: a char range `[s, e)` or an inclusive line span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjRange {
    Chars(usize, usize),
    Lines(usize, usize),
}

/// Bracket pair for a text object: the `count`-th enclosing pair, or (like
/// Neovim) the next pair starting after the cursor, also on later lines.
fn bracket_pair(b: &Buffer, pos: Pos, open: char, close: char, count: usize) -> Option<(usize, usize)> {
    let r = &b.text;
    find_enclosing(r, b.pos_to_idx(pos), open, close, count).or_else(|| {
        if count > 1 {
            return None;
        }
        let from = b.pos_to_idx(pos);
        let o = (from..).zip(r.chars_at(from)).find(|(_, c)| *c == open)?.0;
        Some((o, scan_fwd(r, o + 1, open, close)?))
    })
}

/// Bracket text object. When `{` ends its line and `}` starts (after
/// indentation) its own line, the inner object is linewise, like Vim.
pub fn obj_bracket(b: &Buffer, pos: Pos, open: char, close: char, around: bool, count: usize) -> Option<ObjRange> {
    let r = &b.text;
    let (o, m) = bracket_pair(b, pos, open, close, count)?;
    if around {
        return Some(ObjRange::Chars(o, m + 1));
    }
    let (ol, ml) = (r.char_to_line(o), r.char_to_line(m));
    let close_at_line_start = r.slice(b.line_start(ml)..m).chars().all(|c| c == ' ' || c == '\t');
    if ml > ol && r.char(o + 1) == '\n' && close_at_line_start {
        if ml == ol + 1 {
            return Some(ObjRange::Chars(o + 1, o + 1));
        }
        return Some(ObjRange::Lines(ol + 1, ml - 1));
    }
    let mut s = o + 1;
    if s < m && r.char(s) == '\n' {
        s += 1;
    }
    Some(ObjRange::Chars(s.min(m), m))
}

/// Paragraph text object: inclusive line range.
/// `ip` / `ap`. Unlike `{` / `}`, lines of only blanks count as blank
/// (Vim's `linewhite()`).
pub fn obj_para(b: &Buffer, line: usize, around: bool, count: usize) -> (usize, usize) {
    let last = b.last_line();
    let blank = b.is_white_line(line);
    let mut a = line;
    while a > 0 && b.is_white_line(a - 1) == blank {
        a -= 1;
    }
    let mut z = line;
    for k in 0..count.max(1) {
        if k > 0 {
            if z >= last {
                break;
            }
            z += 1;
        }
        let bl = b.is_white_line(z);
        while z < last && b.is_white_line(z + 1) == bl {
            z += 1;
        }
    }
    if around {
        if z < last {
            let bl = b.is_white_line(z + 1);
            z += 1;
            while z < last && b.is_white_line(z + 1) == bl {
                z += 1;
            }
        } else {
            while a > 0 && b.is_white_line(a - 1) != blank {
                a -= 1;
            }
        }
    }
    (a, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rope(s: &str) -> Rope {
        Rope::from_str(s)
    }

    #[test]
    fn words() {
        let r = rope("foo.bar  baz\n\nqux");
        assert_eq!(next_word_start(&r, 0, false), 3);
        assert_eq!(next_word_start(&r, 3, false), 4);
        assert_eq!(next_word_start(&r, 4, false), 9);
        assert_eq!(next_word_start(&r, 0, true), 9);
        assert_eq!(next_word_start(&r, 9, false), 13); // empty line
        assert_eq!(next_word_start(&r, 13, false), 14);
        assert_eq!(word_end(&r, 0, false), 2);
        assert_eq!(word_end(&r, 2, false), 3);
        assert_eq!(prev_word_start(&r, 14, false), 13);
        assert_eq!(prev_word_start(&r, 13, false), 9);
        assert_eq!(prev_word_start(&r, 9, false), 4);
    }

    #[test]
    fn japanese_words() {
        let r = rope("日本語のテキストです");
        assert_eq!(next_word_start(&r, 0, false), 3);
        assert_eq!(next_word_start(&r, 3, false), 4);
        assert_eq!(next_word_start(&r, 4, false), 8);
    }

    #[test]
    fn brackets() {
        let b = Buffer::from_text("f(a, (b), c)");
        assert_eq!(match_pair(&b, Pos::new(0, 0)), Some(Pos::new(0, 11)));
        assert_eq!(obj_bracket(&b, Pos::new(0, 3), '(', ')', false, 1), Some(ObjRange::Chars(2, 11)));
        assert_eq!(obj_bracket(&b, Pos::new(0, 6), '(', ')', false, 2), Some(ObjRange::Chars(2, 11)));
        // Cursor before any bracket: use the next pair on the line.
        assert_eq!(obj_bracket(&b, Pos::new(0, 0), '(', ')', false, 1), Some(ObjRange::Chars(2, 11)));
        // Or on a later line.
        let b2 = Buffer::from_text("x\ny {z}");
        assert_eq!(obj_bracket(&b2, Pos::new(0, 0), '{', '}', false, 1), Some(ObjRange::Chars(5, 6)));
        let b = Buffer::from_text("fn x() {\n    a;\n    b;\n}");
        assert_eq!(obj_bracket(&b, Pos::new(1, 4), '{', '}', false, 1), Some(ObjRange::Lines(1, 2)));
    }

    #[test]
    fn quotes() {
        let b = Buffer::from_text(r#"say "hi there" ok"#);
        let (s, e) = obj_quote(&b, Pos::new(0, 6), '"', false).unwrap();
        assert_eq!(b.text.slice(s..e).to_string(), "hi there");
        let (s, e) = obj_quote(&b, Pos::new(0, 0), '"', true).unwrap();
        assert_eq!(b.text.slice(s..e).to_string(), "\"hi there\" ");
    }
}
