//! The tests of `builtin::help` (#94), apart for their length. The last
//! ones keep the help complete: every key, Ex command, option and `<Plug>`
//! name kiri takes has a topic in both languages, every topic names
//! something kiri takes, and the lists they read (`parser::KEYS`,
//! `ex::COMMANDS`) are what the code takes.

use std::collections::BTreeSet;

use super::*;
use crate::parser::{parse_normal, parse_visual, waits_for, Act, Parsed, Target, VAct, Wait};

const TEST_DOCS: &[(&str, &str, &str)] = &[
    ("en", "index.md", "# Help\n\n## Using it\n\n### `:h[elp]`\n\nOpens the help.\n\n### `'helplang'`\n\nThe languages.\n"),
    ("en", "keys.md", "# Keys\n\n```\n## `x` not a heading\n```\n\n## Moving\n\n### `f{char}` `F{char}`\n\nTo a character.\n\n### `<C-w>s` `<C-w>S`\n\nSplit.\n\n### `` `{mark} ``\n\nTo a mark.\n\n## Fog of keys\n"),
    ("ja", "keys.md", "# キー\n\n### `f{char}`\n\n文字へ。\n"),
];

#[test]
fn spans() {
    let s = |l: &str| code_spans(l).into_iter().map(|(s, r)| format!("{s}@{}-{}", r.start, r.end)).collect::<Vec<_>>();
    assert_eq!(s("### `gc` `<C-w>s` and `:s[ubstitute]`"), ["gc@4-8", "<C-w>s@9-17", ":s[ubstitute]@22-37"]);
    assert_eq!(s("`` `{mark} `` x"), ["`{mark}@0-13"]);
    assert_eq!(s("no `end"), Vec::<String>::new());
}

#[test]
fn names() {
    assert_eq!(name_of(":s[ubstitute]"), Name::Ex("substitute".into(), 1));
    assert_eq!(name_of(":e[dit]!"), Name::Ex("edit".into(), 1));
    assert_eq!(name_of(":Git"), Name::Ex("Git".into(), 3));
    assert_eq!(name_of("'deepfog'"), Name::Opt("deepfog".into()));
    assert_eq!(name_of("<Plug>(kiri-comment)"), Name::Plug("<Plug>(kiri-comment)".into()));
    assert_eq!(name_of("--listen"), Name::Other("--listen".into()));
    assert_eq!(name_of("<C-W>s"), name_of("CTRL-W_s"));
    assert_eq!(name_of("i_CTRL-R"), Name::Key("i_<C-r>".into()));
    assert_eq!(name_of("<Enter>"), Name::Key("<CR>".into()));
    assert_eq!(name_of(" "), name_of("<Space>"));
    // As asked, as given.
    assert!(same(&name_of(":s"), &name_of(":s[ubstitute]")));
    assert!(same(&name_of(":subst"), &name_of(":s[ubstitute]")));
    assert!(!same(&name_of(":sx"), &name_of(":s[ubstitute]")));
    assert!(!same(&name_of(":t"), &name_of(":tabnew")));
    assert!(same(&name_of("f"), &name_of("f{char}")));
    assert!(!same(&name_of("F"), &name_of("f{char}")));
}

