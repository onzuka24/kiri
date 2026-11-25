//! `gc` / `gcc`: toggle comments on lines, as Neovim's built-in commenting
//! does (`runtime/lua/vim/_comment.lua`, whose rules these follow).
//!
//! The lines are commented if one of them (blank ones aside) is not, and
//! uncommented otherwise. Comment marks go at the smallest indent of the
//! lines, so that a block stays aligned.

use crate::buffer::Pos;
use crate::editor::Editor;

fn ws(c: char) -> bool {
    c.is_ascii_whitespace() || c == '\x0b'
}

fn is_blank(line: &str) -> bool {
    line.chars().all(ws)
}

/// The text before and after `%s` in 'commentstring'.
fn parts(cms: &str) -> Result<(&str, &str), String> {
    cms.split_once("%s").ok_or_else(|| format!("\"{cms}\" is not a valid 'commentstring'"))
}

/// Whether `line` is a comment: blanks, the left mark, anything, the right
/// mark, blanks (the marks without the blanks around them).
fn commented(line: &str, (left, right): (&str, &str)) -> bool {
    let (l, r) = (left.trim_matches(ws), right.trim_matches(ws));
    line.trim_start_matches(ws).strip_prefix(l).is_some_and(|rest| rest.trim_end_matches(ws).ends_with(r))
}

/// `line` without its comment marks, if it has them written exactly as
/// `left` and `right`: the indent, the text, the blanks after the right mark.
fn strip<'a>(line: &'a str, left: &str, right: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let indent_len = line.len() - line.trim_start_matches(ws).len();
    let rest = line[indent_len..].strip_prefix(left)?;
    let body = rest.trim_end_matches(ws);
    // With no right mark the text runs to the end, blanks included.
    let text = if right.is_empty() { rest } else { body.strip_suffix(right)? };
    let trail = if right.is_empty() { "" } else { &rest[body.len()..] };
    Some((&line[..indent_len], text, trail))
}

fn uncomment(line: &str, (left, right): (&str, &str)) -> String {
    // The marks as 'commentstring' has them first, then without blanks
    // (`//x` is a comment too when the marks are `// `).
    match strip(line, left, right).or_else(|| strip(line, left.trim_matches(ws), right.trim_matches(ws))) {
        None => line.to_string(),
        Some((_, text, _)) if is_blank(text) => String::new(),
        Some((indent, text, trail)) => format!("{indent}{text}{trail}"),
    }
}

/// Toggle the comments of `lines`.
pub fn toggle(lines: &[String], cms: &str) -> Result<Vec<String>, String> {
    let p = parts(cms)?;
    // The smallest indent, and whether every line is a comment already;
    // blank lines have no say in either.
    let mut indent: Option<&str> = None;
    let mut all = true;
    for l in lines.iter().filter(|l| !is_blank(l)) {
        let cur = &l[..l.len() - l.trim_start_matches(ws).len()];
        if indent.is_none_or(|i| cur.len() < i.len()) {
            indent = Some(cur);
        }
        all = all && commented(l, p);
    }
    let indent = indent.unwrap_or("");
    Ok(lines
        .iter()
        .map(|l| {
            if all {
                uncomment(l, p)
            } else if is_blank(l) {
                format!("{indent}{}{}", p.0.trim_matches(ws), p.1.trim_matches(ws))
            } else {
                format!("{indent}{}{}{}", p.0, &l[indent.len()..], p.1)
            }
        })
        .collect())
}

impl Editor {
    /// 'commentstring' of the buffer; empty gives Neovim's warning and marks
    /// that are nothing.
    fn comment_string(&mut self) -> String {
        let cms = self.buf().opt.commentstring.clone();
        if cms.is_empty() {
            self.info("Option 'commentstring' is empty.");
            return "%s".into();
        }
        cms
    }

    /// The operator: toggle the comments of lines `a..=z`.
    pub(crate) fn comment_lines(&mut self, a: usize, z: usize) {
        let cms = self.comment_string();
        // Like any `g@` operator, the cursor goes to where the motion
        // began, in the same column (to the first line for a text object).
        let col = self.op_start.take().map_or(0, |p| p.col);
        let b = self.buf();
        let lines: Vec<String> = (a..=z).map(|l| b.line_cow(l).into_owned()).collect();
        match toggle(&lines, &cms) {
            Err(e) => self.error(e),
            Ok(new) => {
                let b = self.bufm();
                if new != lines {
                    let (s, e) = (b.line_start(a), b.line_end(z));
                    b.replace(s..e, &new.join("\n"));
                }
                b.cursor = Pos::new(a, col);
            }
        }
    }

