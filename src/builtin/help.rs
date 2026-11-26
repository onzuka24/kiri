//! The help (#94): `:help [{topic}][@ja|@en]`, `CTRL-]` on a topic's name
//! in the help, and the RPC `help` (the MCP tool `kiri_help`).
//!
//! The text is Markdown in `doc/ja` and `doc/en`, the same files and topics
//! in both, put in the binary with `include_str!` (`build.rs` lists the
//! files). A topic is a heading whose code spans name it: a key as typed
//! (`gc`, `<C-w>s`; `v_`, `i_`, `c_`, `o_` before a key of Visual mode,
//! Insert mode, the command line, after an operator), an Ex command with
//! its colon and the shortest name in brackets (`:s[ubstitute]`), an
//! option in quotes (`'deepfog'`), a `<Plug>` name, a command-line argument
//! (`--listen`), an MCP tool (`kiri_fog`) or an RPC method (`rpc-edit`).
//! Nothing is made at start-up: the index of the topics is made the first
//! time the help is used.
//!
//! A help buffer is a file of one language, with no file name; it cannot be
//! changed (`guard` puts the text back, as `image::guard` does).

use std::sync::OnceLock;

use ropey::Rope;
use serde_json::{json, Value};

use crate::buffer::{Buffer, Pos};
use crate::editor::{Editor, Mode};
use crate::key::Key;
use crate::popup::{Owner, Popup};
use crate::settings::Options;

/// The help's files, `(language, file, text)`.
pub const DOCS: &[(&str, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/help_docs.rs"));

/// The languages, in the order they are tried after the ones asked for.
pub const LANGS: [&str; 2] = ["en", "ja"];

/// One heading of a help file and its section.
#[derive(Clone, Debug)]
pub struct Topic {
    /// The file, in the index's `docs`.
    pub doc: usize,
    /// The heading's line (from 0), and the line after its section.
    pub line: usize,
    pub end: usize,
    /// The heading without its `#`s.
    pub title: String,
    /// What its code spans say, as written.
    pub names: Vec<String>,
}

/// The topics of some help files.
pub struct Index<'a> {
    pub docs: &'a [(&'a str, &'a str, &'a str)],
    pub topics: Vec<Topic>,
}

/// What a name means, so that the ways to write it match: an Ex command
/// with its shortest abbreviation, an option's whole name, keys in one
/// notation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Name {
    Ex(String, usize),
    Opt(String),
    Plug(String),
    /// `--listen`, `kiri_fog`, `rpc-edit`.
    Other(String),
    Key(String),
}

/// The code spans of a line of Markdown: their text and where they are (in
/// chars, the backticks included).
pub fn code_spans(line: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let c: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] != '`' {
            i += 1;
            continue;
        }
        let n = c[i..].iter().take_while(|&&x| x == '`').count();
        let mut j = i + n;
        let mut end = None;
        while j < c.len() {
            if c[j] == '`' {
                let m = c[j..].iter().take_while(|&&x| x == '`').count();
                if m == n {
                    end = Some(j);
                    break;
                }
                j += m;
            } else {
                j += 1;
            }
        }
        let Some(e) = end else {
            i += n;
            continue;
        };
        let s: String = c[i + n..e].iter().collect();
        // One blank on each side lets a span start or end with a backtick.
        let s = if s.len() > 2 && s.starts_with(' ') && s.ends_with(' ') && s.trim() != "" { s[1..s.len() - 1].to_string() } else { s };
        out.push((s, i..e + n));
        i = e + n;
    }
    out
}

/// `CTRL-W` as Vim's help writes it (`CTRL-W_s`, `i_CTRL-R`) becomes
/// `<C-w>s`.
fn ctrl_style(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("CTRL-") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 5..];
        let Some(c) = after.chars().next() else {
            out.push_str("CTRL-");
            rest = after;
            break;
        };
        out.push_str(&format!("<C-{}>", c.to_ascii_lowercase()));
        rest = &after[c.len_utf8()..];
        rest = rest.strip_prefix('_').unwrap_or(rest);
    }
    out.push_str(rest);
    out
}

