//! `gq` / `gw`: format lines to 'textwidth', like Vim's internal formatter
//! with Neovim's defaults ('formatoptions' "tcqj", 'comments' as for a
//! file without a filetype, no 'joinspaces').
//!
//! - A paragraph ends at an empty or blank line (kept as it is) or where the
//!   comment leader changes. Its lines are joined like `J` (one space, none
//!   before `)`), dropping the leaders of the lines after the first ('j').
//! - The result is broken after the last word that fits in 'textwidth'
//!   display columns; a word longer than that gets a line of its own.
//!   Text without blanks (Japanese) is not broken: 'formatoptions' has no
//!   'm'.
//! - Each line is compared with the line before it. Two quirks of Neovim
//!   are kept: when the last entry of 'comments' has no flags and the
//!   previous line's leader starts with it, a line without a leader
//!   continues the paragraph (in Rust, `//` is last: any `//` comment
//!   swallows the plain line after it); and a line whose leader starts
//!   with `//` continues a paragraph that already has a `//` comment.
//! - Every line gets the first line's indent ('autoindent') and comment
//!   leader. A first-line-only leader (`- `, `• `) is replaced by spaces of
//!   its width on the following lines, and a line without a leader after
//!   it continues that item.
//! - Comment leaders come from 'comments' as Neovim's ftplugins set it for
//!   the file's language; the three-part C comment (`/*`, `*`, `*/`) is not
//!   handled.

use std::path::Path;

use crate::buffer::{char_width, Pos};
use crate::editor::Editor;
use crate::syntax::Lang;

/// Comment leaders (text, flags) as in 'comments', longest first.
pub type Comments = &'static [(&'static str, &'static str)];