#[test]
fn find() {
    let idx = Index::new(TEST_DOCS);
    let title = |t: &[usize]| t.iter().map(|&t| idx.topics[t].title.clone()).collect::<Vec<_>>();
    let en = langs("en,ja");
    assert_eq!(title(&idx.find(":h", &en)), [":h[elp]"]);
    assert_eq!(title(&idx.find(":help", &en)), [":h[elp]"]);
    assert_eq!(title(&idx.find("f", &en)), ["f{char} F{char}"]);
    assert_eq!(title(&idx.find("F{char}", &en)), ["f{char} F{char}"]);
    assert_eq!(title(&idx.find("CTRL-W_S", &en)), ["<C-w>s <C-w>S"]);
    assert_eq!(title(&idx.find("`a", &en)), Vec::<String>::new());
    assert_eq!(title(&idx.find("`", &en)), ["`{mark}"]);
    // An option by its short name; no heading inside a code block.
    assert!(idx.find("x", &en).is_empty());
    // Not a name: names that start with it, then titles that have it.
    assert_eq!(title(&idx.find("<C-w>", &en)), ["<C-w>s <C-w>S"]);
    assert_eq!(title(&idx.find("FOG", &en)), ["Fog of keys"]);
    // The language asked for first, and the other when it has no topic.
    assert_eq!(idx.docs[idx.topics[idx.find("f", &langs("ja"))[0]].doc].0, "ja");
    assert_eq!(idx.docs[idx.topics[idx.find(":h", &langs("ja"))[0]].doc].0, "en");
    assert_eq!(idx.text(idx.find(":h", &en)[0]), "### `:h[elp]`\n\nOpens the help.");
    // A section runs to the next heading of its level or above.
    assert_eq!(idx.text(idx.find("Moving", &en)[0]).lines().count(), 13);
    assert_eq!(split_lang("gc@ja", "en,ja"), ("gc", vec!["ja", "en"]));
    assert_eq!(split_lang(" @en ", "ja,en"), ("", vec!["en", "ja"]));
    assert_eq!(split_lang("a@b", "ja"), ("a@b", vec!["ja", "en"]));
    // A name on the feature's page and in a list: the feature's page.
    let real = index();
    for lang in ["en", "ja"] {
        for (q, page) in [(":Fog", "fog.md"), (":Gaslight", "fog.md"), ("'deepfog'", "fog.md"), (":Git", "builtins.md"), (":Preview", "builtins.md"), ("'imeauto'", "builtins.md"), (":s", "ex.md"), ("'ts'", "options.md")] {
            let t = real.find(q, &langs(lang));
            assert_eq!(t.len(), 1, "{q}");
            assert_eq!(real.docs[real.topics[t[0]].doc].1, page, "{q} {lang}");
        }
    }
}

fn editor() -> Editor {
    let mut e = Editor::new();
    e.exec_ex("set helplang=en,ja").unwrap();
    e
}

fn help_name(e: &Editor) -> String {
    e.buf().scratch_name.clone().unwrap_or_default()
}

/// `:help` opens the contents above, in a help window used again, which
/// cannot be changed; `:q` closes it.
#[test]
fn window() {
    let mut e = editor();
    e.feed_str("ione<Esc>");
    e.feed_str(":help<CR>");
    assert_eq!(e.wins.len(), 2);
    assert_eq!(help_name(&e), "[help en/index.md]");
    assert_eq!(e.buf().opt.filetype, "markdown");
    // Above the window it was opened from.
    let rects = e.rects();
    let r = |id| rects.iter().find(|r| r.0 == id).unwrap().1;
    let other = e.wins.iter().map(|w| w.id).find(|&id| id != e.win).unwrap();
    assert!(r(e.win).y < r(other).y);
    let text = e.buf().text.to_string();
    // It cannot be changed.
    e.feed_str("xdd");
    assert_eq!(e.buf().text.to_string(), text);
    assert!(e.msg.as_ref().is_some_and(|m| m.1 && m.0.contains("cannot be changed")), "{:?}", e.msg);
    e.feed_str("ihello<Esc>");
    assert_eq!(e.buf().text.to_string(), text);
    assert!(!e.buf().modified());
    // `@ja`, from the other window: the same help window.
    e.feed_str("<C-w>j:help @ja<CR>");
    assert_eq!((e.wins.len(), help_name(&e)), (2, "[help ja/index.md]".to_string()));
    e.feed_str(":help 'helplang'<CR>");
    assert!(e.buf().line_string(e.buf().cursor.line).contains("'helplang'"));
    assert_eq!(e.exec_ex("help no-such-topic-anywhere"), Err("E149: Sorry, no help for no-such-topic-anywhere".into()));
    e.feed_str(":q<CR>");
    assert_eq!(e.wins.len(), 1);
    assert_eq!(e.buf().text.to_string(), "one");
}

