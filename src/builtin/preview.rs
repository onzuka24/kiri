//! The Markdown preview (#35): `:Preview` (`<Plug>(kiri-preview)`) opens
//! a window on the right of the current one with its buffer formatted:
//! headings, emphasis, code, links, lists, quotes, rules, code blocks in
//! the colours of their language, tables lined up by display width, an
//! image as a line with its size (`<CR>` opens it with 'openprg'), and a
//! Mermaid block as the picture of its image when it was drawn and the
//! terminal draws pictures, or drawn as text when the diagram feature can
//! (#36). Typed again, in either window, it closes.
//!
//! The preview is a buffer with no file: its text is what is drawn, and
//! the colours are spans per line kept here (`doc`, asked by the
//! renderer), so the windows wrap and scroll it as any text. Before a
//! frame is drawn, `refresh` makes it again, whole, when the source's
//! version or the window's width changed, or when someone changed the
//! preview itself (that is how it stays read only). Each source line has
//! the first preview line it went to (`Doc::map`, never going back), and
//! the preview's top follows the source window's top through it.

use std::path::{Path, PathBuf};

use crate::buffer::{char_width, Pos};
use crate::builtin::imagefile::image_size;
use crate::builtin::highlight::Hl;
use crate::editor::{Editor, Mode};
use crate::syntax::{self, Lang};
use crate::undo::UndoTree;

/// Chars `start..end` of a line, drawn with a group.
pub type Span = (usize, usize, Hl);

/// What a preview line opens with `<CR>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// An image file, opened with 'openprg'.
    File(PathBuf),
    /// The source of a Mermaid block, drawn and opened as `:Diagram` does.
    #[cfg(feature = "diagram")]
    Diagram(String),
}

/// A Markdown document, formatted.
#[derive(Debug, Default)]
pub struct Doc {
    pub lines: Vec<String>,
    /// Per line, its spans, drawn in order (the later over the earlier).
    pub spans: Vec<Vec<Span>>,
    /// Per source line, the first preview line it went to.
    pub map: Vec<usize>,
    /// The lines that open something with `<CR>`.
    pub targets: Vec<(usize, Target)>,
    /// The pictures drawn in the terminal (#34, `builtin::picture`): the
    /// first of their blank lines, the PNG, and the columns and rows.
    pub pictures: Vec<(usize, PathBuf, usize, usize)>,
}

/// What formatting needs besides the text.
pub struct Ctx<'a> {
    /// The width of the preview's text: rules span it, code blocks are
    /// padded up to it at most.
    pub width: usize,
    pub tabstop: usize,
    /// The directory of the source file: images are found from it.
    pub dir: Option<&'a Path>,
    /// A Mermaid source drawn as text; None shows the source.
    pub diagram: &'a dyn Fn(&str) -> Option<Vec<String>>,
    /// The columns and rows an image file takes as a picture under its
    /// line; None draws none.
    pub picture: &'a dyn Fn(&Path) -> Option<(usize, usize)>,
    /// The image a Mermaid source was drawn to (`Editor::diagram_png`),
    /// shown as a picture when `picture` can.
    pub drawn: &'a dyn Fn(&str) -> Option<PathBuf>,
}

/// The headings' groups, by level.
const HEADINGS: [Hl; 6] = [Hl::KiriPreviewHeading1, Hl::KiriPreviewHeading2, Hl::KiriPreviewHeading3, Hl::KiriPreviewHeading4, Hl::KiriPreviewHeading5, Hl::KiriPreviewHeading6];

/// The bullets of a list, by depth.
const BULLETS: [&str; 3] = ["•", "◦", "▪"];

/// The cells `s` takes on the screen (as the renderer counts them).
fn width(s: &str) -> usize {
    s.chars().map(|c| char_width(c, 0, 1)).sum()
}

/// One preview line being made.
#[derive(Clone, Default)]
struct Line {
    text: String,
    /// Its length in chars.
    n: usize,
    spans: Vec<Span>,
}

impl Line {
    fn push(&mut self, s: &str, hl: Option<Hl>) {
        let start = self.n;
        self.text.push_str(s);
        self.n += s.chars().count();
        if let Some(h) = hl.filter(|_| self.n > start) {
            self.spans.push((start, self.n, h));
        }
    }

    fn push_char(&mut self, c: char) {
        self.text.push(c);
        self.n += 1;
    }

    fn append(&mut self, o: &Line) {
        let at = self.n;
        self.text.push_str(&o.text);
        self.n += o.n;
        self.spans.extend(o.spans.iter().map(|&(s, e, h)| (s + at, e + at, h)));
    }

    /// `hl` under all the line from char `from` on (drawn first).
    fn under(&mut self, from: usize, hl: Hl) {
        self.spans.insert(0, (from, self.n, hl));
    }

    /// The same width in blanks, for the lines a prefix goes on with.
    fn blank(&self) -> Line {
        let mut l = Line::default();
        l.push(&" ".repeat(width(&self.text)), None);
        l
    }
}

/// The length of the run of `c` at `s[i..]`.
fn run(s: &[char], i: usize, c: char) -> usize {
    s[i.min(s.len())..].iter().take_while(|&&x| x == c).count()
}

/// Where the next run of exactly `k` `c` is, from `from` on.
fn find_run(s: &[char], from: usize, c: char, k: usize) -> Option<usize> {
    let mut j = from;
    while j < s.len() {
        if s[j] == c {
            let r = run(s, j, c);
            if r == k {
                return Some(j);
            }
            j += r;
        } else {
            j += 1;
        }
    }
    None
}

/// Where the emphasis opened with `d` chars `c` closes, from `from` on
/// (code spans and escapes skipped; a run of 2 does not close one of 1).
fn closer(s: &[char], from: usize, c: char, d: usize) -> Option<usize> {
    let mut j = from;
    while j < s.len() {
        match s[j] {
            '\\' => j += 2,
            '`' => {
                let k = run(s, j, '`');
                j = find_run(s, j + k, '`', k).map_or(j + k, |e| e + k);
            }
            x if x == c => {
                let r = run(s, j, c);
                let ok = j > from && !s[j - 1].is_whitespace() && (c != '_' || !s.get(j + r).is_some_and(|x| x.is_alphanumeric()));
                if ok && (r == d || r >= 3) {
                    return Some(j + r - d);
                }
                j += r;
            }
            _ => j += 1,
        }
    }
    None
}

/// `[text](url)` at `s[i]` (`[`): the text, the URL and where it ends.
fn link(s: &[char], i: usize) -> Option<(&[char], String, usize)> {
    let mut depth = 0;
    let mut j = i;
    let close = loop {
        match s.get(j)? {
            '\\' => j += 1,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break j;
                }
            }
            _ => {}
        }
        j += 1;
    };
    if s.get(close + 1) != Some(&'(') {
        return None;
    }
    let (mut depth, mut k) = (0, close + 1);
    let end = loop {
        match s.get(k)? {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    break k;
                }
            }
            _ => {}
        }
        k += 1;
    };
    let inside: String = s[close + 2..end].iter().collect();
    let url = crate::builtin::imagefile::md_dest(&inside);
    Some((&s[i + 1..close], url, end + 1))
}

