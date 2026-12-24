//! Features built into the editor that Neovim leaves to plugins or to its
//! Lua runtime. One module each; `editor.rs` calls them through a few hooks,
//! and their keys are mappings to `<Plug>(kiri-…)` names (see `map.rs`).
//! Most are Cargo features a build can leave out (`Cargo.toml`, #10).

#[cfg(feature = "brainfog")]
pub mod brainfog;
#[cfg(feature = "claude")]
pub mod claude;
#[cfg(feature = "claude")]
pub mod claudews;
pub mod comment;
#[cfg(feature = "diagram")]
pub mod diagram;
#[cfg(feature = "diff")]
pub mod diffview;
#[cfg(feature = "explorer")]
pub mod explorer;
#[cfg(feature = "finder")]
pub mod finder;
#[cfg(feature = "fogofwar")]
pub mod fogofwar;
#[cfg(feature = "gaslight")]
pub mod gaslight;
#[cfg(feature = "ghostty")]
pub mod ghostty;
#[cfg(feature = "git")]
pub mod git;
// The Ghostty grid (#103), part of the ghostty feature.
#[cfg(feature = "ghostty")]
pub mod grid;
#[cfg(feature = "help")]
pub mod help;
#[cfg(feature = "hub")]
pub mod hub;
#[cfg(feature = "draw")]
pub mod draw;
// The Ghostty splits hidden in other tab pages (#119), not in the default build.
#[cfg(feature = "tabzoom")]
pub mod tabzoom;
pub mod highlight;
#[cfg(feature = "image")]
pub mod image;
#[cfg(any(feature = "image", feature = "preview"))]
pub mod imagefile;
#[cfg(feature = "ime")]
pub mod ime;
#[cfg(feature = "ghostty")]
pub mod inputline;
#[cfg(feature = "lsp")]
pub mod lsp;
#[cfg(feature = "image")]
pub mod picture;
#[cfg(feature = "preview")]
pub mod preview;
#[cfg(feature = "quickfix")]
pub mod quickfix;
// `kiri --status`, the status cell of the Ghostty grid (#103).
#[cfg(feature = "ghostty")]
pub mod status;
#[cfg(feature = "toggles")]
pub mod toggles;

/// Standard base64 with padding (encoding only): the pictures of the
/// terminal (#34) and of the fog (#171), Claude Code's WebSocket (#17).
pub fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let byte = |i: usize| u32::from(c.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        let digit = |shift: u32| ABC[((n >> shift) & 63) as usize] as char;
        out.push(digit(18));
        out.push(digit(12));
        out.push(if c.len() > 1 { digit(6) } else { '=' });
        out.push(if c.len() > 2 { digit(0) } else { '=' });
    }
    out
}

