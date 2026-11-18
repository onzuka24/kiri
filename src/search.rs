//! Regex search and `:substitute`, operating line by line on the rope.
//!
//! Patterns use Vim syntax: "magic" by default (`\(\)`, `\|`, `\+`, `\?`,
//! `\{n,m}`, `\<\>`, `\s\d\w\a\l\u\x`...), and `\v` switches to "very magic"
//! where the rest is taken as (Rust) regex syntax. `\c` / `\C` force case.

use regex::{Captures, Regex, RegexBuilder};
use ropey::RopeBuilder;

use crate::buffer::{Buffer, Pos};

#[derive(Clone, Copy, PartialEq, Eq)]
enum MagicLevel {
    Very,
    Magic,
    No,
}

/// Translate a Vim pattern to Rust regex syntax. Returns the regex source and
/// an explicit case setting from `\c` / `\C`.
pub fn vim_to_rust(pat: &str) -> Result<(String, Option<bool>), String> {
    let c: Vec<char> = pat.chars().collect();
    let mut out = String::with_capacity(pat.len() + 8);
    let mut mode = MagicLevel::Magic;
    let mut case = None;
    let mut i = 0;
    let at_atom_start = |out: &str| out.is_empty() || out.ends_with('(') || out.ends_with('|') || out.ends_with("(?:");
    let ends_branch = |c: &[char], j: usize| j >= c.len() || (c[j] == '\\' && matches!(c.get(j + 1), Some(')') | Some('|')));
    while i < c.len() {
        let ch = c[i];
        if ch == '\\' && i + 1 < c.len() {
            let n = c[i + 1];
            i += 2;
            match n {
                'v' => mode = MagicLevel::Very,
                'm' | 'M' => mode = MagicLevel::Magic,
                'V' => mode = MagicLevel::No,
                'c' => case = Some(true),
                'C' => case = Some(false),
                '<' | '>' => out.push_str("\\b"),
                '(' | ')' | '|' | '+' | '?' | '=' | '{' if mode == MagicLevel::Very => {
                    out.push('\\');
                    out.push(n);
                }
                '(' => out.push('('),
                ')' => out.push(')'),
                '|' => out.push('|'),
                '+' => out.push('+'),
                '?' | '=' => out.push('?'),
                '%' if c.get(i) == Some(&'(') => {
                    out.push_str("(?:");
                    i += 1;
                }
                '{' => {
                    let mut body = String::new();
                    while i < c.len() && c[i] != '}' {
                        if c[i] != '\\' {
                            body.push(c[i]);
                        }
                        i += 1;
                    }
                    i += 1;
                    let lazy = body.starts_with('-');
                    let body = body.trim_start_matches('-');
                    let q = if body.is_empty() { "*".to_string() } else if body.starts_with(',') { format!("{{0{body}}}") } else { format!("{{{body}}}") };
                    out.push_str(&q);
                    if lazy {
                        out.push('?');
                    }
                }
                '.' | '*' | '[' | '~' if mode == MagicLevel::No => out.push_str(if n == '[' { "[" } else if n == '~' { "~" } else if n == '.' { "." } else { "*" }),
                's' | 'S' | 'd' | 'D' | 'w' | 'W' => {
                    out.push('\\');
                    out.push(n);
                }
                'a' => out.push_str("[A-Za-z]"),
                'A' => out.push_str("[^A-Za-z]"),
                'l' => out.push_str("[a-z]"),
                'L' => out.push_str("[^a-z]"),
                'u' => out.push_str("[A-Z]"),
                'U' => out.push_str("[^A-Z]"),
                'x' => out.push_str("[0-9A-Fa-f]"),
                'X' => out.push_str("[^0-9A-Fa-f]"),
                'o' => out.push_str("[0-7]"),
                'O' => out.push_str("[^0-7]"),
                'h' => out.push_str("[A-Za-z_]"),
                'H' => out.push_str("[^A-Za-z_]"),
                'k' | 'i' | 'f' | 'p' => out.push_str("\\w"),
                'n' => out.push_str("\\n"),
                't' => out.push_str("\\t"),
                'e' => out.push_str("\\x1b"),
                'r' => out.push_str("\\r"),
                '1'..='9' => return Err("E486: backreferences in patterns are not supported".into()),
                'z' => return Err("E486: \\z items are not supported".into()),
                _ => out.push_str(&regex::escape(&n.to_string())),
            }
            continue;
        }
        i += 1;
        match mode {
            MagicLevel::Very => match ch {
                '<' | '>' => out.push_str("\\b"),
                '=' => out.push('?'),
                _ => out.push(ch),
            },
            MagicLevel::No => match ch {
                '^' if at_atom_start(&out) => out.push('^'),
                '$' if ends_branch(&c, i) => out.push('$'),
                _ => out.push_str(&regex::escape(&ch.to_string())),
            },
            MagicLevel::Magic => match ch {
                '^' if at_atom_start(&out) => out.push('^'),
                '$' if ends_branch(&c, i) => out.push('$'),
                '.' | '*' => out.push(ch),
                '[' => {
                    // Copy a bracket expression verbatim (escaping a nested '[').
                    let start = i - 1;
                    let mut j = i;
                    if c.get(j) == Some(&'^') {
                        j += 1;
                    }
                    if c.get(j) == Some(&']') {
                        j += 1;
                    }
                    while j < c.len() && c[j] != ']' {
                        if c[j] == '\\' {
                            j += 1;
                        }
                        j += 1;
                    }
                    if j >= c.len() {
                        out.push_str("\\[");
                        continue;
                    }
                    out.push('[');
                    for &x in &c[start + 1..j] {
                        if x == '[' {
                            out.push('\\');
                        }
                        out.push(x);
                    }
                    out.push(']');
                    i = j + 1;
                }
                _ => out.push_str(&regex::escape(&ch.to_string())),
            },
        }
    }
    Ok((out, case))
}