/// Keys in one notation: `<C-W>` and `<c-w>` are `<C-w>`, `<Enter>` is
/// `<CR>`, a blank is `<Space>`.
pub fn key_notation(keys: &[Key]) -> String {
    keys.iter().map(|&k| if k == Key::Char(' ') { "<Space>".to_string() } else { k.to_notation() }).collect()
}

pub fn name_of(s: &str) -> Name {
    let s = if s.trim().is_empty() { s } else { s.trim() };
    if let Some(cmd) = s.strip_prefix(':').filter(|c| !c.is_empty()) {
        let cmd = cmd.strip_suffix('!').filter(|c| !c.is_empty()).unwrap_or(cmd);
        return match cmd.split_once('[') {
            Some((short, rest)) => Name::Ex(format!("{short}{}", rest.trim_end_matches(']')), short.len()),
            None => Name::Ex(cmd.to_string(), cmd.len()),
        };
    }
    if s.len() > 2 && s.starts_with('\'') && s.ends_with('\'') {
        return Name::Opt(s[1..s.len() - 1].to_string());
    }
    if s.starts_with("<Plug>(") {
        return Name::Plug(s.to_string());
    }
    if (s.starts_with("--") && s.len() > 2) || s.starts_with("kiri_") || s.starts_with("rpc-") {
        return Name::Other(s.to_string());
    }
    Name::Key(key_notation(&Key::parse_seq(&ctrl_style(s))))
}

/// A line with its code spans as their text.
/// The whole name of option `o` (`'ts'` is `'tabstop'`), or None when
/// `:set` does not take it. 'fileformat' is the buffer's `crlf`, set in
/// `ex.rs` rather than through `Settings::opt`.
pub fn option_name(o: &str) -> Option<String> {
    if matches!(o, "fileformat" | "ff") {
        return Some("fileformat".into());
    }
    crate::settings::Settings::default().opt(o).map(|(full, _)| full.to_string())
}

fn plain(line: &str) -> String {
    let c: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    for (s, r) in code_spans(line) {
        out.extend(&c[i..r.start]);
        out.push_str(&s);
        i = r.end;
    }
    out.extend(&c[i..]);
    out
}

/// A name with its `{…}` (one key of any kind) left out: `f{char}` is
/// also `f`.
fn bare(s: &str) -> String {
    let re = placeholder();
    re.replace_all(s, "").into_owned()
}

fn placeholder() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"\{[a-z-]+\}").expect("valid"))
}

/// Whether name `q` (as asked) is name `t` (as a topic gives it).
fn same(q: &Name, t: &Name) -> bool {
    match (q, t) {
        (Name::Ex(q, _), Name::Ex(t, min)) => q.len() >= *min && t.starts_with(q.as_str()),
        (Name::Key(q), Name::Key(t)) => q == t || (t.contains('{') && *q == bare(t)),
        _ => q == t,
    }
}