    /// The text object: the comment lines around the cursor line.
    pub(crate) fn comment_object(&mut self) -> Option<(usize, usize)> {
        let cms = self.comment_string();
        let b = self.buf();
        let p = parts(&cms).ok()?;
        let is = |l: usize| commented(&b.line_cow(l), p);
        let cur = b.cursor.line;
        if !is(cur) {
            return None;
        }
        let (mut a, mut z) = (cur, cur);
        while a > 0 && is(a - 1) {
            a -= 1;
        }
        while z < b.last_line() && is(z + 1) {
            z += 1;
        }
        Some((a, z))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(lines: &[&str], cms: &str) -> Vec<String> {
        toggle(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>(), cms).unwrap()
    }

    #[test]
    fn comment_and_uncomment() {
        // At the smallest indent; a blank line gets the bare mark.
        assert_eq!(t(&["  a", "", "    b"], "// %s"), ["  // a", "  //", "  //   b"]);
        assert_eq!(t(&["  // a", "  //", "  //   b"], "// %s"), ["  a", "", "    b"]);
        // One line that is not a comment: comment them all (again).
        assert_eq!(t(&["// a", "b"], "// %s"), ["// // a", "// b"]);
        // Marks without the blank count as comments, and come off.
        assert_eq!(t(&["//a", "  //  b  "], "// %s"), ["a", "   b  "]);
        // Both sides.
        assert_eq!(t(&["x", "  y"], "<!-- %s -->"), ["<!-- x -->", "<!--   y -->"]);
        assert_eq!(t(&["<!-- x -->  ", "<!--y-->"], "<!-- %s -->"), ["x  ", "y"]);
        assert_eq!(t(&["/*/"], "/* %s */"), ["/* /*/ */"]);
        // Only blank lines: nothing to do.
        assert_eq!(t(&["", "  "], "# %s"), ["", "  "]);
        assert_eq!(t(&["\ta", "\t\tb"], "#%s"), ["\t#a", "\t#\tb"]);
        assert!(toggle(&["a".to_string()], "//").is_err());
    }

    fn ed(text: &str, ft: &str) -> Editor {
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.bufs[0] = crate::buffer::Buffer::from_text(text);
        e.bufs[0].set_filetype(ft);
        e
    }

    #[test]
    fn keys_are_mappings() {
        let text = |e: &Editor| e.buf().text.to_string();
        let mut e = ed("a\n  b\n\nc", "rust");
        // `gcc`, a count, a motion, Visual mode; `.` repeats, `u` undoes
        // the whole toggle.
        e.feed_str("gcc");
        assert_eq!(text(&e), "// a\n  b\n\nc");
        e.feed_str("j.");
        assert_eq!(text(&e), "// a\n  // b\n\nc");
        e.feed_str("ggVjgc");
        assert_eq!(text(&e), "a\n  b\n\nc");
        e.feed_str("gcG");
        assert_eq!(text(&e), "// a\n//   b\n//\n// c");
        e.feed_str("u");
        assert_eq!(text(&e), "a\n  b\n\nc");
        e.feed_str("2gcc");
        assert_eq!(text(&e), "// a\n//   b\n\nc");
        // The text object: the comment lines around the cursor.
        e.feed_str("jdgc");
        assert_eq!(text(&e), "\nc");
        e.feed_str("dgc");
        assert_eq!(text(&e), "\nc");
        // The keys are mappings to `<Plug>` names: they can be given other
        // keys, and taken away (`gc` then is not a command at all).
        e.run_ex("nnoremap ,c <Plug>(kiri-comment-line)");
        e.run_ex("nmap ,p <Plug>(kiri-comment)ip");
        e.run_ex("nunmap gcc");
        e.run_ex("nunmap gc");
        e.feed_str("j,c");
        assert_eq!(text(&e), "\n// c");
        e.feed_str("gcc<Esc>"); // (`c` is left waiting for a motion)
        assert_eq!(text(&e), "\n// c");
        e.feed_str(",p");
        assert_eq!(text(&e), "\nc");
        assert!(e.maps.list(None, false, &[crate::map::MapMode::Visual], "gc").contains("x  gc          * <Plug>(kiri-comment)"));
        // Without 'commentstring' there is nothing to put: a message, as in
        // Neovim; a value without `%s` is an error.
        let mut e = ed("a", "");
        e.feed_str("gcc");
        assert_eq!((text(&e), e.msg.clone()), ("a".into(), Some(("Option 'commentstring' is empty.".into(), false))));
        e.run_ex("set cms=//");
        e.feed_str("gcc");
        assert_eq!(e.msg.clone().unwrap(), ("\"//\" is not a valid 'commentstring'".into(), true));
    }
}