pub fn build_regex(pat: &str, ignorecase: bool, smartcase: bool) -> Result<Regex, String> {
    let (src, forced) = vim_to_rust(pat)?;
    let ic = forced.unwrap_or(ignorecase && !(smartcase && pat.chars().any(|c| c.is_uppercase())));
    RegexBuilder::new(&src)
        .case_insensitive(ic)
        .multi_line(true)
        .build()
        .map_err(|e| format!("E486: Invalid pattern: {}", e.to_string().lines().last().unwrap_or("")))
}

fn byte_to_col(s: &str, byte: usize) -> usize {
    s[..byte].chars().count()
}

/// Matches in line `l` as (start, end) char columns.
fn matches_in_line(b: &Buffer, re: &Regex, l: usize) -> Vec<(usize, usize)> {
    let s = b.line_cow(l);
    re.find_iter(&s).map(|m| (byte_to_col(&s, m.start()), byte_to_col(&s, m.end()))).collect()
}

const BLOCK_LINES: usize = 4096;

/// First (fwd) or last (!fwd) match within whole lines `[a, z)`, scanning
/// blocks of lines with one regex call each instead of one call per line.
/// Blocks where a match would span a newline fall back to per-line search,
/// so results are identical to line-by-line matching.
fn scan_lines(b: &Buffer, re: &Regex, a: usize, z: usize, fwd: bool) -> Option<(Pos, Pos)> {
    let per_line = |s: usize, e: usize| -> Option<(Pos, Pos)> {
        let pick = |l: usize| {
            let ms = matches_in_line(b, re, l);
            let m = if fwd { ms.first().copied() } else { ms.last().copied() };
            m.map(|(cs, ce)| (Pos::new(l, cs), Pos::new(l, ce)))
        };
        if fwd {
            (s..e).find_map(pick)
        } else {
            (s..e).rev().find_map(pick)
        }
    };
    let mut buf = String::new();
    let starts: Vec<usize> = (a..z).step_by(BLOCK_LINES).collect();
    let order: Box<dyn Iterator<Item = &usize>> = if fwd { Box::new(starts.iter()) } else { Box::new(starts.iter().rev()) };
    for &s in order {
        let e = (s + BLOCK_LINES).min(z);
        buf.clear();
        for chunk in b.text.slice(b.line_start(s)..b.line_end(e - 1)).chunks() {
            buf.push_str(chunk);
        }
        let mut hit: Option<(usize, usize)> = None;
        let mut spans_newline = false;
        for m in re.find_iter(&buf) {
            if buf[m.start()..m.end()].contains('\n') {
                spans_newline = true;
                break;
            }
            hit = Some((m.start(), m.end()));
            if fwd {
                break;
            }
        }
        if spans_newline {
            if let Some(r) = per_line(s, e) {
                return Some(r);
            }
            continue;
        }
        if let Some((ms, me)) = hit {
            let before = &buf[..ms];
            let line = s + before.bytes().filter(|&c| c == b'\n').count();
            let ls = before.rfind('\n').map_or(0, |i| i + 1);
            let cs = buf[ls..ms].chars().count();
            let ce = cs + buf[ms..me].chars().count();
            return Some((Pos::new(line, cs), Pos::new(line, ce)));
        }
    }
    None
}