/// Inline Markdown `s` added to `l`: emphasis, code, links. The images it
/// has go to `images` (alt text, path), for lines of their own.
fn inline(l: &mut Line, s: &[char], images: &mut Vec<(String, String)>) {
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        match c {
            '\\' if s.get(i + 1).is_some_and(|c| c.is_ascii_punctuation()) => {
                l.push_char(s[i + 1]);
                i += 2;
            }
            '`' => {
                let k = run(s, i, '`');
                match find_run(s, i + k, '`', k) {
                    Some(j) => {
                        let code: String = s[i + k..j].iter().collect();
                        let code = match code.strip_prefix(' ').and_then(|t| t.strip_suffix(' ')) {
                            Some(t) if !t.trim().is_empty() => t.to_string(),
                            _ => code,
                        };
                        l.push(&code, Some(Hl::KiriPreviewCode));
                        i = j + k;
                    }
                    None => {
                        l.push(&"`".repeat(k), None);
                        i += k;
                    }
                }
            }
            '!' if s.get(i + 1) == Some(&'[') => match link(s, i + 1) {
                Some((alt, url, end)) => {
                    images.push((alt.iter().collect(), url));
                    i = end;
                }
                None => {
                    l.push_char('!');
                    i += 1;
                }
            },
            '[' => match link(s, i) {
                Some((text, url, end)) => {
                    let k = l.spans.len();
                    l.spans.push((l.n, l.n, Hl::KiriPreviewLink));
                    let start = l.n;
                    inline(l, text, images);
                    l.spans[k].1 = l.n;
                    let shown: String = l.text.chars().skip(start).collect();
                    if !url.is_empty() && shown != url {
                        l.push(" ", None);
                        l.push(&format!("({url})"), Some(Hl::KiriPreviewUrl));
                    }
                    i = end;
                }
                None => {
                    l.push_char('[');
                    i += 1;
                }
            },
            '<' => {
                let end = s[i..].iter().position(|&x| x == '>' || x == ' ').map(|k| i + k).filter(|&k| s[k] == '>');
                let url: String = end.map_or(String::new(), |e| s[i + 1..e].iter().collect());
                if ["http://", "https://", "mailto:"].iter().any(|p| url.starts_with(p)) {
                    l.push(&url, Some(Hl::KiriPreviewLink));
                    i = end.unwrap_or(i) + 1;
                } else {
                    l.push_char('<');
                    i += 1;
                }
            }
            '*' | '_' | '~' => {
                let k = run(s, i, c);
                let d = if c == '~' { 2 } else { k.min(2) };
                let opens = (c != '~' || k == 2)
                    && s.get(i + d).is_some_and(|x| !x.is_whitespace())
                    && (c != '_' || i == 0 || !s[i - 1].is_alphanumeric());
                match closer(s, i + d, c, d).filter(|_| opens) {
                    Some(j) => {
                        let hl = match (c, d) {
                            ('~', _) => Hl::KiriPreviewStrike,
                            (_, 2) => Hl::KiriPreviewStrong,
                            _ => Hl::KiriPreviewEmphasis,
                        };
                        let at = l.spans.len();
                        l.spans.push((l.n, l.n, hl));
                        inline(l, &s[i + d..j], images);
                        l.spans[at].1 = l.n;
                        i = j + d;
                    }
                    None => {
                        l.push(&c.to_string().repeat(k), None);
                        i += k;
                    }
                }
            }
            _ => {
                l.push_char(c);
                i += 1;
            }
        }
    }
}

/// Leading blanks in columns (a tab to the next multiple of 4, as
/// Markdown has it), and the rest.
fn indent(s: &str) -> (usize, &str) {
    let mut cols = 0;
    for (i, c) in s.char_indices() {
        match c {
            ' ' => cols += 1,
            '\t' => cols += 4 - cols % 4,
            _ => return (cols, &s[i..]),
        }
    }
    (cols, "")
}

/// `s` without up to `n` columns of leading blanks.
fn dedent(s: &str, n: usize) -> &str {
    let mut cols = 0;
    for (i, c) in s.char_indices() {
        if cols >= n || !matches!(c, ' ' | '\t') {
            return &s[i..];
        }
        cols += if c == '\t' { 4 - cols % 4 } else { 1 };
    }
    ""
}

/// Tabs as blanks, to tab stops of `ts`.
fn expand(s: &str, ts: usize) -> String {
    let ts = ts.max(1);
    let mut out = String::with_capacity(s.len());
    let mut col = 0;
    for c in s.chars() {
        if c == '\t' {
            let n = ts - col % ts;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push(c);
            col += char_width(c, col, ts);
        }
    }
    out
}

/// A fence that opens a code block: its char, its length and the info.
fn fence_open(rest: &str) -> Option<(char, usize, &str)> {
    let c = rest.chars().next().filter(|&c| c == '`' || c == '~')?;
    let k = rest.chars().take_while(|&x| x == c).count();
    let info = rest[k..].trim();
    (k >= 3 && !(c == '`' && info.contains('`'))).then_some((c, k, info))
}

/// `### text ###`: the level and the text.
fn atx(rest: &str) -> Option<(usize, &str)> {
    let k = rest.chars().take_while(|&c| c == '#').count();
    let after = &rest[k..];
    if !(1..=6).contains(&k) || !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let t = after.trim();
    let shut = t.trim_end_matches('#');
    Some((k, if shut.is_empty() || shut.ends_with([' ', '\t']) { shut.trim_end() } else { t }))
}

fn is_rule(rest: &str) -> bool {
    let mut it = rest.chars().filter(|c| !c.is_whitespace());
    let Some(c) = it.next().filter(|c| matches!(c, '-' | '*' | '_')) else { return false };
    let mut n = 1;
    for x in it {
        if x != c {
            return false;
        }
        n += 1;
    }
    n >= 3
}

/// A list item: its number and delimiter (None for a bullet), its text.
fn item(rest: &str) -> Option<(Option<(u64, char)>, &str)> {
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let (num, after) = if digits == 0 {
        rest.strip_prefix(['-', '*', '+']).map(|a| (None, a))?
    } else {
        let a = &rest[digits..];
        let d = a.chars().next().filter(|&d| (d == '.' || d == ')') && digits <= 9)?;
        (Some((rest[..digits].parse().ok()?, d)), &a[1..])
    };
    (after.is_empty() || after.starts_with([' ', '\t'])).then(|| (num, after.trim()))
}