/// Neovim's 'comments' for the file's type (its ftplugins), or the global
/// default ("s1:/*,mb:*,ex:*/,://,b:#,:%,:XCOMM,n:>,fb:-,fb:•") without one.
pub fn comments_for(lang: Option<&Lang>, path: Option<&Path>) -> Comments {
    match lang.map(|l| l.name) {
        Some("rust") => &[("///", ""), ("//!", ""), ("//", "")],
        Some("c" | "javascript") => &[("///", ""), ("//", "")],
        Some("go") => &[("//", "")],
        Some("python") => &[("#", "b"), ("-", "fb")],
        Some("sh") => &[("#", "b")],
        Some("lua") => &[("---", ""), ("--", "")],
        // Neovim's is `s1:/*,mb:*,ex:*/,:--,://`; three-part comments are
        // not handled here.
        Some("sql") => &[("--", ""), ("//", "")],
        Some("elixir" | "yaml" | "toml") => &[("#", "")],
        // `.tfvars` (terraform-vars) has no ftplugin: the default below.
        Some("hcl") if !path.and_then(|p| p.extension()).is_some_and(|e| e == "tfvars") => &[("//", ""), ("#", "")],
        Some("json") => &[],
        Some("markdown") => &[("*", "fb"), ("-", "fb"), ("+", "fb"), (">", "n")],
        _ if path.and_then(|p| p.extension()).is_some_and(|e| e == "txt") => &[("-", "fb"), ("*", "fb"), (">", "n")],
        _ => &[("//", ""), ("#", "b"), ("%", ""), ("XCOMM", ""), (">", "n"), ("-", "fb"), ("•", "fb")],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Leader {
    indent: String,
    /// The leader with the blanks after it ("// ", "> > ", "- ").
    text: String,
    /// Only on the first line of a paragraph ('f' flag).
    first_only: bool,
    /// The 'comments' entry of the (last) leader.
    entry: Option<usize>,
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn leader(line: &str, comments: Comments) -> (Leader, &str) {
    let indent_len = line.len() - line.trim_start_matches(is_blank).len();
    let (indent, mut rest) = line.split_at(indent_len);
    let mut text = String::new();
    let mut first_only = false;
    let mut entry = None;
    'outer: loop {
        for (n, &(s, flags)) in comments.iter().enumerate() {
            let Some(after) = rest.strip_prefix(s) else { continue };
            // 'b': a blank (or the line end) must follow.
            if flags.contains('b') && after.chars().next().is_some_and(|c| !is_blank(c)) {
                continue;
            }
            let ws = after.len() - after.trim_start_matches(is_blank).len();
            text.push_str(s);
            text.push_str(&after[..ws]);
            rest = &after[ws..];
            first_only = flags.contains('f');
            entry = Some(n);
            // 'n': leaders may nest ("> > ").
            if flags.contains('n') {
                continue 'outer;
            }
            break 'outer;
        }
        break;
    }
    (Leader { indent: indent.to_string(), text, first_only, entry }, rest)
}

/// Whether a line with leader `l` continues the paragraph after a line
/// with leader `prev`; `so_far` is the paragraph's text before it.
fn same_leader(prev: &Leader, l: &Leader, comments: Comments, so_far: &str) -> bool {
    // A `//` comment continues a paragraph that has one.
    let line_comment = l.entry.is_some_and(|e| comments[e].0.starts_with("//") && comments[e].1.is_empty()) && so_far.contains("//");
    if prev.text.is_empty() {
        return l.text.is_empty() || line_comment;
    }
    if prev.first_only {
        return l.text.is_empty();
    }
    if prev.text.trim_end() == l.text.trim_end() {
        return true;
    }
    if l.text.is_empty() {
        return comments.last().is_some_and(|&(s, f)| f.is_empty() && prev.text.starts_with(s));
    }
    line_comment
}

fn width(s: &str, from: usize, ts: usize) -> usize {
    s.chars().fold(from, |v, c| v + char_width(c, v, ts)) - from
}

/// Format `lines` to `tw` columns. `cursor` (line, char column within
/// `lines`) is carried to the same text and returned with the new lines.
pub fn format(
    lines: &[String],
    tw: usize,
    ts: usize,
    autoindent: bool,
    comments: Comments,
    cursor: Option<(usize, usize)>,
) -> (Vec<String>, Option<(usize, usize)>) {
    let mut out = Vec::new();
    let mut new_cursor = None;
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim_matches(is_blank).is_empty() {
            if cursor.is_some_and(|c| c.0 == i) {
                new_cursor = cursor.map(|c| (out.len(), c.1));
            }
            out.push(lines[i].clone());
            i += 1;
            continue;
        }
        let (first, _) = leader(&lines[i], comments);
        let mut end = i + 1;
        let mut prev = first.clone();
        while end < lines.len() && !lines[end].trim_matches(is_blank).is_empty() {
            let (l, _) = leader(&lines[end], comments);
            if !same_leader(&prev, &l, comments, &lines[i..end].concat()) {
                break;
            }
            prev = l;
            end += 1;
        }
        // Join the bodies like `J`, remembering how many non-blank chars of
        // the body come before the cursor.
        let mut body = String::new();
        let mut before_cursor = None;
        // In the first line's indent or leader, which stay: the cursor stays.
        let mut in_prefix = None;
        for (k, line) in lines[i..end].iter().enumerate() {
            let content = if k == 0 || !first.first_only { leader(line, comments).1 } else { line.trim_start_matches(is_blank) };
            if let Some((_, cc)) = cursor.filter(|c| c.0 == i + k) {
                let skipped = line.chars().count() - content.chars().count();
                if k == 0 && cc < skipped {
                    in_prefix = Some(cc);
                }
                let upto = content.chars().take(cc.saturating_sub(skipped)).filter(|&c| !is_blank(c)).count();
                before_cursor = Some(body.chars().filter(|&c| !is_blank(c)).count() + upto);
            }
            let content = content.trim_end_matches(is_blank);
            if content.is_empty() {
                continue;
            }
            if !body.is_empty() && !content.starts_with(')') {
                body.push(' ');
            }
            body.push_str(content);
        }
        let prefix = format!("{}{}", first.indent, first.text);
        let rest_prefix = match (first.first_only, autoindent) {
            (true, _) => format!("{}{}", first.indent, " ".repeat(width(&first.text, width(&first.indent, 0, ts), ts))),
            (false, true) => prefix.clone(),
            (false, false) => first.text.clone(),
        };
        // Words with the blanks before them.
        let mut words: Vec<(String, String)> = Vec::new();
        let mut ws = String::new();
        let mut word = String::new();
        for c in body.chars() {
            if is_blank(c) {
                if !word.is_empty() {
                    words.push((std::mem::take(&mut ws), std::mem::take(&mut word)));
                }
                ws.push(c);
            } else {
                word.push(c);
            }
        }
        if !word.is_empty() {
            words.push((ws, word));
        }
        let start = out.len();
        // A `//` comment after code on a plain line: past its start, the
        // lines continue the comment under it (Vim's line comment case).
        let line_comments: Vec<&str> =
            if first.text.is_empty() { comments.iter().filter(|(s, f)| s.starts_with("//") && f.is_empty()).map(|(s, _)| *s).collect() } else { vec![] };
        let mut comment_prefix: Option<String> = None;
        // Chars of each output line's prefix (for the cursor).
        let mut prefix_lens = vec![prefix.chars().count()];
        let mut line = prefix.clone();
        let mut empty = true;
        for (ws, word) in words {
            let w = width(&line, 0, ts);
            // The leader if this word opens the comment ("//" alone takes a
            // space after it, like the text it came from).
            let opens: Option<String> = if comment_prefix.is_some() {
                None
            } else {
                line_comments.iter().filter(|s| word.starts_with(**s)).max_by_key(|s| s.len()).map(|s| if word == *s { format!("{s} ") } else { s.to_string() })
            };
            let fits = w + width(&ws, w, ts) + width(&word, w + width(&ws, w, ts), ts) <= tw;
            if empty || fits {
                if !empty {
                    line.push_str(&ws);
                }
                if let Some(lead) = &opens {
                    comment_prefix = Some(format!("{}{lead}", " ".repeat(width(&line, 0, ts))));
                }
                line.push_str(&word);
                empty = false;
            } else {
                out.push(line);
                let p = comment_prefix.clone().unwrap_or_else(|| rest_prefix.clone());
                if let Some(lead) = &opens {
                    comment_prefix = Some(format!("{}{lead}", " ".repeat(width(&p, 0, ts))));
                }
                prefix_lens.push(p.chars().count());
                line = format!("{p}{word}");
            }
        }
        out.push(line);
        if let Some(cc) = in_prefix {
            new_cursor = Some((start, cc));
        } else if let Some(mut n) = before_cursor {
            // The same non-blank char of the body, now; past the end: the
            // last char.
            let last = out.len() - 1;
            new_cursor = Some((last, out[last].chars().count().saturating_sub(1)));
            'find: for (k, l) in out[start..].iter().enumerate() {
                let skip = prefix_lens[k];
                for (j, c) in l.chars().enumerate().skip(skip) {
                    if is_blank(c) {
                        continue;
                    }
                    if n == 0 {
                        new_cursor = Some((start + k, j));
                        break 'find;
                    }
                    n -= 1;
                }
            }
        }
        i = end;
    }
    (out, new_cursor)
}