/// Find the next match strictly after (or before, backward) `from`.
/// Returns (start, end-exclusive, wrapped).
pub fn find(b: &Buffer, re: &Regex, from: Pos, fwd: bool, wrap: bool) -> Option<(Pos, Pos, bool)> {
    let n = b.line_count();
    let here = matches_in_line(b, re, from.line);
    let mk = |l: usize, (s, e): (usize, usize)| (Pos::new(l, s), Pos::new(l, e));
    if fwd {
        if let Some(&m) = here.iter().find(|m| m.0 > from.col) {
            let (s, e) = mk(from.line, m);
            return Some((s, e, false));
        }
        if let Some((s, e)) = scan_lines(b, re, from.line + 1, n, true) {
            return Some((s, e, false));
        }
        if !wrap {
            return None;
        }
        if let Some((s, e)) = scan_lines(b, re, 0, from.line, true) {
            return Some((s, e, true));
        }
        here.iter().find(|m| m.0 <= from.col).map(|&m| {
            let (s, e) = mk(from.line, m);
            (s, e, true)
        })
    } else {
        if let Some(&m) = here.iter().rev().find(|m| m.0 < from.col) {
            let (s, e) = mk(from.line, m);
            return Some((s, e, false));
        }
        if let Some((s, e)) = scan_lines(b, re, 0, from.line, false) {
            return Some((s, e, false));
        }
        if !wrap {
            return None;
        }
        if let Some((s, e)) = scan_lines(b, re, from.line + 1, n, false) {
            return Some((s, e, true));
        }
        here.iter().rev().find(|m| m.0 >= from.col).map(|&m| {
            let (s, e) = mk(from.line, m);
            (s, e, true)
        })
    }
}

/// Char ranges of all matches in one line (for highlighting).
pub fn line_matches(line: &str, re: &Regex) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    let mut last_b = 0;
    let mut last_c = 0;
    for m in re.find_iter(line) {
        if m.start() == m.end() {
            continue;
        }
        let s = last_c + line[last_b..m.start()].chars().count();
        let e = s + line[m.start()..m.end()].chars().count();
        v.push((s, e));
        last_b = m.end();
        last_c = e;
    }
    v
}

fn expand(rep: &str, caps: &Captures, out: &mut String) {
    let mut it = rep.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some(d @ '0'..='9') => out.push_str(caps.get(d as usize - '0' as usize).map_or("", |m| m.as_str())),
                Some('n') | Some('r') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            },
            '$' if it.peek().is_some_and(|d| d.is_ascii_digit()) => {
                let d = it.next().unwrap();
                out.push_str(caps.get(d as usize - '0' as usize).map_or("", |m| m.as_str()));
            }
            '&' => out.push_str(&caps[0]),
            _ => out.push(c),
        }
    }
}

fn literal_rep(rep: &str) -> Option<&str> {
    if rep.contains(['\\', '&', '$']) {
        None
    } else {
        Some(rep)
    }
}

pub struct SubResult {
    pub count: usize,
    pub lines: usize,
    pub last_line: usize,
}

