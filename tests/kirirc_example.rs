//! The sample kirirc (`doc/{ja,en}/kirirc.example`, #107): kiri reads it
//! without an error in every build, what it names (`<Plug>` names, Ex
//! commands, the options only kiri has) is what kiri takes, and the two
//! languages say the same thing. Whether Neovim reads it is checked in CI.

use kiri::editor::Editor;
use std::path::PathBuf;

const LANGS: [&str; 2] = ["ja", "en"];

fn path(lang: &str) -> PathBuf {
    PathBuf::from(format!("{}/doc/{lang}/kirirc.example", env!("CARGO_MANIFEST_DIR")))
}

fn text(lang: &str) -> String {
    std::fs::read_to_string(path(lang)).unwrap()
}

fn editor() -> Editor {
    let mut e = Editor::new();
    e.regs.no_clipboard = true;
    e
}

/// The lines that are not comments or blank.
fn commands(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('"')).collect()
}

#[test]
fn kiri_reads_it() {
    for lang in LANGS {
        let mut e = editor();
        assert_eq!(e.source(&path(lang)), Ok(()), "doc/{lang}/kirirc.example");
        assert_eq!(e.maps.leader, " ");
    }
}

/// `silent!` hides a misspelt option from kiri too: every `silent! set`,
/// the commented ones included, must work without it.
#[test]
fn the_options_only_kiri_has_are_options() {
    for lang in LANGS {
        for line in text(lang).lines() {
            let line = line.trim_start().trim_start_matches('"').trim_start();
            let Some(cmd) = line.strip_prefix("silent! ") else { continue };
            if cmd.starts_with("set ") {
                let mut e = editor();
                assert_eq!(e.exec_ex(cmd), Ok(()), "doc/{lang}/kirirc.example: {line}");
            }
        }
    }
}

/// The `<Plug>` names of every build, from `key.rs` (a build without a
/// feature does not know its names, but the sample is the same file).
#[test]
fn the_plug_names_are_kiris() {
    let key = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/key.rs")).unwrap();
    let known = regex::Regex::new(r#"\(Builtin::\w+, "(kiri-[a-z-]+)"\)"#).unwrap();
    let known: Vec<&str> = known.captures_iter(&key).map(|c| c.get(1).unwrap().as_str()).collect();
    let used = regex::Regex::new(r"<Plug>\(([^)]*)\)").unwrap();
    for lang in LANGS {
        let text = text(lang);
        for line in commands(&text) {
            for c in used.captures_iter(line) {
                assert!(known.contains(&&c[1]), "doc/{lang}/kirirc.example: <Plug>({}) is not a name kiri knows", &c[1]);
            }
        }
    }
}

/// Whether `name` is an Ex command of `ex::COMMANDS` (`cn[ext]` takes `cn`
/// to `cnext`).
fn is_command(name: &str) -> bool {
    kiri::ex::COMMANDS.iter().any(|c| {
        let (short, rest) = c.split_once('[').map_or((*c, ""), |(s, r)| (s, r.trim_end_matches(']')));
        name.strip_prefix(short).is_some_and(|more| rest.starts_with(more))
    })
}

/// The commands the mappings run (`<Cmd>Fog<CR>`, `:Fog<CR>`).
#[test]
fn the_mappings_run_kiris_commands() {
    let run = regex::Regex::new(r"(?:<Cmd>|\s:)([A-Za-z]+)").unwrap();
    let mut n = 0;
    for lang in LANGS {
        let text = text(lang);
        for line in commands(&text) {
            for c in run.captures_iter(line) {
                assert!(is_command(&c[1]), "doc/{lang}/kirirc.example: :{} is not an Ex command of kiri", &c[1]);
                n += 1;
            }
        }
    }
    assert!(n > 10, "{n}");
}

/// The two languages differ in their comments only (and in which help
/// language comes first).
#[test]
fn both_languages_alike() {
    let (ja, en) = (text("ja"), text("en"));
    let lines = |t: &str| -> Vec<String> {
        let mut v: Vec<String> = commands(t).into_iter().filter(|l| !l.starts_with("set helplang=")).map(String::from).collect();
        // The commented examples too: `" silent! set …`, `" set …`.
        v.extend(t.lines().filter_map(|l| l.strip_prefix("\" ")).filter(|l| l.starts_with("silent! ") || l.starts_with("set ") || l.starts_with("colorscheme ")).map(String::from));
        v
    };
    assert_eq!(lines(&ja), lines(&en));
}

/// The second sample (`doc/ja/kirirc_2.example`, Japanese only): one
/// person's kirirc tidied. The same checks as the first one, but the
/// commented lines are not checked against an English twin.
#[test]
fn the_second_sample() {
    let p = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/doc/ja/kirirc_2.example"));
    let text = std::fs::read_to_string(&p).unwrap();
    let mut e = editor();
    assert_eq!(e.source(&p), Ok(()));
    assert_eq!(e.maps.leader, " ");
    for line in text.lines() {
        let line = line.trim_start().trim_start_matches('"').trim_start();
        if let Some(cmd) = line.strip_prefix("silent! ").filter(|c| c.starts_with("set ")) {
            assert_eq!(editor().exec_ex(cmd), Ok(()), "{line}");
        }
    }
    let key = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/key.rs")).unwrap();
    let known = regex::Regex::new(r#"\(Builtin::\w+, "(kiri-[a-z-]+)"\)"#).unwrap();
    let known: Vec<&str> = known.captures_iter(&key).map(|c| c.get(1).unwrap().as_str()).collect();
    let used = regex::Regex::new(r"<Plug>\(([^)]*)\)").unwrap();
    let run = regex::Regex::new(r"(?:<Cmd>|\s:)([A-Za-z]+)").unwrap();
    for line in commands(&text) {
        for c in used.captures_iter(line) {
            assert!(known.contains(&&c[1]), "<Plug>({}) is not a name kiri knows", &c[1]);
        }
        for c in run.captures_iter(line) {
            assert!(is_command(&c[1]), ":{} is not an Ex command of kiri", &c[1]);
        }
    }
    // A few keys of both halves: kirirc.example's moved ones and the remaps.
    e.run_ex("set nodeepfog");
    e.feed_str(" D");
    assert!(e.set.deepfog, "<leader>D raises the deep fog");
    e.feed_str(" J");
    assert_eq!(e.wins.len(), 2, "<leader>J splits");
    e.feed_str(" i");
    assert_eq!(e.tabs.len(), 2, "<leader>i opens a tab page");
}

/// `:help kirirc` points to the sample.
#[cfg(feature = "help")]
#[test]
fn the_help_tells_of_it() {
    for lang in LANGS {
        let mut e = editor();
        e.run_ex(&format!("help kirirc@{lang}"));
        let b = e.buf();
        let here: String = b.text.lines().skip(b.cursor.line).take(20).map(|l| l.to_string()).collect();
        assert!(here.contains("kirirc") && here.contains(&format!("doc/{lang}/kirirc.example")), "{lang}: {here}");
    }
}

/// A few of the keys do what the comments say.
#[test]
fn some_keys_work() {
    let mut e = editor();
    e.source(&path("en")).unwrap();
    e.run_ex("set nodeepfog");
    e.feed_str(" D");
    assert!(e.set.deepfog, "<leader>D raises the deep fog");
    e.feed_str(" D");
    assert!(!e.set.deepfog, "<leader>D clears it");
    e.feed_str(" sv");
    assert_eq!(e.wins.len(), 2, "<leader>sv splits");
    e.feed_str(" T");
    assert_eq!(e.tabs.len(), 2, "<leader>T opens a tab page");
}