impl<'a> Index<'a> {
    pub fn new(docs: &'a [(&'a str, &'a str, &'a str)]) -> Index<'a> {
        let mut topics = Vec::new();
        for (d, (_, _, text)) in docs.iter().enumerate() {
            let lines: Vec<&str> = text.lines().collect();
            let mut heads = Vec::new();
            let mut fence = false;
            for (l, line) in lines.iter().enumerate() {
                if line.trim_start().starts_with("```") {
                    fence = !fence;
                    continue;
                }
                let level = line.chars().take_while(|&c| c == '#').count();
                if fence || level == 0 || level > 6 || !line[level..].starts_with(' ') {
                    continue;
                }
                heads.push((l, level, line[level..].trim().to_string()));
            }
            for (k, (l, level, title)) in heads.iter().enumerate() {
                let end = heads[k + 1..].iter().find(|h| h.1 <= *level).map_or(lines.len(), |h| h.0);
                let names = code_spans(title).into_iter().map(|(s, _)| s).collect();
                topics.push(Topic { doc: d, line: *l, end, title: plain(title), names });
            }
        }
        Index { docs, topics }
    }

    /// The topics for `query`, in the first of `langs` that has any: the
    /// one whose name it is; else those whose names start with it; else
    /// those whose names or titles have it.
    pub fn find(&self, query: &str, langs: &[&str]) -> Vec<usize> {
        let mut q = name_of(query);
        // An option's short name is the option (`'ts'`).
        if let Name::Opt(o) = &q {
            if let Some(full) = option_name(o) {
                q = Name::Opt(full);
            }
        }
        let lower = query.to_lowercase();
        for lang in langs {
            let here: Vec<usize> = (0..self.topics.len()).filter(|&t| self.docs[self.topics[t].doc].0 == *lang).collect();
            // The best of several: the topic it is the first name of, then
            // the page of the feature (`fog.md` for `:Fog`) before the
            // contents, and both before the lists of keys, Ex commands and
            // options (which have every name, some only to point to a page).
            let rank = |doc: usize| match self.docs[doc].1 {
                "keys.md" | "ex.md" | "options.md" => 2,
                "index.md" => 1,
                _ => 0,
            };
            let exact = here.iter().filter_map(|&t| self.topics[t].names.iter().position(|n| same(&q, &name_of(n))).map(|p| (p, rank(self.topics[t].doc), t))).min();
            if let Some((_, _, t)) = exact {
                return vec![t];
            }
            let prefix: Vec<usize> = here.iter().copied().filter(|&t| self.topics[t].names.iter().any(|n| n.starts_with(query))).collect();
            if !prefix.is_empty() {
                return prefix;
            }
            let within: Vec<usize> =
                here.iter().copied().filter(|&t| self.topics[t].title.to_lowercase().contains(&lower) || self.topics[t].names.iter().any(|n| n.to_lowercase().contains(&lower))).collect();
            if !within.is_empty() {
                return within;
            }
        }
        Vec::new()
    }

    /// The text of topic `t`: its heading and its section.
    pub fn text(&self, t: usize) -> String {
        let tp = &self.topics[t];
        self.docs[tp.doc].2.lines().skip(tp.line).take(tp.end - tp.line).collect::<Vec<_>>().join("\n").trim_end().to_string()
    }

    /// The contents (`index.md`) in the first of `langs` that has it.
    pub fn contents(&self, langs: &[&str]) -> Option<usize> {
        langs.iter().find_map(|l| self.docs.iter().position(|d| d.0 == *l && d.1 == "index.md"))
    }
}

/// The index of the help in the binary, made when it is first used.
pub fn index() -> &'static Index<'static> {
    static INDEX: OnceLock<Index<'static>> = OnceLock::new();
    INDEX.get_or_init(|| Index::new(DOCS))
}

/// The languages to try: `first` (a list like 'helplang', `ja,en`), then
/// the others.
pub fn langs(first: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for l in first.split(',').filter_map(|l| LANGS.iter().copied().find(|&k| k == l.trim())).chain(LANGS) {
        if !out.contains(&l) {
            out.push(l);
        }
    }
    out
}

/// A topic and the languages for it: `gc@en` asks for English first.
fn split_lang<'q>(arg: &'q str, langs_first: &str) -> (&'q str, Vec<&'static str>) {
    let arg = arg.trim();
    match arg.rsplit_once('@') {
        Some((t, l)) if l.len() == 2 && l.chars().all(|c| c.is_ascii_lowercase()) => (t, langs(&format!("{l},{langs_first}"))),
        _ => (arg, langs(langs_first)),
    }
}

/// The help buffers: `Buffer::id`, the file, and the version its text is
/// at (any other is a change to put back).
#[derive(Default)]
pub struct Help {
    bufs: Vec<(usize, usize, u64)>,
}

/// The file shown in buffer `id`, if it is a help buffer.
fn doc_of(ed: &Editor, id: usize) -> Option<usize> {
    ed.help.bufs.iter().find(|b| b.0 == id).map(|b| b.1)
}

/// `:help [{topic}][@{lang}]`.
pub fn ex(ed: &mut Editor, arg: &str) -> Result<(), String> {
    let (topic, langs) = split_lang(arg, &ed.set.helplang);
    let idx = index();
    if topic.is_empty() {
        let d = idx.contents(&langs).ok_or("the help is not in this build of kiri")?;
        return open(ed, d, 0);
    }
    go(ed, topic, &langs)
}