impl Editor {
    /// 'textwidth', or with 0 what Vim uses for formatting: the window
    /// width less one (and less 8 with line numbers), at most 79.
    fn format_width(&self) -> usize {
        if self.buf().opt.textwidth > 0 {
            return self.buf().opt.textwidth;
        }
        let numbers = if self.set.number || self.set.relativenumber { 8 } else { 0 };
        self.width.saturating_sub(1 + numbers).clamp(1, 79)
    }

    /// `gq` / `gw` on lines `a..=z`.
    pub(crate) fn format_lines(&mut self, a: usize, z: usize, keep_cursor: bool) {
        let tw = self.format_width();
        let (ts, ai) = (self.buf().opt.tabstop, self.buf().opt.autoindent);
        let b = self.buf();
        let lines: Vec<String> = (a..=z).map(|l| b.line_string(l)).collect();
        let cur = b.cursor;
        let inside = (a..=z).contains(&cur.line).then(|| (cur.line - a, cur.col));
        let comments = comments_for(b.lang, b.path.as_deref());
        let (new, moved) = format(&lines, tw, ts, ai, comments, inside.filter(|_| keep_cursor));
        let b = self.bufm();
        if new != lines {
            let (s, e) = (b.line_start(a), b.line_end(z));
            b.replace(s..e, &new.join("\n"));
        }
        b.cursor = if keep_cursor {
            match moved {
                Some((l, c)) => Pos::new(a + l, c),
                // After the lines: as many lines on as they changed by.
                None if cur.line > z => Pos::new((cur.line + new.len()).saturating_sub(lines.len()), cur.col),
                None => cur,
            }
        } else {
            // Vim: the first non-blank of the last formatted line.
            let l = a + new.len() - 1;
            Pos::new(l, b.first_non_blank(l))
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(text: &str, tw: usize) -> String {
        let lines: Vec<String> = text.lines().map(String::from).collect();
        format(&lines, tw, 8, true, comments_for(None, None), None).0.join("\n")
    }

    #[test]
    fn paragraphs() {
        assert_eq!(f("one two three four five six seven eight", 20), "one two three four\nfive six seven eight");
        // Joined with one space; two spaces inside a line stay.
        assert_eq!(f("a b.  c\nd", 20), "a b.  c d");
        // Blank lines separate paragraphs and stay as they are.
        assert_eq!(f("a\nb\n   \nc", 20), "a b\n   \nc");
        // The first line's indent for all; a long word on its own line.
        assert_eq!(f("  aaa bbb\n    ccc averyverylongword d", 12), "  aaa bbb\n  ccc\n  averyverylongword\n  d");
        assert_eq!(f("last (x\n) y", 20), "last (x) y");
        assert_eq!(f("日本語の文章 です", 4), "日本語の文章\nです");
    }

    #[test]
    fn comment_leaders() {
        assert_eq!(f("// a b c d e\n// f", 10), "// a b c d\n// e f");
        assert_eq!(f("# a b c d e", 8), "# a b c\n# d e");
        assert_eq!(f("#a b c d e", 8), "#a b c d\ne");
        assert_eq!(f("> a b c\n> > d e", 20), "> a b c\n> > d e");
        assert_eq!(f("- a b c d e\nf\n- g", 8), "- a b c\n  d e f\n- g");
        // Neovim's quirks: after the last 'comments' entry (no flags) a plain
        // line continues; `//` comments of any kind join.
        let rust = comments_for(crate::syntax::by_name("rust"), None);
        let lines: Vec<String> = vec!["/// a".into(), "//! b".into(), "// c".into(), "plain d".into(), "".into(), "x".into(), "// y".into()];
        assert_eq!(format(&lines, 40, 8, true, rust, None).0, vec!["/// a b c plain d", "", "x", "// y"]);
        let py = comments_for(crate::syntax::by_name("python"), None);
        let lines: Vec<String> = vec!["# a".into(), "plain b".into()];
        assert_eq!(format(&lines, 40, 8, true, py, None).0, lines);
        // A comment after code continues under its start.
        let lines: Vec<String> = vec!["fn x() {} // one two three".into()];
        assert_eq!(format(&lines, 20, 8, true, rust, None).0, vec!["fn x() {} // one two", "          // three"]);
        // A text file has no `//` or `#` leaders (Neovim's ftplugin).
        let txt = comments_for(None, Some(Path::new("a.txt")));
        let lines = vec!["// a b c d e".to_string()];
        assert_eq!(format(&lines, 10, 8, true, txt, None).0, vec!["// a b c d", "e"]);
    }

    #[test]
    fn cursor_follows_the_text() {
        let lines: Vec<String> = vec!["one two three four".into()];
        let (out, c) = format(&lines, 10, 8, true, comments_for(None, None), Some((0, 14)));
        assert_eq!(out, vec!["one two", "three four"]);
        assert_eq!(c, Some((1, 6)));
    }
}