/// `CTRL-]` on a code span opens its topic; `CTRL-O` comes back.
#[test]
fn follow_and_back() {
    let mut e = editor();
    e.feed_str(":help<CR>");
    let at = |e: &Editor, s: &str| {
        let l = (0..e.buf().line_count()).find(|&l| e.buf().line_string(l).contains(s)).unwrap();
        let line = e.buf().line_string(l);
        Pos::new(l, line[..line.find(s).unwrap()].chars().count() + 1)
    };
    // `:help {topic}` in a span is the command.
    let first = at(&e, "`:help @ja`");
    e.bufm().cursor = first;
    e.feed_str("<C-]>");
    assert_eq!(help_name(&e), "[help ja/index.md]");
    e.feed_str("<C-o>");
    assert_eq!(help_name(&e), "[help en/index.md]");
    assert_eq!(e.buf().cursor, first);
    // A topic's name.
    e.bufm().cursor = at(&e, "<Plug>(kiri-help-follow)");
    e.feed_str("<C-]>");
    assert!(!e.beeped);
    let here = e.buf().line_string(e.buf().cursor.line);
    assert!(here.starts_with('#') && here.contains("kiri-help-follow"), "{here}");
    // Outside the help it fails.
    e.feed_str(":q<CR><C-]>");
    assert!(e.beeped);
}

/// Several topics: a list to choose from.
#[test]
fn several() {
    let mut e = editor();
    e.feed_str(":help Writing the help<CR>");
    // One topic has it in its title: opened.
    assert!(e.popup.is_none());
    assert!(e.buf().line_string(e.buf().cursor.line).contains("Writing"));
    e.feed_str(":q<CR>:help help<CR>");
    let p = e.popup.as_ref().expect("a list");
    assert!(p.items.len() > 1, "{:?}", p.items);
    e.feed_str("<CR>");
    assert!(e.popup.is_none());
    assert!(help_name(&e).starts_with("[help en/"));
}