/// The cells of a table row.
fn cells(s: &str) -> Vec<String> {
    let t = s.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let (mut out, mut cur, mut code, mut esc) = (Vec::new(), String::new(), false, false);
    for c in t.chars() {
        if esc {
            if c != '|' {
                cur.push('\\');
            }
            cur.push(c);
            esc = false;
            continue;
        }
        match c {
            '\\' => esc = true,
            '`' => {
                code = !code;
                cur.push(c);
            }
            '|' if !code => out.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    if esc {
        cur.push('\\');
    }
    if !(cur.trim().is_empty() && t.ends_with('|')) {
        out.push(cur.trim().to_string());
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

/// The row under a table's header: how each column is aligned.
fn delimiter(s: &str) -> Option<Vec<Align>> {
    if !s.contains('-') {
        return None;
    }
    cells(s)
        .iter()
        .map(|c| {
            let (l, r) = (c.starts_with(':'), c.ends_with(':') && c.len() > 1);
            let mid = c.trim_start_matches(':').trim_end_matches(':');
            (!mid.is_empty() && mid.chars().all(|x| x == '-')).then_some(match (l, r) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            })
        })
        .collect()
}

/// The language of a code block's info (```` ```rust ````, ```` ```py ````).
fn code_lang(name: &str) -> Option<&'static Lang> {
    let n = name.to_ascii_lowercase();
    let n = match n.as_str() {
        "shell" | "console" | "shellsession" => "sh",
        n => n,
    };
    syntax::for_filetype(n).or_else(|| syntax::detect(Path::new(&format!("x.{n}"))))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Item,
    Quote(usize),
}

/// A paragraph being read: its lines join until something else starts.
struct Para {
    kind: Kind,
    /// Drawn before its first line, and before the lines after a hard
    /// break.
    first: Line,
    rest: Line,
    base: Option<Hl>,
    /// The Markdown text, one part per hard break.
    parts: Vec<String>,
}

/// What one source line is.
enum Block<'s> {
    Blank,
    Fence { ch: char, k: usize, info: &'s str, ind: usize },
    Heading(usize, &'s str),
    Setext(usize),
    Rule,
    Quote(usize, &'s str),
    Item(Option<(u64, char)>, &'s str, usize),
    Table,
    Text(&'s str, usize),
}

struct Fmt<'a> {
    doc: Doc,
    ctx: &'a Ctx<'a>,
    para: Option<Para>,
    /// The lists open: the indent of their markers, the next number and
    /// the char after it (another one starts another list).
    lists: Vec<(usize, u64, char)>,
}

/// Format Markdown `lines`.
pub fn format<S: AsRef<str>>(lines: &[S], ctx: &Ctx) -> Doc {
    let mut f = Fmt { doc: Doc::default(), ctx, para: None, lists: Vec::new() };
    let mut i = 0;
    while i < lines.len() {
        i = f.line(lines, i);
    }
    f.flush();
    f.doc
}

impl Fmt<'_> {
    fn emit(&mut self, l: Line) {
        self.doc.lines.push(l.text);
        self.doc.spans.push(l.spans);
    }

    /// The next source line goes to the next preview line.
    fn here(&mut self) {
        self.doc.map.push(self.doc.lines.len());
    }

    fn classify<'s, S: AsRef<str>>(&self, lines: &'s [S], i: usize) -> Block<'s> {
        let s = lines[i].as_ref();
        let (ind, rest) = indent(s);
        if rest.is_empty() {
            return Block::Blank;
        }
        if ind <= 3 || !self.lists.is_empty() {
            if let Some((ch, k, info)) = fence_open(rest) {
                return Block::Fence { ch, k, info, ind };
            }
        }
        if ind <= 3 {
            if let Some((k, t)) = atx(rest) {
                return Block::Heading(k, t);
            }
            if matches!(self.para, Some(Para { kind: Kind::Plain, .. })) {
                let t = rest.trim_end();
                if t.chars().all(|c| c == '=') {
                    return Block::Setext(1);
                }
                if t.chars().all(|c| c == '-') {
                    return Block::Setext(2);
                }
            }
            if is_rule(rest) {
                return Block::Rule;
            }
            if rest.starts_with('>') {
                let (mut depth, mut t) = (0, rest);
                while let Some(r) = t.strip_prefix('>') {
                    depth += 1;
                    t = r.strip_prefix(' ').unwrap_or(r).trim_start();
                }
                return Block::Quote(depth, t.trim_end());
            }
        }
        if let Some((num, t)) = item(rest) {
            return Block::Item(num, t, ind);
        }
        if rest.contains('|') && lines.get(i + 1).and_then(|n| delimiter(n.as_ref())).is_some_and(|a| a.len() == cells(s).len()) {
            return Block::Table;
        }
        Block::Text(rest, ind)
    }

    /// Read line `i` (and the lines after it that belong to it); returns
    /// the next line to read.
    fn line<S: AsRef<str>>(&mut self, lines: &[S], i: usize) -> usize {
        let b = self.classify(lines, i);
        // What goes on the paragraph being read.
        match (&b, &self.para) {
            (Block::Text(t, _), Some(_)) => {
                self.here();
                self.join(t);
                return i + 1;
            }
            (Block::Quote(d, t), Some(Para { kind: Kind::Quote(e), .. })) if d == e && !t.is_empty() => {
                self.here();
                self.join(t);
                return i + 1;
            }
            (Block::Setext(level), _) => {
                let p = self.para.take().expect("a setext heading follows a paragraph");
                self.heading(*level, &p.parts.join(" "));
                self.here();
                return i + 1;
            }
            _ => {}
        }
        self.flush();
        self.here();
        match b {
            Block::Blank => {
                if self.doc.lines.last().is_some_and(|l| !l.is_empty()) {
                    self.emit(Line::default());
                }
            }
            Block::Fence { ch, k, info, ind } => return self.fence(lines, i, ch, k, info, ind),
            Block::Heading(level, t) => {
                self.lists.clear();
                self.heading(level, t);
            }
            Block::Setext(_) => unreachable!("handled above"),
            Block::Rule => {
                self.lists.clear();
                let mut l = Line::default();
                l.push(&"─".repeat(self.ctx.width.clamp(3, 200)), Some(Hl::KiriPreviewMarker));
                self.emit(l);
            }
            Block::Quote(depth, t) => {
                let mut bars = Line::default();
                bars.push(&"│ ".repeat(depth), Some(Hl::KiriPreviewMarker));
                if t.is_empty() {
                    self.emit(bars);
                } else {
                    self.para = Some(Para { kind: Kind::Quote(depth), first: bars.clone(), rest: bars, base: Some(Hl::KiriPreviewQuote), parts: vec![t.to_string()] });
                }
            }
            Block::Item(num, t, ind) => {
                while self.lists.last().is_some_and(|&(top, ..)| top > ind) {
                    self.lists.pop();
                }
                let delim = num.map_or(' ', |(_, d)| d);
                let new = self.lists.last().is_none_or(|&(top, _, d)| top < ind || d != delim);
                if new {
                    if self.lists.last().is_some_and(|&(top, ..)| top == ind) {
                        self.lists.pop();
                    }
                    self.lists.push((ind, 1, delim));
                }
                let level = self.lists.len() - 1;
                let mut first = Line::default();
                first.push(&"  ".repeat(level), None);
                match num {
                    Some((n, d)) => {
                        let top = self.lists.last_mut().expect("pushed above");
                        let n = if new { n } else { top.1 };
                        top.1 = n + 1;
                        first.push(&format!("{n}{d} "), Some(Hl::KiriPreviewMarker));
                    }
                    None => first.push(&format!("{} ", BULLETS[level % BULLETS.len()]), Some(Hl::KiriPreviewMarker)),
                }
                let rest = first.blank();
                let mut t = t;
                for (box_, shown) in [("[ ]", "[ ] "), ("[x]", "[x] "), ("[X]", "[x] ")] {
                    if let Some(r) = t.strip_prefix(box_).filter(|r| r.is_empty() || r.starts_with(' ')) {
                        first.push(shown, Some(Hl::KiriPreviewMarker));
                        t = r.trim_start();
                    }
                }
                self.para = Some(Para { kind: Kind::Item, first, rest, base: None, parts: vec![t.to_string()] });
            }
            Block::Table => return self.table(lines, i),
            Block::Text(t, ind) => {
                // Text indented under a list item goes on with the item.
                let level = self.lists.iter().filter(|&&(top, ..)| top < ind).count();
                if level == 0 {
                    self.lists.clear();
                }
                let mut first = Line::default();
                first.push(&"  ".repeat(level), None);
                let kind = if level > 0 { Kind::Item } else { Kind::Plain };
                self.para = Some(Para { kind, rest: first.clone(), first, base: None, parts: vec![t.to_string()] });
            }
        }
        i + 1
    }

    /// Text that goes on the paragraph: after a space, or a new line after
    /// a hard break (two blanks or `\` at the end). Two lines of wide text
    /// (Japanese) join without a space.
    fn join(&mut self, t: &str) {
        let p = self.para.as_mut().expect("a paragraph is being read");
        let last = p.parts.last_mut().expect("a paragraph has text");
        let t = t.trim();
        if last.ends_with("  ") || (last.ends_with('\\') && !last.ends_with("\\\\")) {
            let kept = last.trim_end().trim_end_matches('\\').len();
            last.truncate(kept);
            p.parts.push(t.to_string());
            return;
        }
        let wide = |c: Option<char>| c.is_some_and(|c| char_width(c, 0, 1) == 2);
        if !(wide(last.trim_end().chars().last()) && wide(t.chars().next())) {
            last.push(' ');
        }
        last.push_str(t);
    }

    fn flush(&mut self) {
        let Some(p) = self.para.take() else { return };
        let mut images = Vec::new();
        for (k, part) in p.parts.iter().enumerate() {
            let mut l = if k == 0 { p.first.clone() } else { p.rest.clone() };
            let start = l.n;
            let had = images.len();
            inline(&mut l, &part.trim().chars().collect::<Vec<_>>(), &mut images);
            // A line of images only is drawn as their lines.
            if images.len() > had && l.text.chars().skip(start).all(char::is_whitespace) {
                continue;
            }
            if let Some(b) = p.base {
                l.under(start, b);
            }
            self.emit(l);
        }
        for (alt, url) in images {
            self.image(&p.rest, &alt, &url);
        }
    }

    fn heading(&mut self, level: usize, t: &str) {
        let mut l = Line::default();
        l.push(&format!("{} ", "#".repeat(level)), Some(Hl::KiriPreviewMarker));
        let mut images = Vec::new();
        inline(&mut l, &t.chars().collect::<Vec<_>>(), &mut images);
        l.under(0, HEADINGS[level - 1]);
        self.emit(l);
        for (alt, url) in images {
            self.image(&Line::default(), &alt, &url);
        }
    }

    /// The line of an image: "image: path (W×H)", and its alt text.
    fn image(&mut self, prefix: &Line, alt: &str, url: &str) {
        let mut l = prefix.clone();
        let mut text = format!("image: {url}");
        let mut target = None;
        if let Some(p) = crate::builtin::imagefile::local_path(url, self.ctx.dir) {
            match image_size(&p) {
                Some((w, h)) => text.push_str(&format!(" ({w}×{h})")),
                None if !p.exists() => text.push_str(" (not found)"),
                None => {}
            }
            target = p.exists().then_some(Target::File(p));
        }
        l.push(&text, Some(Hl::KiriPreviewImage));
        if !alt.is_empty() {
            l.push(&format!("  {alt}"), Some(Hl::KiriPreviewMarker));
        }
        let picture = match &target {
            Some(Target::File(p)) => (self.ctx.picture)(p).map(|(c, r)| (p.clone(), c, r)),
            _ => None,
        };
        if let Some(t) = target {
            self.doc.targets.push((self.doc.lines.len(), t));
        }
        self.emit(l);
        // The picture under it: blank lines (that `<CR>` opens too).
        if let Some((p, cols, rows)) = picture {
            let first = self.doc.lines.len();
            for k in first..first + rows {
                self.doc.targets.push((k, Target::File(p.clone())));
                self.emit(Line::default());
            }
            self.doc.pictures.push((first, p, cols, rows));
        }
    }

    /// A fenced code block from line `i`: its language on a line of its
    /// own, then its lines in the language's colours on a background, or a
    /// Mermaid diagram drawn as text.
    fn fence<S: AsRef<str>>(&mut self, lines: &[S], i: usize, ch: char, k: usize, info: &str, ind: usize) -> usize {
        let mut j = i + 1;
        let mut body: Vec<String> = Vec::new();
        while j < lines.len() {
            let (ci, r) = indent(lines[j].as_ref());
            if r.chars().take_while(|&c| c == ch).count() >= k && r.trim_start_matches(ch).trim().is_empty() && ci <= ind + 3 {
                break;
            }
            body.push(expand(dedent(lines[j].as_ref(), ind), self.ctx.tabstop));
            j += 1;
        }
        let name = info.split_whitespace().next().unwrap_or("");
        let start = self.doc.lines.len();
        // A Mermaid block: the picture of its image when it was drawn (its
        // source made as `diagram::source` makes it, to find the same
        // image), else its drawing as text, else its source.
        let src: String = body.iter().map(|l| format!("{l}\n")).collect();
        let picture = if name == "mermaid" { (self.ctx.drawn)(&src).and_then(|p| (self.ctx.picture)(&p).map(|(c, r)| (p, c, r))) } else { None };
        let drawn = if name == "mermaid" && picture.is_none() { (self.ctx.diagram)(&body.join("\n")) } else { None };
        let shown: &[String] = if picture.is_some() { &[] } else { drawn.as_deref().unwrap_or(&body[..]) };
        let inner = shown.iter().map(|l| width(l)).max().unwrap_or(0).max(width(name));
        let pad = |l: &mut Line| {
            let w = width(&l.text);
            let to = if self.ctx.width > 0 { (inner + 4).min(self.ctx.width) } else { inner + 4 };
            if w < to {
                l.push(&" ".repeat(to - w), None);
            }
            l.under(0, Hl::KiriPreviewCodeBlock);
        };
        let mut label = Line::default();
        label.push(&format!("  {name}"), Some(Hl::KiriPreviewMarker));
        pad(&mut label);
        self.emit(label);
        let lang = if drawn.is_some() { None } else { code_lang(name) };
        let mut in_block = false;
        for text in shown {
            let mut l = Line::default();
            l.push("  ", None);
            if let Some(lang) = lang {
                let chars: Vec<char> = text.chars().collect();
                let toks = syntax::highlight(lang, &chars, &mut in_block);
                let mut a = 0;
                while a < toks.len() {
                    let z = a + toks[a..].iter().take_while(|&&t| t == toks[a]).count();
                    let s: String = chars[a..z].iter().collect();
                    l.push(&s, crate::render::tok_hl(toks[a]));
                    a = z;
                }
            } else {
                l.push(text, None);
            }
            pad(&mut l);
            self.emit(l);
        }
        if let Some((p, cols, rows)) = picture {
            let first = self.doc.lines.len();
            for _ in 0..rows {
                self.emit(Line::default());
            }
            self.doc.pictures.push((first, p, cols, rows));
        }
        #[cfg(feature = "diagram")]
        if name == "mermaid" {
            for l in start..self.doc.lines.len() {
                self.doc.targets.push((l, Target::Diagram(src.clone())));
            }
        }
        // The source's lines: spread over the drawing's.
        let (n, m) = (body.len(), self.doc.lines.len() - start - 1);
        for r in 0..n {
            self.doc.map.push(start + 1 + if n == m { r } else { r * m / n });
        }
        if j < lines.len() {
            self.here();
            j + 1
        } else {
            j
        }
    }

    /// A table from line `i` (the header; the delimiter row under it):
    /// the columns lined up by display width, as the delimiter aligns them.
    fn table<S: AsRef<str>>(&mut self, lines: &[S], i: usize) -> usize {
        self.lists.clear();
        let aligns = delimiter(lines[i + 1].as_ref()).expect("checked by classify");
        let cols = aligns.len();
        let mut rows = vec![cells(lines[i].as_ref())];
        let mut j = i + 2;
        while j < lines.len() && lines[j].as_ref().contains('|') && !lines[j].as_ref().trim().is_empty() {
            rows.push(cells(lines[j].as_ref()));
            j += 1;
        }
        let mut images = Vec::new();
        let made: Vec<Vec<Line>> = rows
            .iter()
            .map(|r| {
                (0..cols)
                    .map(|k| {
                        let mut l = Line::default();
                        if let Some(c) = r.get(k) {
                            inline(&mut l, &c.chars().collect::<Vec<_>>(), &mut images);
                        }
                        l
                    })
                    .collect()
            })
            .collect();
        let widths: Vec<usize> = (0..cols).map(|k| made.iter().map(|r| width(&r[k].text)).max().unwrap_or(0)).collect();
        for (ri, row) in made.iter().enumerate() {
            if ri == 1 {
                self.here();
                let mut sep = Line::default();
                let bars: Vec<String> = widths.iter().map(|&w| "─".repeat(w)).collect();
                sep.push(&bars.join("─┼─"), Some(Hl::KiriPreviewMarker));
                self.emit(sep);
            }
            if ri > 0 {
                self.here();
            }
            let mut l = Line::default();
            for (k, cell) in row.iter().enumerate() {
                if k > 0 {
                    l.push(" │ ", Some(Hl::KiriPreviewMarker));
                }
                let pad = widths[k] - width(&cell.text);
                let (a, z) = match aligns[k] {
                    Align::Left => (0, pad),
                    Align::Right => (pad, 0),
                    Align::Center => (pad / 2, pad - pad / 2),
                };
                l.push(&" ".repeat(a), None);
                l.append(cell);
                l.push(&" ".repeat(z), None);
            }
            let l = Line { text: l.text.trim_end().to_string(), n: l.text.trim_end().chars().count(), spans: l.spans };
            let mut l = l;
            if ri == 0 {
                l.under(0, Hl::KiriPreviewTableHead);
            }
            self.emit(l);
        }
        if made.len() == 1 {
            // A header alone: its delimiter row still has a line.
            self.here();
            let mut sep = Line::default();
            sep.push(&widths.iter().map(|&w| "─".repeat(w)).collect::<Vec<_>>().join("─┼─"), Some(Hl::KiriPreviewMarker));
            self.emit(sep);
        }
        for (alt, url) in images {
            self.image(&Line::default(), &alt, &url);
        }
        j
    }
}

// ---- the window ----------------------------------------------------------

/// The previews open.
#[derive(Default)]
pub struct Previews(Vec<Preview>);

struct Preview {
    /// The window whose buffer is shown formatted.
    src_win: usize,
    /// The preview's window and buffer (`Buffer::id`).
    win: usize,
    buf: usize,
    /// What it was made from: the source (`Buffer::id`), its version, the
    /// width, and the number of mermaid text drawings finished (one that
    /// comes in makes it again).
    made: Option<(usize, u64, usize, u64, Pics)>,
    /// The preview buffer's version once made: another one means it was
    /// changed.
    own: u64,
    /// The source window's top line it last followed.
    top: Option<usize>,
    /// Without its lines, which are the buffer's text.
    doc: Doc,
}

/// The formatting of the preview in buffer `id` (`Buffer::id`), for the
/// renderer.
pub fn doc(ed: &Editor, id: usize) -> Option<&Doc> {
    ed.preview.0.iter().find(|p| p.buf == id).map(|p| &p.doc)
}

/// Whether a preview of this tab page shows buffer `id` (`Buffer::id`)
/// formatted.
pub fn shows(ed: &Editor, id: usize) -> bool {
    ed.preview.0.iter().any(|p| ed.wins.iter().any(|w| w.id == p.src_win) && ed.bufs[ed.win_state(p.src_win).0].id == id)
}

/// Whether the current window has a preview, or is one: what `:Preview`
/// would close (the switches of #43).
pub fn here(ed: &Editor) -> bool {
    ed.preview.0.iter().any(|p| p.win == ed.win || p.src_win == ed.win)
}

/// `:Preview`.
pub fn ex(ed: &mut Editor, name: &str, arg: &str) -> Option<Result<(), String>> {
    (name == "Preview").then(|| if arg.is_empty() { toggle(ed) } else { Err("Preview: takes no argument".into()) })
}

/// `:Preview` and `<Plug>(kiri-preview)`: open the preview of the current
/// window on its right, the cursor staying here; in a window that has one
/// (or in the preview), close it. An HTML page, an image or a PDF is
/// opened with 'openprg' instead (the browser, the viewer), as the hub's
/// editor opens them in a new tab: the file as written.
pub fn toggle(ed: &mut Editor) -> Result<(), String> {
    let win = ed.win;
    if let Some(k) = ed.preview.0.iter().position(|p| p.win == win || p.src_win == win) {
        let p = ed.preview.0.remove(k);
        close(ed, &p);
        return Ok(());
    }
    if let Some(path) = ed.buf().path.clone().filter(|p| outside(p)) {
        crate::builtin::open_external(&ed.set.openprg, &path)?;
        let note = if ed.buf().modified() { " as written (this buffer has changes not written)" } else { "" };
        ed.info(format!("opened {}{note}", path.display()));
        return Ok(());
    }
    let b = ed.buf();
    let name = b.path.as_deref().and_then(Path::file_name).map_or_else(|| b.display_name(), |n| n.to_string_lossy().into_owned());
    let mut p = ed.empty_buffer();
    p.scratch_name = Some(format!("[preview {name}]"));
    let id = p.id;
    ed.bufs.push(p);
    let spr = std::mem::replace(&mut ed.set.splitright, true);
    let res = ed.split_window(true, Some(ed.bufs.len() - 1), None);
    ed.set.splitright = spr;
    if let Err(e) = res {
        ed.bufs.pop();
        return Err(e);
    }
    let pwin = ed.win;
    ed.goto_win(win);
    ed.preview.0.push(Preview { src_win: win, win: pwin, buf: id, made: None, own: 0, top: None, doc: Doc::default() });
    refresh(ed);
    Ok(())
}

/// A file seen by another program: an HTML page, an image or a PDF.
fn outside(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "html" | "htm" | "pdf" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" | "bmp" | "ico")
}

/// The preview goes: its buffer, and its window with it (unless that is
/// the last one).
fn close(ed: &mut Editor, p: &Preview) {
    if let Some(i) = ed.bufs.iter().position(|b| b.id == p.buf) {
        ed.delete_buffer(i);
    }
}

fn alive(ed: &Editor, id: usize) -> bool {
    ed.wins.iter().any(|w| w.id == id) || ed.tabs.iter().any(|t| t.wins.iter().any(|w| w.id == id))
}

/// Before a frame: each preview of this tab page made again if its source
/// changed (or it was changed), and scrolled to its source window's top.
/// A preview whose window or source window was closed goes.
fn diagram_gen(ed: &Editor) -> u64 {
    #[cfg(feature = "diagram")]
    return ed.diagrams.gen();
    #[cfg(not(feature = "diagram"))]
    {
        let _ = ed;
        0
    }
}

pub fn refresh(ed: &mut Editor) {
    let mut k = 0;
    while k < ed.preview.0.len() {
        let (win, src_win, buf) = (ed.preview.0[k].win, ed.preview.0[k].src_win, ed.preview.0[k].buf);
        let pbi = ed.bufs.iter().position(|b| b.id == buf);
        let shown = |ed: &Editor, id| ed.wins.iter().any(|w| w.id == id);
        let ok = pbi.is_some() && alive(ed, win) && alive(ed, src_win) && (!shown(ed, win) || Some(ed.win_state(win).0) == pbi);
        let Some(pbi) = pbi.filter(|_| ok) else {
            let p = ed.preview.0.remove(k);
            close(ed, &p);
            continue;
        };
        k += 1;
        // In another tab page; or being typed into (it is put back after).
        if !shown(ed, win) || !shown(ed, src_win) || (ed.win == win && ed.mode != Mode::Normal) {
            continue;
        }
        let (sbi, view) = ed.win_state(src_win);
        if sbi == pbi {
            continue;
        }
        let r = ed.win_rect(win);
        let width = r.text_w().saturating_sub(crate::window::gutter_width(&ed.bufs[pbi], &ed.set, ed.wins[ed.win_idx(win)].fold_width()));
        let pics = pics(ed, r.text_h());
        let made = (ed.bufs[sbi].id, ed.bufs[sbi].version, width, diagram_gen(ed), pics);
        let p = &ed.preview.0[k - 1];
        let stale = p.made != Some(made) || ed.bufs[pbi].version != p.own;
        if stale {
            build(ed, k - 1, sbi, pbi, width, pics);
        }
        if stale || ed.preview.0[k - 1].top != Some(view.top) {
            ed.preview.0[k - 1].top = Some(view.top);
            scroll(ed, k - 1, pbi, view.top);
        }
    }
}

/// How the pictures are drawn (#34): the most rows one takes (0: none are)
/// and the size of a cell in pixels.
type Pics = (usize, (u32, u32));

/// A picture takes at most half of the window's height.
fn pics(ed: &Editor, height: usize) -> Pics {
    #[cfg(feature = "image")]
    if crate::builtin::picture::enabled(ed) {
        return ((height / 2).max(1), crate::builtin::picture::cell_px());
    }
    let _ = (ed, height);
    (0, (0, 0))
}

/// Make preview `k` of buffer `sbi` into buffer `pbi`.
fn build(ed: &mut Editor, k: usize, sbi: usize, pbi: usize, width: usize, pics: Pics) {
    let src = &ed.bufs[sbi];
    let whole = src.text.to_string();
    let lines: Vec<&str> = whole.split('\n').collect();
    let dir = src.path.as_deref().map(|p| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())).and_then(|p| p.parent().map(Path::to_path_buf));
    #[cfg(feature = "diagram")]
    let diagram = |s: &str| ed.diagram_text(s);
    #[cfg(not(feature = "diagram"))]
    let diagram = |_: &str| None;
    #[cfg(feature = "image")]
    let picture = |p: &Path| {
        let size = crate::builtin::picture::png_size(p).filter(|_| pics.0 > 0)?;
        let (c, r) = crate::builtin::picture::fit(size, pics.1, (width, pics.0));
        (c > 0 && r > 0).then_some((c, r))
    };
    #[cfg(not(feature = "image"))]
    let picture = |_: &Path| None;
    // Only when pictures are drawn: it looks at the cache on disk.
    #[cfg(feature = "diagram")]
    let drawn = |s: &str| (pics.0 > 0).then(|| ed.diagram_png(s)).flatten();
    #[cfg(not(feature = "diagram"))]
    let drawn = |_: &str| None;
    let ctx = Ctx { width, tabstop: src.opt.tabstop, dir: dir.as_deref(), diagram: &diagram, picture: &picture, drawn: &drawn };
    let mut doc = format(&lines, &ctx);
    let made = (src.id, src.version, width, diagram_gen(ed), pics);
    let b = &mut ed.bufs[pbi];
    // Not edits for the other windows to follow: its window is scrolled
    // here.
    let log = b.changes.take();
    put(b, &std::mem::take(&mut doc.lines));
    b.changes = log.map(|_| Vec::new());
    #[cfg(feature = "brainfog")]
    {
        b.changelist = Default::default();
    }
    // Nothing to undo, nothing to write, and nothing for the deep fog.
    b.undo = UndoTree::default();
    b.mark_saved();
    if b.fog_base.is_some() {
        b.fog_base = Some((b.text.clone(), b.empty));
    }
    let last = b.last_line();
    b.cursor.line = b.cursor.line.min(last);
    b.cursor.col = b.cursor.col.min(b.line_len(b.cursor.line).saturating_sub(1));
    b.top = b.top.min(last);
    let own = b.version;
    let p = &mut ed.preview.0[k];
    (p.made, p.own, p.doc) = (Some(made), own, doc);
}

/// The text of `b` made `lines`: only the lines between the ones that
/// stayed the same at both ends are replaced (a whole new text would cost
/// more than the formatting, in a long document).
fn put(b: &mut crate::buffer::Buffer, lines: &[String]) {
    // (Compared as one string: a line at a time from the rope costs more.)
    let was = b.text.to_string();
    let was: Vec<&str> = was.split('\n').collect();
    let (old, n) = (was.len(), lines.len());
    let a = was.iter().zip(lines).take_while(|(x, y)| **x == y.as_str()).count();
    let z = was[a..].iter().rev().zip(lines[a..].iter().rev()).take_while(|(x, y)| **x == y.as_str()).count();
    if a == old && a == n {
        return;
    }
    let mid = &lines[a..n - z];
    let (start, end, text) = if z > 0 {
        // Up to the start of the first line that stays.
        (b.text.line_to_char(a), b.text.line_to_char(old - z), mid.iter().map(|l| format!("{l}\n")).collect::<String>())
    } else if a > 0 {
        // From the end of the last line that stays.
        (b.text.line_to_char(a - 1) + b.line_len(a - 1), b.text.len_chars(), mid.iter().map(|l| format!("\n{l}")).collect())
    } else {
        (0, b.text.len_chars(), mid.join("\n"))
    };
    b.replace(start..end, &text);
    b.empty = b.text.len_chars() == 0;
}

/// The preview's top to the line source line `top` went to (not while the
/// person is in the preview).
fn scroll(ed: &mut Editor, k: usize, pbi: usize, top: usize) {
    let p = &ed.preview.0[k];
    if ed.win == p.win {
        return;
    }
    let map = &p.doc.map;
    let last = ed.bufs[pbi].last_line();
    let at = map.get(top).or(map.last()).copied().unwrap_or(0).min(last);
    let i = ed.win_idx(p.win);
    let w = &mut ed.wins[i];
    w.view.top = at;
    w.view.skip = 0;
    w.view.left = 0;
    // The cursor inside 'scrolloff', so that nothing scrolls it back.
    w.view.cursor = Pos::new((at + ed.set.scrolloff).min(last), 0);
}

/// `<CR>` in a preview, on an image (or a diagram): open it. False when
/// the line opens nothing.
pub fn enter(ed: &mut Editor) -> bool {
    let (id, line) = (ed.buf().id, ed.buf().cursor.line);
    let Some(p) = ed.preview.0.iter().find(|p| p.buf == id) else { return false };
    let Some(t) = p.doc.targets.iter().find(|(l, _)| *l == line).map(|(_, t)| t.clone()) else { return false };
    let res = match t {
        Target::File(path) => {
            let res = crate::builtin::open_external(&ed.set.openprg, &path);
            if res.is_ok() {
                ed.info(format!("opened {}", path.display()));
            }
            res
        }
        #[cfg(feature = "diagram")]
        Target::Diagram(src) => ed.draw_diagram(src, None, true),
    };
    if let Err(e) = res {
        ed.error(e);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;

    fn no_picture(_: &Path) -> Option<(usize, usize)> {
        None
    }

    fn no_drawn(_: &str) -> Option<PathBuf> {
        None
    }

    fn fmt_in(src: &str, dir: Option<&Path>) -> Doc {
        let lines: Vec<String> = src.lines().map(String::from).collect();
        let none = |_: &str| None;
        let d = format(&lines, &Ctx { width: 20, tabstop: 8, dir, diagram: &none, picture: &no_picture, drawn: &no_drawn });
        assert_eq!(d.map.len(), lines.len(), "a place for every source line");
        assert!(d.map.windows(2).all(|w| w[0] <= w[1]), "the map never goes back: {:?}", d.map);
        assert!(d.map.iter().all(|&l| l <= d.lines.len()));
        d
    }

    fn fmt(src: &str) -> Doc {
        fmt_in(src, None)
    }

    /// Whether `text` on line `l` is drawn with `hl`.
    fn has(d: &Doc, l: usize, text: &str, hl: Hl) -> bool {
        let Some(b) = d.lines[l].find(text) else { return false };
        let a = d.lines[l][..b].chars().count();
        let z = a + text.chars().count();
        d.spans[l].iter().any(|&(s, e, h)| h == hl && s <= a && z <= e)
    }

    #[test]
    fn headings_and_inline() {
        let d = fmt("# Title\n\nSome **bold**, *it*, `code`, ~~gone~~ and [kiri](https://x.y).\n## Sub ##\nsnake_case_name a * b\n\\*not\\* <https://a.b> `` a`b `` **open");
        assert_eq!(d.lines[0], "# Title");
        assert!(has(&d, 0, "Title", Hl::KiriPreviewHeading1) && has(&d, 0, "#", Hl::KiriPreviewMarker));
        assert_eq!(d.lines[2], "Some bold, it, code, gone and kiri (https://x.y).");
        assert!(has(&d, 2, "bold", Hl::KiriPreviewStrong));
        assert!(has(&d, 2, "it", Hl::KiriPreviewEmphasis) && !has(&d, 2, "Some", Hl::KiriPreviewEmphasis));
        assert!(has(&d, 2, "code", Hl::KiriPreviewCode));
        assert!(has(&d, 2, "gone", Hl::KiriPreviewStrike));
        assert!(has(&d, 2, "kiri", Hl::KiriPreviewLink) && has(&d, 2, "(https://x.y)", Hl::KiriPreviewUrl));
        assert_eq!(d.lines[3], "## Sub");
        assert!(has(&d, 3, "Sub", Hl::KiriPreviewHeading2));
        assert_eq!(d.lines[4], "snake_case_name a * b *not* https://a.b a`b **open");
        assert!(has(&d, 4, "https://a.b", Hl::KiriPreviewLink) && has(&d, 4, "a`b", Hl::KiriPreviewCode));
        assert!(d.spans[4].iter().all(|s| s.2 != Hl::KiriPreviewEmphasis && s.2 != Hl::KiriPreviewStrong));
        // Nested: the outer group first, so the inner one is drawn over it.
        let d = fmt("**a *b* c**");
        assert_eq!(d.lines[0], "a b c");
        assert_eq!(d.spans[0], vec![(0, 5, Hl::KiriPreviewStrong), (2, 3, Hl::KiriPreviewEmphasis)]);
    }

    #[test]
    fn paragraphs_join() {
        // Wide text joins without a space; a hard break keeps its line.
        assert_eq!(fmt("日本語の\n文章です").lines, ["日本語の文章です"]);
        assert_eq!(fmt("a\nb\n\n\n\nc").lines, ["a b", "", "c"]);
        let d = fmt("a  \nb\\\nc");
        assert_eq!(d.lines, ["a", "b", "c"]);
        assert_eq!(d.map, [0, 0, 0]);
    }

    #[test]
    fn lists() {
        let d = fmt("- a\n  - b\n    - c\n      more\n- d\n- [ ] todo\n- [x] done\n\n1. one\n1. two\n   more\n3) three\n\n7. seven\n8. eight\n\nafter");
        assert_eq!(
            d.lines,
            ["• a", "  ◦ b", "    ▪ c more", "• d", "• [ ] todo", "• [x] done", "", "1. one", "2. two more", "3) three", "", "7. seven", "8. eight", "", "after"]
        );
        assert!(has(&d, 1, "◦", Hl::KiriPreviewMarker) && has(&d, 8, "2.", Hl::KiriPreviewMarker) && has(&d, 4, "[ ]", Hl::KiriPreviewMarker));
        // Text indented under an item, after a blank line, stays under it.
        assert_eq!(fmt("- a\n\n  more\nout").lines, ["• a", "", "  more out"]);
    }

    #[test]
    fn quotes_rules_setext() {
        let d = fmt("> quoted\n> more\n> > deep\n\n---\nTitle\n===\nSub\n---\n* * *");
        assert_eq!(d.lines, vec!["│ quoted more", "│ │ deep", "", &"─".repeat(20), "# Title", "## Sub", &"─".repeat(20)]);
        assert!(has(&d, 0, "quoted", Hl::KiriPreviewQuote) && has(&d, 0, "│", Hl::KiriPreviewMarker));
        assert!(has(&d, 4, "Title", Hl::KiriPreviewHeading1));
        assert_eq!(d.map, [0, 0, 1, 2, 3, 4, 5, 5, 6, 6]);
    }

    #[test]
    fn tables_line_up_by_display_width() {
        let d = fmt("| 名前 | n | mid |\n|:--|--:|:-:|\n| 日本語 | 1 | x |\n| **a** | 10 |\n\nafter");
        assert_eq!(d.lines[..4], ["名前   │  n │ mid", "───────┼────┼────", "日本語 │  1 │  x", "a      │ 10 │"]);
        let bar = |s: &str| width(&s[..s.rfind('│').unwrap()]);
        assert_eq!(bar(&d.lines[0]), bar(&d.lines[2]));
        assert!(has(&d, 0, "名前", Hl::KiriPreviewTableHead) && has(&d, 3, "a", Hl::KiriPreviewStrong));
        assert_eq!(d.map, [0, 1, 2, 3, 4, 5]);
        // Not a table: the delimiter row has another count of cells.
        assert_eq!(fmt("a | b\n---").lines, ["## a | b"]);
    }

    #[test]
    fn code_blocks() {
        let d = fmt("text\n```rust\nfn main() {}\n\tx\n```\nafter\n~~~\nplain\n~~~");
        assert_eq!(d.lines[1], "  rust          ");
        assert_eq!(d.lines[2], "  fn main() {}  ");
        assert_eq!(d.lines[3], "          x     ");
        assert_eq!(d.lines[4], "after");
        assert!(has(&d, 2, "fn", Hl::Keyword) && has(&d, 2, "fn main", Hl::KiriPreviewCodeBlock));
        assert_eq!(d.spans[2][0], (0, 16, Hl::KiriPreviewCodeBlock));
        assert!(has(&d, 1, "rust", Hl::KiriPreviewMarker));
        assert_eq!(d.map, [0, 1, 2, 3, 4, 4, 5, 6, 7]);
        assert_eq!(d.lines[6], "  plain  ");
        // Not closed: to the end. Wider than the window: not padded.
        assert_eq!(fmt("```\nabc").lines, ["       ", "  abc  "]);
        assert_eq!(fmt("```\nabcdefghijklmnopqrstuvwxyz\n```").lines[1], "  abcdefghijklmnopqrstuvwxyz");
        // Indented in a list item.
        assert_eq!(fmt("1. step\n   ```sh\n   echo hi\n   ```").lines, ["1. step", "  sh       ", "  echo hi  "]);
    }

    #[test]
    fn mermaid_drawn_as_text_or_shown() {
        let src: Vec<String> = "```mermaid\ngraph TD\nA-->B\n```".lines().map(String::from).collect();
        let none = |_: &str| None;
        let d = format(&src, &Ctx { width: 40, tabstop: 8, dir: None, diagram: &none, picture: &no_picture, drawn: &no_drawn });
        assert_eq!(d.lines[1].trim_end(), "  graph TD");
        let drawn = |s: &str| (s == "graph TD\nA-->B").then(|| vec!["┌─┐".to_string(), "│A│".into(), "└─┘".into()]);
        let d = format(&src, &Ctx { width: 40, tabstop: 8, dir: None, diagram: &drawn, picture: &no_picture, drawn: &no_drawn });
        assert_eq!(d.lines.iter().map(|l| l.trim_end()).collect::<Vec<_>>(), ["  mermaid", "  ┌─┐", "  │A│", "  └─┘"]);
        assert_eq!(d.map, [0, 1, 2, 4]);
        #[cfg(feature = "diagram")]
        assert_eq!(d.targets[1], (1, Target::Diagram("graph TD\nA-->B\n".into())));
    }

    /// A Mermaid block drawn before (#36): its picture under the label, in
    /// place of the text drawing, when pictures are drawn; `<CR>` on any of
    /// its lines draws it as `:Diagram` does.
    #[test]
    fn mermaid_picture() {
        let src: Vec<String> = "```mermaid\ngraph TD\nA-->B\n```\nafter".lines().map(String::from).collect();
        let text = |_: &str| Some(vec!["┌─┐".to_string()]);
        let png = |p: &Path| (p == Path::new("/c/d.png")).then_some((6, 3));
        let drawn = |s: &str| (s == "graph TD\nA-->B\n").then(|| PathBuf::from("/c/d.png"));
        let d = format(&src, &Ctx { width: 40, tabstop: 8, dir: None, diagram: &text, picture: &png, drawn: &drawn });
        assert_eq!(d.lines.iter().map(|l| l.trim_end()).collect::<Vec<_>>(), ["  mermaid", "", "", "", "after"]);
        assert_eq!(d.pictures, [(1, PathBuf::from("/c/d.png"), 6, 3)]);
        assert_eq!(d.lines[d.map[4]], "after");
        #[cfg(feature = "diagram")]
        assert!((0..4).all(|l| d.targets.contains(&(l, Target::Diagram("graph TD\nA-->B\n".into())))));
        // Pictures not drawn: the text drawing.
        let d = format(&src, &Ctx { width: 40, tabstop: 8, dir: None, diagram: &text, picture: &no_picture, drawn: &drawn });
        assert_eq!(d.lines[1].trim_end(), "  ┌─┐");
        assert!(d.pictures.is_empty());
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kiri-preview-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Image files: their size from the header.
    fn images(dir: &Path) {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend([0, 0, 1, 2, 0, 0, 0, 3, 8, 6, 0, 0, 0]);
        std::fs::write(dir.join("a.png"), png).unwrap();
        std::fs::write(dir.join("b b.gif"), b"GIF89a\x05\x00\x04\x00\x80\x00\x00").unwrap();
        // A JPEG with an APP0 segment before the frame.
        let mut jpg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 6, b'J', b'F', b'I', b'F', 0xff, 0xc0, 0, 17, 8, 0, 7, 0, 9, 3];
        jpg.extend([0; 12]);
        std::fs::write(dir.join("c.jpg"), jpg).unwrap();
        std::fs::write(dir.join("d.txt"), "not an image").unwrap();
    }

    #[test]
    fn image_lines() {
        let dir = tmp("images");
        images(&dir);
        assert_eq!(image_size(&dir.join("a.png")), Some((258, 3)));
        assert_eq!(image_size(&dir.join("c.jpg")), Some((9, 7)));
        let d = fmt_in("![logo](a.png)\n\ntext ![g](b%20b.gif) more\n\n![](c.jpg)\n\n![none](nope.png)\n\n![](https://x/y.png)\n\n![t](d.txt)", Some(&dir));
        assert_eq!(
            d.lines,
            ["image: a.png (258×3)  logo", "", "text  more", "image: b%20b.gif (5×4)  g", "", "image: c.jpg (9×7)", "", "image: nope.png (not found)  none", "", "image: https://x/y.png", "", "image: d.txt  t"]
        );
        assert!(has(&d, 0, "image: a.png", Hl::KiriPreviewImage));
        assert_eq!(d.targets, [(0, Target::File(dir.join("a.png"))), (3, Target::File(dir.join("b b.gif"))), (5, Target::File(dir.join("c.jpg"))), (11, Target::File(dir.join("d.txt")))]);
        assert!(d.pictures.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// File names as people paste them: with spaces (macOS's screenshots),
    /// with `%XX` for each byte (as VS Code pastes them), with a title.
    #[test]
    fn image_names() {
        let dir = tmp("image-names");
        images(&dir);
        std::fs::copy(dir.join("a.png"), dir.join("スクリーンショット 2026-11-24 14.02.31.png")).unwrap();
        let d = fmt_in(
            "![](スクリーンショット 2026-11-24 14.02.31.png)\n\n![](%E3%82%B9%E3%82%AF%E3%83%AA%E3%83%BC%E3%83%B3%E3%82%B7%E3%83%A7%E3%83%83%E3%83%88%202026-11-24%2014.02.31.png)\n\n![x](<a.png> \"t\")\n\n![](a.png \"title\")",
            Some(&dir),
        );
        assert_eq!(
            d.lines,
            [
                "image: スクリーンショット 2026-11-24 14.02.31.png (258×3)",
                "",
                "image: %E3%82%B9%E3%82%AF%E3%83%AA%E3%83%BC%E3%83%B3%E3%82%B7%E3%83%A7%E3%83%83%E3%83%88%202026-11-24%2014.02.31.png (258×3)",
                "",
                "image: a.png (258×3)  x",
                "",
                "image: a.png (258×3)"
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A picture (#34): blank lines under the image's line, which `<CR>`
    /// opens too; the source lines after it still map to their lines.
    #[test]
    fn picture_lines() {
        let dir = tmp("pictures");
        images(&dir);
        let src = "# T\n\n![a](a.png)\n\n![](c.jpg)\n\nafter";
        let lines: Vec<String> = src.lines().map(String::from).collect();
        let none = |_: &str| None;
        let png = |p: &Path| (p.extension().is_some_and(|e| e == "png")).then_some((4, 2));
        let d = format(&lines, &Ctx { width: 20, tabstop: 8, dir: Some(&dir), diagram: &none, picture: &png, drawn: &no_drawn });
        let i = d.lines.iter().position(|l| l.starts_with("image: a.png")).unwrap();
        assert_eq!(d.lines[i + 1..i + 3], ["", ""]);
        assert_eq!(d.pictures, [(i + 1, dir.join("a.png"), 4, 2)]);
        assert!((i..i + 3).all(|l| d.targets.contains(&(l, Target::File(dir.join("a.png"))))));
        assert_eq!(d.lines[d.map[4]], "image: c.jpg (9×7)");
        assert_eq!(d.lines[d.map[6]], "after");
        assert_eq!(d.map.len(), lines.len());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn put_replaces_the_middle() {
        let cases: [(&str, &str); 9] = [
            ("a\nb\nc", "a\nb\nc"),
            ("a\nb\nc", "a\nB\nc"),
            ("a\nb\nc", "a\nb\nc\nd"),
            ("a\nb\nc", "a"),
            ("a\nb\nc", "c"),
            ("a\nb\nc", "x\ny"),
            ("a\nb\nc", ""),
            ("", "a\nb"),
            ("a\nc", "a\nb\nc"),
        ];
        for (old, new) in cases {
            let mut b = Buffer::from_text(old);
            let lines: Vec<String> = new.split('\n').map(String::from).collect();
            put(&mut b, &lines);
            assert_eq!(b.text.to_string(), new, "{old:?} -> {new:?}");
        }
    }

    fn preview_text(e: &Editor) -> String {
        let id = e.preview.0[0].buf;
        e.bufs.iter().find(|b| b.id == id).unwrap().text.to_string()
    }

    #[test]
    fn opens_follows_and_closes() {
        let mut e = Editor::new();
        let src: Vec<String> = (0..60).map(|i| format!("# h{i}\n\npara {i}\nmore")).collect();
        e.bufs[0] = Buffer::from_text(&src.join("\n\n"));
        e.resize(80, 20);
        let win = e.win;
        e.feed_str(":Preview<CR>");
        assert_eq!((e.wins.len(), e.win, e.bufs.len()), (2, win, 2));
        // On the right, whatever 'splitright' says.
        let pw = e.preview.0[0].win;
        assert!(e.win_rect(pw).x > e.win_rect(win).x);
        assert!(preview_text(&e).starts_with("# h0\n\npara 0 more\n\n# h1"));
        assert_eq!(e.bufs[1].display_name(), "[preview [No Name]]");
        // Typed in the source: made again before the next frame.
        e.feed_str("ggI!<Esc>");
        refresh(&mut e);
        assert!(preview_text(&e).starts_with("!# h0\n"));
        assert!(!e.bufs[1].modified());
        // The preview's top follows the source's.
        e.feed_str("150G");
        refresh(&mut e);
        let top = e.buf().top;
        assert!(top > 0);
        let i = e.win_idx(pw);
        assert_eq!(e.wins[i].view.top, e.preview.0[0].doc.map[top]);
        assert!(e.wins[i].view.top < top, "the preview is shorter");
        // Typed in the preview: put back.
        e.feed_str("<C-w>lggdd");
        assert!(preview_text(&e).starts_with("\npara"));
        refresh(&mut e);
        assert!(preview_text(&e).starts_with("!# h0\n"));
        assert!(e.bufs[1].undo.is_empty());
        // Typed again (here, in the preview): it closes.
        e.run_ex("nmap <Space>p <Plug>(kiri-preview)");
        e.feed_str("<Space>p");
        assert_eq!((e.wins.len(), e.bufs.len(), e.win), (1, 1, win));
        assert!(e.exec_ex("Preview now").is_err());
    }

    #[test]
    fn goes_with_its_window() {
        let mut e = Editor::new();
        e.bufs[0] = Buffer::from_text("# a");
        e.resize(80, 20);
        e.feed_str(":Preview<CR><C-w>l:q<CR>");
        refresh(&mut e);
        assert!(e.preview.0.is_empty());
        assert_eq!((e.wins.len(), e.bufs.len()), (1, 1));
        // The source window closed: the preview goes too.
        e.feed_str(":Preview<CR>:q<CR>");
        refresh(&mut e);
        assert!(e.preview.0.is_empty());
        assert_eq!(e.bufs.len(), 1);
    }

    #[test]
    fn enter_opens_an_image() {
        let dir = tmp("enter");
        images(&dir);
        let out = dir.join("opened");
        std::fs::write(dir.join("opener"), format!("printf '%s' \"$1\" > '{}.tmp' && mv '{0}.tmp' '{0}'\n", out.display())).unwrap();
        let mut e = Editor::new();
        e.bufs[0] = Buffer::from_text("text\n\n![logo](a.png)");
        e.bufs[0].path = Some(dir.join("doc.md"));
        e.resize(80, 20);
        e.set.openprg = format!("sh {}", dir.join("opener").display());
        e.feed_str(":Preview<CR><C-w>lgg<CR>");
        // Not an image: `<CR>` moves down as it does.
        assert_eq!(e.buf().cursor.line, 1);
        e.feed_str("j<CR>");
        assert_eq!(e.buf().cursor.line, 2);
        let t = std::time::Instant::now();
        while !out.exists() && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&out).unwrap(), dir.join("a.png").display().to_string());
        assert_eq!(e.msg.as_ref().unwrap().0, format!("opened {}", dir.join("a.png").display()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An HTML page, an image or a PDF: 'openprg' opens the file, and no
    /// window is made.
    #[test]
    fn outside_files_open_with_openprg() {
        let dir = tmp("outside");
        let out = dir.join("opened");
        std::fs::write(dir.join("opener"), format!("printf '%s' \"$1\" > '{}.tmp' && mv '{0}.tmp' '{0}'\n", out.display())).unwrap();
        for name in ["page.html", "doc.pdf", "fig.SVG"] {
            let _ = std::fs::remove_file(&out);
            let mut e = Editor::new();
            e.bufs[0] = Buffer::from_text("x");
            e.bufs[0].path = Some(dir.join(name));
            e.resize(80, 20);
            e.set.openprg = format!("sh {}", dir.join("opener").display());
            e.feed_str("ix<Esc>:Preview<CR>");
            assert!(e.preview.0.is_empty());
            assert_eq!(e.wins.len(), 1);
            let t = std::time::Instant::now();
            while !out.exists() && t.elapsed().as_secs() < 10 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(std::fs::read_to_string(&out).unwrap(), dir.join(name).display().to_string());
            let msg = &e.msg.as_ref().unwrap().0;
            assert!(msg.starts_with(&format!("opened {}", dir.join(name).display())) && msg.contains("not written"), "{msg}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Typing in a long document: the preview is made again, whole, before
    /// each frame.
    #[test]
    fn ten_thousand_lines() {
        let mut src = String::new();
        for i in 0..1000 {
            src.push_str(&format!("## Section {i}\n\nSome *text* with `code`, a [link](u{i}) and 日本語.\n\n- item\n  - nested\n\n```rust\nlet x = {i};\n```\n"));
        }
        let mut e = Editor::new();
        e.bufs[0] = Buffer::from_text(&src);
        assert_eq!(e.buf().line_count(), 10_000);
        e.resize(120, 40);
        e.feed_str(":Preview<CR>G");
        let n = 20;
        let t = std::time::Instant::now();
        for _ in 0..n {
            e.feed_str("ix<Esc>");
            refresh(&mut e);
        }
        let each = t.elapsed() / n;
        let t = std::time::Instant::now();
        for _ in 0..n {
            e.feed_str("ix<Esc>");
        }
        eprintln!("the keys alone: {:?}", t.elapsed() / n);
        let lines: Vec<String> = src.lines().map(String::from).collect();
        let none = |_: &str| None;
        let t = std::time::Instant::now();
        let d = format(&lines, &Ctx { width: 60, tabstop: 8, dir: None, diagram: &none, picture: &no_picture, drawn: &no_drawn });
        eprintln!("preview of 10,000 lines: {each:?} per key, of which formatting {:?}", t.elapsed());
        assert_eq!(d.map.len(), 10_000);
        assert!(each < std::time::Duration::from_secs(1), "{each:?}");
        assert!(preview_text(&e).contains("\n  let x = 999;"));
    }
}