/// The Ex commands of the features a build can leave out: the feature,
/// whether it is built, Vim's commands (name, shortest abbreviation) and
/// kiri's (whole names). A feature that can be left out adds its line.
type Gated = (&'static str, bool, &'static [(&'static str, usize)], &'static [&'static str]);
const GATED: &[Gated] = &[
    ("brainfog", cfg!(feature = "brainfog"), &[("changes", 7)], &["BrainFog"]),
    ("fogofwar", cfg!(feature = "fogofwar"), &[], &["Fog", "FogOfWar"]),
    ("diff", cfg!(feature = "diff"), &[("diffthis", 5), ("diffoff", 5), ("diffupdate", 3), ("diffget", 5), ("diffput", 6)], &[]),
    ("git", cfg!(feature = "git"), &[], &["Git", "G", "Gread", "Gwrite", "Gdiffsplit", "Gvdiffsplit"]),
    ("gaslight", cfg!(feature = "gaslight"), &[("checktime", 6)], &["Gaslight"]),
    ("explorer", cfg!(feature = "explorer"), &[], &["Explore", "Lexplore"]),
    ("finder", cfg!(feature = "finder"), &[], &["Files", "Buffers"]),
    ("diagram", cfg!(feature = "diagram"), &[], &["Diagram"]),
    ("preview", cfg!(feature = "preview"), &[], &["Preview"]),
    ("ghostty", cfg!(feature = "ghostty"), &[], &["Ghostty", "GhosttyRun", "GhosttyLog", "Claude", "Agent", "Agents", "GhosttyGridClose"]),
    ("help", cfg!(feature = "help"), &[("help", 1)], &[]),
    ("toggles", cfg!(feature = "toggles"), &[], &["Toggles"]),
    ("hub", cfg!(feature = "hub"), &[], &["Hub"]),
    ("draw", cfg!(feature = "draw"), &[], &["Draw"]),
    ("claude", cfg!(feature = "claude"), &[], &["ClaudeCode", "ClaudeCodeAdd", "ClaudeCodeSend", "ClaudeCodeDiffAccept", "ClaudeCodeDiffDeny"]),
    ("lsp", cfg!(feature = "lsp"), &[("lsp", 3)], &[]),
    ("quickfix", cfg!(feature = "quickfix"), &[("cc", 2), ("cnext", 2), ("cNext", 2), ("cprevious", 2), ("crewind", 2), ("clist", 2), ("cfirst", 4), ("clast", 3), ("copen", 4), ("cclose", 3), ("make", 3)], &[]),
];

/// The error of a command whose feature this build left out: Vim's E319
/// for a Vim command (as a Vim built without it), kiri's own words for
/// kiri's commands.
pub fn missing(name: &str) -> Option<String> {
    for &(feature, _, vim, kiri) in GATED.iter().filter(|g| !g.1) {
        if vim.iter().any(|&(full, min)| name.len() >= min && full.starts_with(name)) {
            return Some("E319: Sorry, the command is not available in this version".into());
        }
        if kiri.contains(&name) {
            return Some(format!("{name} is not in this build of kiri (feature {feature})"));
        }
    }
    None
}

/// The Ex commands of `GATED`, every build's: `(name, shortest)`, kiri's
/// with their whole name (for the help's tests, #94).
pub fn gated() -> impl Iterator<Item = (&'static str, usize)> {
    GATED.iter().flat_map(|g| g.2.iter().copied().chain(g.3.iter().map(|n| (*n, n.len()))))
}

/// `file://` and the path, with what is not plain in a URL escaped
/// (Claude Code #17, the language servers #143).
#[cfg(any(feature = "claude", feature = "lsp"))]
pub(crate) fn file_url(p: &std::path::Path) -> String {
    let mut s = String::from("file://");
    for b in p.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// The path of a `file://` URL (or of a path).
#[cfg(any(all(feature = "claude", feature = "quickfix"), feature = "lsp"))]
pub(crate) fn url_path(u: &str) -> std::path::PathBuf {
    let s = u.strip_prefix("file://").unwrap_or(u).as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let hex = s.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (s[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    std::path::PathBuf::from(String::from_utf8_lossy(&out).into_owned())
}

/// Open `path` in another application with 'openprg' (its words, then the
/// path), without waiting: Terminal.app shows no images, so the previews'
/// images and diagrams go there (#34-#36). A thread waits for the program
/// so that it leaves no zombie; what it prints is dropped (it would land
/// on the screen).
pub fn open_external(prg: &str, path: &std::path::Path) -> Result<(), String> {
    let mut words = prg.split_whitespace();
    let Some(cmd) = words.next() else { return Err("openprg is empty".into()) };
    let null = std::process::Stdio::null;
    let mut child = std::process::Command::new(cmd)
        .args(words)
        .arg(path)
        .stdin(null())
        .stdout(null())
        .stderr(null())
        .spawn()
        .map_err(|e| format!("openprg: {cmd}: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    /// 'openprg' gets the path as its last argument, and kiri does not
    /// wait for it.
    #[test]
    fn open_external() {
        let dir = std::env::temp_dir().join(format!("kiri-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (out, img) = (dir.join("out"), dir.join("a b.png"));
        let script = dir.join("opener");
        std::fs::write(&script, format!("#!/bin/sh\nprintf '%s|%s' \"$1\" \"$2\" > '{}.tmp' && mv '{0}.tmp' '{0}'\n", out.display())).unwrap();
        let prg = format!("sh {} -x", script.display());
        assert_eq!(super::open_external(&prg, &img), Ok(()));
        let t = std::time::Instant::now();
        while !out.exists() && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&out).unwrap(), format!("-x|{}", img.display()));
        assert!(super::open_external("", &img).is_err());
        assert!(super::open_external("/no/such/opener", &img).unwrap_err().starts_with("openprg: /no/such/opener: "));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing() {
        // Commands of every feature built, and commands of no feature.
        assert_eq!(super::missing("write"), None);
        #[cfg(feature = "brainfog")]
        assert_eq!(super::missing("changes"), None);
        #[cfg(not(feature = "brainfog"))]
        assert_eq!(super::missing("changes").as_deref(), Some("E319: Sorry, the command is not available in this version"));
        #[cfg(not(feature = "fogofwar"))]
        assert_eq!(super::missing("FogOfWar").as_deref(), Some("FogOfWar is not in this build of kiri (feature fogofwar)"));
        #[cfg(not(feature = "quickfix"))]
        assert_eq!(super::missing("cn").as_deref(), Some("E319: Sorry, the command is not available in this version"));
        #[cfg(not(feature = "explorer"))]
        assert_eq!(super::missing("Explore").as_deref(), Some("Explore is not in this build of kiri (feature explorer)"));
    }

    /// Without the change list, `g;` fails as an unknown key does, and
    /// 'brainfog' is still an option.
    #[cfg(not(feature = "brainfog"))]
    #[test]
    fn without_brainfog() {
        let mut e = crate::editor::Editor::new();
        e.feed_str("ix<Esc>g;");
        assert!(e.beeped);
        assert_eq!(e.exec_ex("set nobrainfog"), Ok(()));
        assert_eq!(e.exec_ex("BrainFog"), Err("BrainFog is not in this build of kiri (feature brainfog)".into()));
    }

    #[cfg(not(feature = "fogofwar"))]
    #[test]
    fn without_fogofwar() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("Fog"), Err("Fog is not in this build of kiri (feature fogofwar)".into()));
        assert_eq!(e.exec_ex("FogOfWar"), Err("FogOfWar is not in this build of kiri (feature fogofwar)".into()));
        // One kirirc for every build (#106).
        assert_eq!(e.exec_ex("set fogfocus=5"), Ok(()));
    }

    /// Without diff mode, `do` is an unknown key (it deletes nothing) and
    /// 'diff' is still an option.
    #[cfg(not(feature = "diff"))]
    #[test]
    fn without_diff() {
        let mut e = crate::editor::Editor::new();
        e.feed_str("ione<CR>two<Esc>gg");
        assert_eq!(e.exec_ex("set diff"), Ok(()));
        e.feed_str("do");
        assert!(e.beeped);
        assert_eq!(e.buf().text.to_string(), "one\ntwo");
        for cmd in ["diffthis", "dif", "diffput"] {
            assert_eq!(e.exec_ex(cmd), Err("E319: Sorry, the command is not available in this version".into()), "{cmd}");
        }
    }

    #[cfg(not(feature = "git"))]
    #[test]
    fn without_git() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("G status"), Err("G is not in this build of kiri (feature git)".into()));
        assert_eq!(e.exec_ex("Gdiffsplit"), Err("Gdiffsplit is not in this build of kiri (feature git)".into()));
    }

    #[cfg(not(feature = "gaslight"))]
    #[test]
    fn without_gaslight() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("set noautoread nogaslight"), Ok(()));
        assert_eq!(e.exec_ex("checkt"), Err("E319: Sorry, the command is not available in this version".into()));
        assert_eq!(e.exec_ex("Gaslight"), Err("Gaslight is not in this build of kiri (feature gaslight)".into()));
    }

    /// Without quickfix, its commands fail and its options do nothing: no
    /// sign column even with 'signcolumn=yes'.
    #[cfg(not(feature = "quickfix"))]
    #[test]
    fn without_quickfix() {
        let mut e = crate::editor::Editor::new();
        for cmd in ["make", "3cnext", "cc", "copen", "clast"] {
            assert_eq!(e.exec_ex(cmd), Err("E319: Sorry, the command is not available in this version".into()), "{cmd}");
        }
        assert_eq!(e.exec_ex("set lint signcolumn=yes efm=%f:%l:%m makeprg=true"), Ok(()));
        assert!(!crate::window::shows_signs(e.buf(), &e.set));
    }

    /// Without the explorer, a directory is not listed.
    #[cfg(not(feature = "explorer"))]
    #[test]
    fn without_explorer() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("Lexplore"), Err("Lexplore is not in this build of kiri (feature explorer)".into()));
        let dir = std::env::temp_dir();
        assert_eq!(e.open(&dir), Err(format!("\"{}\" is a directory", dir.display())));
        e.run_ex("nmap <Space>n <Plug>(kiri-explore-here)");
        e.feed_str("<Space>n");
        assert!(e.beeped);
    }

    /// Without diagrams, the options are still there.
    #[cfg(not(feature = "diagram"))]
    #[test]
    fn without_diagram() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("set diagramprg=true diagramtext=cat"), Ok(()));
        assert_eq!(e.exec_ex("Diagram"), Err("Diagram is not in this build of kiri (feature diagram)".into()));
    }

    /// Without the preview, `:Preview` and its key fail; 'openprg' is
    /// still an option (the diagrams use it too).
    #[cfg(not(feature = "preview"))]
    #[test]
    fn without_preview() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("Preview"), Err("Preview is not in this build of kiri (feature preview)".into()));
        assert_eq!(e.exec_ex("set openprg=code"), Ok(()));
        e.run_ex("nmap <Space>p <Plug>(kiri-preview)");
        e.feed_str("<Space>p");
        assert!(e.beeped);
    }

    #[cfg(not(feature = "ghostty"))]
    #[test]
    fn without_ghostty() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("Ghostty"), Err("Ghostty is not in this build of kiri (feature ghostty)".into()));
        assert_eq!(e.exec_ex("Claude"), Err("Claude is not in this build of kiri (feature ghostty)".into()));
        e.run_ex("nmap <Space>r <Plug>(kiri-ghostty-run)");
        e.feed_str("<Space>r");
        assert!(e.beeped);
    }

    /// Without the help, `:help` fails as in a Vim without it, `<C-]>` is
    /// an unknown key, and 'helplang' is still an option.
    #[cfg(not(feature = "help"))]
    #[test]
    fn without_help() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("set helplang=ja,en"), Ok(()));
        for cmd in ["help", "h gc", "help @en"] {
            assert_eq!(e.exec_ex(cmd), Err("E319: Sorry, the command is not available in this version".into()), "{cmd}");
        }
        e.feed_str("<C-]>");
        assert!(e.beeped);
    }

    /// Without Claude Code's IDE integration (not in the default build),
    /// its commands and its key fail.
    #[cfg(not(feature = "claude"))]
    #[test]
    fn without_claude() {
        let mut e = crate::editor::Editor::new();
        for cmd in ["ClaudeCode", "ClaudeCodeAdd", "ClaudeCodeSend", "ClaudeCodeDiffAccept", "ClaudeCodeDiffDeny"] {
            assert_eq!(e.exec_ex(cmd), Err(format!("{cmd} is not in this build of kiri (feature claude)")));
        }
        e.run_ex("nmap <Space>c <Plug>(kiri-claude-send)");
        e.feed_str("<Space>c");
        assert!(e.beeped);
    }

    #[cfg(not(feature = "ime"))]
    #[test]
    fn without_ime() {
        let mut e = crate::editor::Editor::new();
        assert_eq!(e.exec_ex("set imeauto imecmd=true"), Ok(()));
    }
}