/// Open the topic for `topic`, or a list to choose from when several are.
fn go(ed: &mut Editor, topic: &str, langs: &[&str]) -> Result<(), String> {
    let idx = index();
    let hits = idx.find(topic, langs);
    match hits[..] {
        [] => Err(format!("E149: Sorry, no help for {topic}")),
        [t] => open_topic(ed, t),
        _ => {
            let items = hits.iter().map(|&t| format!("{}  ({})", idx.topics[t].title, idx.docs[idx.topics[t].doc].1)).collect();
            ed.open_popup(Popup::new(&format!("help: {topic}"), Owner::Help(hits), items));
            Ok(())
        }
    }
}

/// Open topic `t` of the help's index.
pub fn open_topic(ed: &mut Editor, t: usize) -> Result<(), String> {
    let tp = &index().topics[t];
    open(ed, tp.doc, tp.line)
}

/// The help buffer of file `doc`, made if there is none.
fn buffer(ed: &mut Editor, doc: usize) -> usize {
    ed.help.bufs.retain(|h| ed.bufs.iter().any(|b| b.id == h.0));
    if let Some(i) = ed.help.bufs.iter().find(|h| h.1 == doc).and_then(|h| ed.bufs.iter().position(|b| b.id == h.0)) {
        return i;
    }
    let (lang, file, _) = DOCS[doc];
    let mut b = ed.empty_buffer();
    b.scratch_name = Some(format!("[help {lang}/{file}]"));
    b.set_filetype("markdown");
    put_back(&mut b, doc);
    ed.help.bufs.push((b.id, doc, b.version));
    ed.bufs.push(b);
    ed.bufs.len() - 1
}

/// Buffer `b` gets the text of file `doc` again, with nothing to undo,
/// to write, or for the deep fog.
fn put_back(b: &mut Buffer, doc: usize) {
    if b.text != DOCS[doc].2.trim_end_matches('\n') {
        b.set_rope(Rope::from_str(DOCS[doc].2.trim_end_matches('\n')));
    }
    b.empty = false;
    b.fog.clear();
    #[cfg(feature = "brainfog")]
    {
        b.changelist = Default::default();
    }
    b.undo = Default::default();
    b.mark_saved();
    if b.fog_base.is_some() {
        b.fog_base = Some((b.text.clone(), false));
    }
}

/// Show file `doc` at `line` (from 0), the line at the top: in this window
/// if it shows the help, else in another that does, else in a new one
/// above this one.
fn open(ed: &mut Editor, doc: usize, line: usize) -> Result<(), String> {
    let bi = buffer(ed, doc);
    let mut fresh = false;
    if doc_of(ed, ed.buf().id).is_none() {
        let other = ed.wins.iter().map(|w| w.id).find(|&id| id != ed.win && doc_of(ed, ed.bufs[ed.win_state(id).0].id).is_some());
        match other {
            Some(id) => ed.goto_win(id),
            None => {
                let below = std::mem::replace(&mut ed.set.splitbelow, false);
                let res = ed.split_window(false, Some(bi), None);
                ed.set.splitbelow = below;
                res?;
                fresh = true;
            }
        }
    }
    if ed.cur != bi {
        ed.switch_buffer(bi);
    } else if !fresh {
        ed.set_pcmark();
    }
    let b = ed.bufm();
    let line = line.min(b.last_line());
    b.cursor = Pos::new(line, 0);
    b.top = line;
    Ok(())
}