/// Substitute within one line into `out`; returns the number of replacements.
fn subst_line(line: &str, re: &Regex, rep: &str, lit: Option<&str>, global: bool, out: &mut String) -> usize {
    out.clear();
    let mut last = 0;
    let mut n = 0;
    if let Some(lit) = lit {
        for m in re.find_iter(line) {
            out.push_str(&line[last..m.start()]);
            out.push_str(lit);
            last = m.end();
            n += 1;
            if !global {
                break;
            }
        }
    } else {
        for caps in re.captures_iter(line) {
            let m = caps.get(0).unwrap();
            out.push_str(&line[last..m.start()]);
            expand(rep, &caps, out);
            last = m.end();
            n += 1;
            if !global {
                break;
            }
        }
    }
    if n > 0 {
        out.push_str(&line[last..]);
    }
    n
}

/// Above this many changed lines, rebuild the rope in one streaming pass
/// instead of editing line by line.
const SPARSE_LIMIT: usize = 256;

/// `:l1,l2s/re/rep/[g]`. Few changes are applied as individual rope edits
/// (O(k log n)); many changes rebuild the rope with a `RopeBuilder`, never
/// materialising the whole new text as one `String`.
pub fn substitute(b: &mut Buffer, l1: usize, l2: usize, re: &Regex, rep: &str, global: bool) -> SubResult {
    let lit = literal_rep(rep);
    let last = b.last_line();
    let l2 = l2.min(last);
    let mut scratch = String::new();
    let mut res = SubResult { count: 0, lines: 0, last_line: l1 };
    let mut extra_nl = 0usize;
    let mut sparse: Vec<(usize, String)> = Vec::new();
    let mut l = l1;
    while l <= l2 && sparse.len() <= SPARSE_LIMIT {
        let n = subst_line(&b.line_cow(l), re, rep, lit, global, &mut scratch);
        if n > 0 {
            res.count += n;
            res.lines += 1;
            extra_nl += scratch.matches('\n').count();
            res.last_line = l + extra_nl;
            sparse.push((l, scratch.clone()));
        }
        l += 1;
    }
    if l > l2 {
        for (k, text) in sparse.iter().rev() {
            let (s, e) = (b.line_start(*k), b.line_end(*k));
            b.replace(s..e, text);
        }
        return res;
    }
    // Dense: stream prefix, processed lines, the rest, and suffix into a builder.
    let first = sparse[0].0;
    let mut bld = RopeBuilder::new();
    for c in b.text.slice(..b.line_start(first)).chunks() {
        bld.append(c);
    }
    let mut si = 0;
    for k in first..l {
        if si < sparse.len() && sparse[si].0 == k {
            bld.append(&sparse[si].1);
            si += 1;
        } else {
            bld.append(&b.line_cow(k));
        }
        bld.append("\n");
    }
    drop(sparse);
    for k in l..=l2 {
        let line = b.line_cow(k);
        let n = subst_line(&line, re, rep, lit, global, &mut scratch);
        if n > 0 {
            res.count += n;
            res.lines += 1;
            extra_nl += scratch.matches('\n').count();
            res.last_line = k + extra_nl;
            bld.append(&scratch);
        } else {
            bld.append(&line);
        }
        if k < last {
            bld.append("\n");
        }
    }
    if l2 < last {
        for c in b.text.slice(b.line_start(l2 + 1)..).chunks() {
            bld.append(c);
        }
    }
    b.set_rope(bld.finish());
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_wraps() {
        let b = Buffer::from_text("foo\nbar foo\nbaz");
        let re = build_regex("foo", false, false).unwrap();
        let (p, _, w) = find(&b, &re, Pos::new(0, 0), true, true).unwrap();
        assert_eq!((p, w), (Pos::new(1, 4), false));
        let (p, _, w) = find(&b, &re, Pos::new(1, 4), true, true).unwrap();
        assert_eq!((p, w), (Pos::new(0, 0), true));
        let (p, _, _) = find(&b, &re, Pos::new(1, 4), false, true).unwrap();
        assert_eq!(p, Pos::new(0, 0));
    }

    #[test]
    fn subst() {
        let mut b = Buffer::from_text("a-a\nb\na-a");
        let re = build_regex("a", false, false).unwrap();
        let r = substitute(&mut b, 0, 2, &re, "<&>", true);
        assert_eq!(r.count, 4);
        assert_eq!(b.contents(), "<a>-<a>\nb\n<a>-<a>\n");
        let re = build_regex(r"\(\w\+\)-\(\w\+\)", false, false).unwrap();
        let mut b = Buffer::from_text("x-y");
        substitute(&mut b, 0, 0, &re, r"\2\r\1", false);
        assert_eq!(b.contents(), "y\nx\n");
        let re = build_regex(r"\<is\>", false, false).unwrap();
        assert!(re.is_match("it is") && !re.is_match("this"));
    }

    #[test]
    fn block_search_equals_per_line() {
        let text: String = (0..10_000).map(|i| format!("row {i} {}\n", if i % 997 == 0 { "hit" } else { "miss" })).collect();
        let b = Buffer::from_text(&text);
        let re = build_regex("hit", false, false).unwrap();
        assert_eq!(find(&b, &re, Pos::new(0, 0), true, true).unwrap().0, Pos::new(0, 6));
        assert_eq!(find(&b, &re, Pos::new(0, 6), true, true).unwrap().0, Pos::new(997, 8));
        assert_eq!(find(&b, &re, Pos::new(5000, 0), true, true).unwrap().0, Pos::new(5982, 9));
        assert_eq!(find(&b, &re, Pos::new(5000, 0), false, true).unwrap().0, Pos::new(4985, 9));
        let (p, _, w) = find(&b, &re, Pos::new(9971, 9), true, true).unwrap();
        assert_eq!((p, w), (Pos::new(0, 6), true));
        // `\s*$` could span newlines in a block; must still match per line.
        let re = build_regex(r"miss\s*$", false, false).unwrap();
        assert_eq!(find(&b, &re, Pos::new(0, 0), true, true).unwrap(), (Pos::new(1, 6), Pos::new(1, 10), false));
        let re = build_regex("^row 9999 ", false, false).unwrap();
        assert_eq!(find(&b, &re, Pos::new(0, 0), true, true).unwrap().0, Pos::new(9999, 0));
    }

    #[test]
    fn dense_substitute_matches_sparse() {
        let text: String = (0..3000).map(|i| format!("{i} a b a\n")).collect();
        let re = build_regex("a", false, false).unwrap();
        let mut dense = Buffer::from_text(&text);
        let r = substitute(&mut dense, 0, 2999, &re, "<&>", true);
        assert_eq!((r.count, r.lines, r.last_line), (6000, 3000, 2999));
        let expect: String = (0..3000).map(|i| format!("{i} <a> b <a>\n")).collect();
        assert_eq!(dense.contents(), expect);
        let mut part = Buffer::from_text(&text);
        let r = substitute(&mut part, 10, 1000, &re, "x\\ry", false);
        assert_eq!((r.count, r.last_line), (991, 1000 + 991));
        assert_eq!(part.line_count(), 3000 + 991);
        assert_eq!(part.line_string(10), "10 x");
        assert_eq!(part.line_string(11), "y b a");
    }

    #[test]
    fn vim_magic() {
        let t = |p: &str| vim_to_rust(p).unwrap().0;
        assert_eq!(t(r"\(\w\+\)("), r"(\w+)\(");
        assert_eq!(t(r"a\|b+c?"), r"a|b\+c\?");
        assert_eq!(t(r"x\{2,3}y\{-}"), r"x{2,3}y*?");
        assert_eq!(t(r"^a^b$c$"), r"^a\^b\$c$");
        assert_eq!(t(r"[a-z]\+"), r"[a-z]+");
        assert_eq!(t(r"\v(\w+)\(x\)<y>"), r"(\w+)\(x\)\by\b");
        assert_eq!(t(r"\Va.b"), r"a\.b");
        assert_eq!(t(r"f\.o\%(x\)"), r"f\.o(?:x)");
        assert_eq!(vim_to_rust(r"\cAbc").unwrap().1, Some(true));
        let re = build_regex(r"\d\+\s*$", false, false).unwrap();
        assert!(re.is_match("x 12  ") && !re.is_match("12x"));
    }
}