#[test]
fn rpc_help() {
    let r = rpc(&json!({})).unwrap();
    assert_eq!((r["lang"].as_str(), r["file"].as_str()), (Some("en"), Some("index.md")));
    let r = rpc(&json!({"topic": "'hlg'"})).unwrap();
    assert!(r["text"].as_str().unwrap().contains("helplang"), "{r}");
    assert_eq!(r["lang"], "en");
    let r = rpc(&json!({"topic": "'helplang'", "lang": "ja"})).unwrap();
    assert_eq!(r["lang"], "ja");
    let r = rpc(&json!({"topic": "'helplang'@ja"})).unwrap();
    assert_eq!(r["lang"], "ja");
    assert!(rpc(&json!({"topic": "help"})).unwrap()["matches"].as_array().unwrap().len() > 1);
    assert!(rpc(&json!({"topic": "no-such-topic-anywhere"})).is_err());
    assert!(rpc(&json!({"lang": "fr"})).is_err());
    // Through the RPC of the editor; the help cannot be changed there.
    let mut e = editor();
    let call = |e: &mut Editor, m: &str, p: Value| -> Value {
        let out = crate::rpc::handle_line(e, &json!({"id": 1, "method": m, "params": p}).to_string()).unwrap();
        serde_json::from_str(&out).unwrap()
    };
    let r = call(&mut e, "help", json!({"topic": ":help"}));
    assert!(r["result"]["text"].as_str().is_some_and(|t| t.contains(":h")), "{r}");
    e.exec_ex("help").unwrap();
    let r = call(&mut e, "edit", json!({"start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 1}, "text": "x"}));
    assert!(r["error"]["message"].as_str().is_some_and(|m| m.contains("cannot be changed")), "{r}");
}

// ---- the help is complete -------------------------------------------------

/// The `.rs` files under `dir`.
fn sources(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push((p.display().to_string(), std::fs::read_to_string(&p).unwrap()));
        }
    }
}

fn all_sources() -> Vec<(String, String)> {
    let mut v = Vec::new();
    sources(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut v);
    v
}

/// Every option `:set` takes, by its whole name: the arms of the `opt`s.
fn options() -> BTreeSet<String> {
    let re = regex::Regex::new(r#"=> \("([a-z]+)", Opt::"#).unwrap();
    let mut v: BTreeSet<String> = all_sources().iter().flat_map(|(_, s)| re.captures_iter(s).map(|c| c[1].to_string()).collect::<Vec<_>>()).collect();
    // Set in ex.rs (the buffer's line ends), not through an `opt`.
    v.insert("fileformat".into());
    v
}

fn source(file: &str) -> String {
    std::fs::read_to_string(format!("{}/src/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The default mappings, `(modes, lhs)`, of every build: read from
/// `map.rs`, as the features a build left out are not in its table.
fn defaults() -> Vec<(String, String)> {
    let re = regex::Regex::new(r#"\("([nxoic]+)", "([^"]+)", ""#).unwrap();
    re.captures_iter(&source("map.rs")).map(|c| (c[1].to_string(), c[2].to_string())).collect()
}

/// The `<Plug>` names of every build, from `key.rs`.
fn plug_names() -> Vec<String> {
    let re = regex::Regex::new(r#"\(Builtin::\w+, "(kiri-[a-z-]+)"\)"#).unwrap();
    re.captures_iter(&source("key.rs")).map(|c| format!("<Plug>({})", &c[1])).collect()
}

/// The names of the keys kiri takes: `parser::KEYS` and the default
/// mappings (`v_gc` for Visual mode).
fn key_names() -> Vec<String> {
    let mut v: Vec<String> = crate::parser::KEYS.iter().map(|k| k.to_string()).collect();
    for (modes, lhs) in defaults() {
        for m in modes.chars() {
            let pre = match m {
                'n' => "",
                'x' => "v_",
                'o' => "o_",
                'i' => "i_",
                _ => "c_",
            };
            v.push(format!("{pre}{lhs}"));
        }
    }
    v
}

/// Everything that needs a topic, as the help writes it.
fn wanted() -> Vec<String> {
    let mut v = key_names();
    v.extend(crate::ex::COMMANDS.iter().map(|c| format!(":{c}")));
    v.extend(options().into_iter().map(|o| format!("'{o}'")));
    v.extend(plug_names());
    v
}

/// The names of the topics of `lang`, with their files.
fn topic_names(idx: &Index, lang: &str) -> Vec<(Name, String, &'static str)> {
    let mut v = Vec::new();
    for t in &idx.topics {
        let (l, file, _) = DOCS[t.doc];
        if l == lang {
            v.extend(t.names.iter().map(|n| (name_of(n), n.clone(), file)));
        }
    }
    v
}

#[test]
fn every_key_command_option_and_plug_name_has_a_topic() {
    let idx = index();
    let mut missing = Vec::new();
    for lang in LANGS {
        let have: Vec<Name> = topic_names(idx, lang).into_iter().map(|n| n.0).collect();
        let lacking: Vec<String> = wanted().into_iter().filter(|w| !have.contains(&name_of(w))).collect();
        if !lacking.is_empty() {
            missing.push(format!("{lang} ({}): {}", lacking.len(), lacking.join("  ")));
        }
    }
    assert!(missing.is_empty(), "no topic in doc/<lang>/*.md for:\n{}", missing.join("\n"));
}

#[test]
fn every_topic_names_something_kiri_takes() {
    let wanted: Vec<Name> = wanted().iter().map(|w| name_of(w)).collect();
    let main = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs")).unwrap();
    let bridge = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/plugin/kiri_mcp.py")).unwrap();
    let rpc = ["rpc.rs", "server.rs"].map(source).concat();
    let mut bad = BTreeSet::new();
    for lang in LANGS {
        for (n, written, file) in topic_names(index(), lang) {
            let ok = match &n {
                Name::Opt(o) => option_name(o).is_some(),
                Name::Other(o) if o.starts_with("--") => main.contains(&format!("\"{o}\"")),
                Name::Other(o) if o.starts_with("kiri_") => bridge.contains(&format!("\"{o}\"")),
                Name::Other(o) => {
                    let m = o.trim_start_matches("rpc-");
                    [format!("\"{m}\" =>"), format!("\"{m}\" |"), format!("| \"{m}\"")].iter().any(|p| rpc.contains(p.as_str()))
                }
                _ => wanted.contains(&n),
            };
            if !ok {
                bad.insert(format!("{lang}/{file}: `{written}`"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "these headings name nothing kiri takes (a key, an Ex command as `:s[ubstitute]`, an option, a <Plug> name, \
         --argument, kiri_tool or rpc-method; give other headings no code spans):\n{}",
        bad.into_iter().collect::<Vec<_>>().join("\n")
    );
}

/// The two languages have the same files and the same topics.
#[test]
fn both_languages_alike() {
    let idx = index();
    let files = |l: &str| DOCS.iter().filter(|d| d.0 == l).map(|d| d.1).collect::<BTreeSet<_>>();
    assert_eq!(files("en"), files("ja"), "doc/en and doc/ja must have the same files");
    let mut diff = Vec::new();
    for f in files("en") {
        let of = |l: &str| topic_names(idx, l).into_iter().filter(|n| n.2 == f).map(|n| n.1).collect::<BTreeSet<_>>();
        let (en, ja) = (of("en"), of("ja"));
        for n in en.difference(&ja) {
            diff.push(format!("{f}: `{n}` only in en"));
        }
        for n in ja.difference(&en) {
            diff.push(format!("{f}: `{n}` only in ja"));
        }
    }
    assert!(diff.is_empty(), "the languages differ:\n{}", diff.join("\n"));
}

// ---- the lists are what kiri takes ----------------------------------------

/// A key list entry: its keys, `None` for a `{…}` (any one key).
fn pattern(entry: &str) -> Vec<Option<Key>> {
    let keys = Key::parse_seq(entry);
    let mut out = Vec::new();
    let mut i = 0;
    while i < keys.len() {
        if keys[i] == Key::Char('{') {
            if let Some(n) = keys[i + 1..].iter().position(|k| *k == Key::Char('}')) {
                if n > 0 && keys[i + 1..i + 1 + n].iter().all(|k| matches!(k, Key::Char(c) if c.is_ascii_lowercase() || *c == '-')) {
                    out.push(None);
                    i += n + 2;
                    continue;
                }
            }
        }
        out.push(Some(keys[i]));
        i += 1;
    }
    out
}

fn sample(p: &[Option<Key>]) -> Vec<Key> {
    p.iter().map(|k| k.unwrap_or(Key::Char('a'))).collect()
}

/// Which list entry `seq` is, with prefix `pre` (`""`, `"v_"`).
fn listed(pre: &str, seq: &[Key]) -> bool {
    let moded = |e: &&str| e.len() > 2 && ["v_", "i_", "c_", "o_"].iter().any(|p| e.starts_with(p));
    crate::parser::KEYS.iter().filter(|e| !pre.is_empty() || !moded(e)).filter_map(|e| e.strip_prefix(pre)).any(|e| {
        let p = pattern(e);
        p.len() == seq.len() && p.iter().zip(seq).all(|(p, k)| p.is_none_or(|p| p == *k))
    })
}

fn alphabet() -> Vec<Key> {
    use Key::*;
    let mut a: Vec<Key> = (' '..='~').map(Char).collect();
    a.extend(('a'..='z').chain([']', '^', '\\', '_']).map(Ctrl));
    a.extend([Esc, Enter, Backspace, Delete, Tab, BackTab, Up, Down, Left, Right, Home, End, PageUp, PageDown]);
    a
}

/// The characters `CTRL-W` takes: the patterns of `wincmd`'s arms.
fn window_chars() -> BTreeSet<char> {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/window.rs")).unwrap();
    let start = src.find("pub fn wincmd").unwrap();
    let body = &src[start..start + src[start..].find("\n    }\n").unwrap()];
    let re = regex::Regex::new(r"'(.)'").unwrap();
    body.lines().filter_map(|l| l.split_once("=>")).flat_map(|(pat, _)| re.captures_iter(pat).map(|c| c[1].chars().next().unwrap()).collect::<Vec<_>>()).collect()
}

/// All proper starts of `seq` wait for more.
fn exact_normal(seq: &[Key]) -> bool {
    (1..seq.len()).all(|n| parse_normal(&seq[..n]) == Parsed::Incomplete)
}

fn is_object(seq: &[Key]) -> bool {
    let mut d = vec![Key::Char('d')];
    d.extend_from_slice(seq);
    exact_normal(&d) && matches!(parse_normal(&d), Parsed::Done(crate::parser::Cmd { act: Act::Op { target: Target::Object(..), .. }, .. }))
}

/// The state Insert mode or the command line is in after `start`, `keys`
/// and a `Z`: a key is taken when it changes what that gives.
fn after(start: &str, keys: &[Key]) -> String {
    let mut e = Editor::new();
    e.bufs[0] = Buffer::from_text("one two\n  three four\nfive");
    e.feed_str(start);
    e.feed(keys);
    e.feed_str("Z");
    let b = e.buf();
    format!("{:?}|{}|{:?}|{}", e.mode, b.text, b.cursor, e.cmdline)
}

const INSERT: &[&str] = &["j0wli"];
const CMDLINE: &[&str] = &[":se", ":set ts=8<CR>:se", ":set ts=8<CR>:se<Up>", ":e src/lib"];

fn taken(starts: &[&str], k: Key) -> bool {
    starts.iter().any(|s| after(s, &[k]) != after(s, &[]))
}

/// Each entry of `parser::KEYS` is a key kiri takes, as listed.
#[test]
fn listed_keys_are_taken() {
    let mut bad = Vec::new();
    let win = window_chars();
    // The keys of features this build left out are not taken.
    let out = |e: &str| (!cfg!(feature = "brainfog") && matches!(e, "g;" | "g,")) || (!cfg!(feature = "diff") && matches!(e, "]c" | "[c" | "do" | "dp"));
    for &e in crate::parser::KEYS.iter().filter(|e| !out(e)) {
        let ok = if let Some(k) = e.strip_prefix("i_") {
            matches!(Key::parse_seq(k)[..], [k] if taken(INSERT, k))
        } else if let Some(k) = e.strip_prefix("c_") {
            matches!(Key::parse_seq(k)[..], [k] if taken(CMDLINE, k))
        } else if let Some(k) = e.strip_prefix("v_") {
            let seq = sample(&pattern(k));
            (1..seq.len()).all(|n| parse_visual(&seq[..n]) == Parsed::Incomplete)
                && matches!(parse_visual(&seq), Parsed::Done(c) if !matches!(c.act, VAct::Move(_) | VAct::Scroll(_) | VAct::Object(..) | VAct::Fold(_)))
        } else {
            let seq = sample(&pattern(e));
            is_object(&seq)
                || (exact_normal(&seq)
                    && match parse_normal(&seq) {
                        Parsed::Done(c) => !matches!(c.act, Act::Window(w) if !win.contains(&w)),
                        Parsed::Incomplete => matches!(waits_for(&seq, false), Wait::Operator | Wait::Command),
                        Parsed::Invalid => false,
                    })
        };
        if !ok {
            bad.push(e);
        }
    }
    assert!(bad.is_empty(), "in parser::KEYS but not taken as listed: {bad:?}");
}

/// Every key the parser, Insert mode and the command line take is in
/// `parser::KEYS`: Normal and Visual mode by trying the key sequences (up
/// to 4 keys, counts and registers left out), Insert mode and the command
/// line by trying each key that is not a character.
#[test]
fn taken_keys_are_listed() {
    let abc = alphabet();
    let win = window_chars();
    let mut missing = BTreeSet::new();
    // Normal mode; `op` is how many keys an operator took.
    fn normal(seq: &mut Vec<Key>, op: Option<usize>, abc: &[Key], win: &BTreeSet<char>, missing: &mut BTreeSet<String>) {
        for &k in abc {
            if matches!(k, Key::Char('1'..='9')) || (seq.is_empty() && k == Key::Char('"')) {
                continue;
            }
            seq.push(k);
            match parse_normal(seq) {
                Parsed::Invalid => {}
                Parsed::Done(c) => {
                    let ok = match (op, c.act) {
                        (_, Act::Window(w)) => !win.contains(&w) || listed("", &Key::parse_seq(&format!("<C-w>{w}"))),
                        (Some(n), Act::Op { target: Target::Motion(_), .. }) => listed("", &seq[n..]),
                        (Some(n), Act::Op { target: Target::Object(..), .. }) => listed("", &seq[n..]),
                        (Some(_), Act::Op { target: Target::Line, .. }) => true,
                        _ => listed("", seq),
                    };
                    if !ok {
                        missing.insert(key_notation(seq));
                    }
                }
                Parsed::Incomplete => {
                    let starts_op = op.is_none() && waits_for(seq, false) == Wait::Operator;
                    if starts_op && !listed("", seq) {
                        missing.insert(key_notation(seq));
                    }
                    if seq.len() < 4 {
                        normal(seq, if starts_op { Some(seq.len()) } else { op }, abc, win, missing);
                    }
                }
            }
            seq.pop();
        }
    }
    normal(&mut Vec::new(), None, &abc, &win, &mut missing);
    fn visual(seq: &mut Vec<Key>, abc: &[Key], missing: &mut BTreeSet<String>) {
        for &k in abc {
            if matches!(k, Key::Char('1'..='9')) || (seq.is_empty() && k == Key::Char('"')) {
                continue;
            }
            seq.push(k);
            match parse_visual(seq) {
                Parsed::Invalid => {}
                Parsed::Done(c) => {
                    let ok = match c.act {
                        VAct::Move(_) | VAct::Scroll(_) | VAct::Fold(_) => listed("", seq),
                        VAct::Object(..) => is_object(seq) && listed("", seq),
                        _ => listed("v_", seq),
                    };
                    if !ok {
                        missing.insert(format!("v_{}", key_notation(seq)));
                    }
                }
                Parsed::Incomplete if seq.len() < 3 => visual(seq, abc, missing),
                Parsed::Incomplete => {}
            }
            seq.pop();
        }
    }
    visual(&mut Vec::new(), &abc, &mut missing);
    for &k in abc.iter().filter(|k| !matches!(k, Key::Char(_))) {
        if taken(INSERT, k) && !listed("i_", &[k]) {
            missing.insert(format!("i_{}", key_notation(&[k])));
        }
        if taken(CMDLINE, k) && !listed("c_", &[k]) {
            missing.insert(format!("c_{}", key_notation(&[k])));
        }
    }
    assert!(missing.is_empty(), "taken by kiri but not in parser::KEYS: {missing:?}");
}

/// `ex::COMMANDS` is every command the code matches by name.
#[test]
fn listed_commands_are_taken() {
    let re = regex::Regex::new(r#"\bis\("([A-Za-z]+)", (\d+)\)"#).unwrap();
    let mut taken: BTreeSet<(String, usize)> = BTreeSet::new();
    for (_, s) in all_sources() {
        for c in re.captures_iter(&s) {
            taken.insert((c[1].to_string(), c[2].parse().unwrap()));
        }
    }
    taken.extend(crate::builtin::gated().map(|(n, m)| (n.to_string(), m)));
    // Matched as a whole (`name == "…"`, the start of a name).
    taken.extend(["!", "&", "<", ">", "t", "let", "tab", "tabs", "map"].map(|n| (n.to_string(), n.len())));
    // A name matched in two places (`GATED` has kiri's names whole): the
    // shortest abbreviation.
    let taken: BTreeSet<(String, usize)> = taken.iter().filter(|(n, m)| !taken.iter().any(|(n2, m2)| n2 == n && m2 < m)).cloned().collect();
    let listed: BTreeSet<(String, usize)> = crate::ex::COMMANDS
        .iter()
        .map(|c| match name_of(&format!(":{c}")) {
            Name::Ex(n, m) => (n, m),
            other => panic!("{other:?}"),
        })
        .collect();
    let unlisted: Vec<_> = taken.difference(&listed).collect();
    assert!(unlisted.is_empty(), "taken but not in ex::COMMANDS (name, shortest): {unlisted:?}");
    // The others are the mapping commands of each mode.
    let extra: Vec<_> = listed.difference(&taken).filter(|(n, m)| crate::map::command(&n[..*m], false).is_none() || crate::map::command(n, false).is_none()).collect();
    assert!(extra.is_empty(), "in ex::COMMANDS but not taken: {extra:?}");
}