/// `<Plug>(kiri-help-follow)` (`CTRL-]`): in the help, the topic named by
/// the code span (or the word) under the cursor, in the same language
/// first. Elsewhere it fails, as `CTRL-]` without tags does.
pub fn follow(ed: &mut Editor) {
    let Some(doc) = doc_of(ed, ed.buf().id) else {
        // Outside the help, with the language servers: the definition, as
        // Neovim's `CTRL-]` with a server (#143).
        #[cfg(feature = "lsp")]
        if ed.set.lsp {
            if let Err(e) = crate::builtin::lsp::definition(ed) {
                ed.error(e);
            }
            return;
        }
        ed.beeped = true;
        return;
    };
    let b = ed.buf();
    let line = b.line_string(b.cursor.line);
    let col = b.cursor.col;
    let span = code_spans(&line).into_iter().find(|(_, r)| r.contains(&col)).map(|(s, _)| s);
    let word = || {
        let c: Vec<char> = line.chars().collect();
        if c.get(col).is_none_or(|c| c.is_whitespace()) {
            return None;
        }
        let s = c[..col].iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1);
        let e = c[col..].iter().position(|c| c.is_whitespace()).map_or(c.len(), |i| col + i);
        let w: String = c[s..e].iter().collect();
        Some(w.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | '(' | ')' | '「' | '」' | '、' | '。')).to_string()).filter(|w| !w.is_empty())
    };
    let Some(name) = span.or_else(word) else {
        ed.beeped = true;
        return;
    };
    let langs = langs(DOCS[doc].0);
    // A span that is a `:help` command runs it.
    let cmd = [":help ", ":h "].iter().find_map(|p| name.strip_prefix(p));
    let res = match cmd {
        Some(arg) => ex(ed, arg),
        None => go(ed, &name, &langs),
    };
    if let Err(e) = res {
        ed.error(e);
    }
}

/// The error for an agent's edit of buffer `b`, if it is the help.
pub fn read_only(ed: &Editor, b: &Buffer) -> Option<String> {
    doc_of(ed, b.id).map(|d| format!("{} is the help: it cannot be changed", DOCS[d].1))
}

/// After a command: a help buffer it changed gets its text back, and
/// Insert mode in one ends. Not inside `:normal` or `:g`.
pub fn guard(ed: &mut Editor) {
    if ed.help.bufs.is_empty() || ed.undo_suspend > 0 {
        return;
    }
    let mut refused = None;
    if doc_of(ed, ed.buf().id).is_some() && matches!(ed.mode, Mode::Insert | Mode::Replace) {
        ed.finish_insert();
        refused = read_only(ed, ed.buf());
    }
    let mut seen = std::mem::take(&mut ed.help.bufs);
    for h in &mut seen {
        let Some(b) = ed.bufs.iter_mut().find(|b| b.id == h.0) else { continue };
        if b.version != h.2 {
            if b.text != DOCS[h.1].2.trim_end_matches('\n') {
                refused = Some(format!("{} is the help: it cannot be changed", DOCS[h.1].1));
            }
            put_back(b, h.1);
            h.2 = b.version;
        }
    }
    ed.help.bufs = seen;
    if let Some(e) = refused {
        ed.error(e);
        ed.clamp_cursor();
    }
}

/// The RPC `help` (`kiri_help`): `{"topic": "gc", "lang": "en"}` gives the
/// topic's Markdown; several matches give their names; no topic gives the
/// contents. English unless `lang` says otherwise: the paths of agents do
/// not read the user's 'helplang' (#52).
pub fn rpc(p: &Value) -> Result<Value, String> {
    let lang = p.get("lang").and_then(Value::as_str).unwrap_or("en");
    if !LANGS.contains(&lang) {
        return Err(format!("help: no language {lang} (there are {})", LANGS.join(", ")));
    }
    let idx = index();
    let topic = p.get("topic").and_then(Value::as_str).unwrap_or("").trim();
    let (topic, langs) = split_lang(topic, lang);
    if topic.is_empty() {
        let d = idx.contents(&langs).ok_or("the help is empty")?;
        return Ok(json!({"lang": idx.docs[d].0, "file": idx.docs[d].1, "text": idx.docs[d].2}));
    }
    match idx.find(topic, &langs)[..] {
        [] => Err(format!("no help for {topic}")),
        [t] => {
            let tp = &idx.topics[t];
            Ok(json!({"lang": idx.docs[tp.doc].0, "file": idx.docs[tp.doc].1, "names": tp.names, "text": idx.text(t)}))
        }
        ref hits => Ok(json!({"matches": hits.iter().map(|&t| {
            let tp = &idx.topics[t];
            json!({"names": tp.names, "title": tp.title, "file": idx.docs[tp.doc].1})
        }).collect::<Vec<_>>()})),
    }
}

#[cfg(test)]
#[path = "help_tests.rs"]
mod tests;
