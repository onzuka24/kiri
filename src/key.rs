//! Backend-independent key representation and Vim key-notation parsing.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Esc,
    Enter,
    Backspace,
    Delete,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// `<Plug>`: starts a name only a mapping can produce.
    Plug,
    /// `<Plug>(kiri-…)`: a built-in feature, by name.
    Builtin(Builtin),
}

/// The features that are reached through a `<Plug>(kiri-…)` name. Their
/// default keys are mappings (`map.rs`), so they can be moved or removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Builtin {
    /// `gc`: the operator that toggles comments.
    Comment,
    /// `gcc`: the same on the cursor line (or `count` lines).
    CommentLine,
    /// `gc` after an operator: the comment lines around the cursor.
    CommentObject,
    /// The `:Lexplore` window on the file being edited (#14).
    #[cfg(feature = "explorer")]
    ExploreHere,
    /// The files under the working directory, and the buffers, in a popup
    /// to narrow down (#33).
    #[cfg(feature = "finder")]
    FindFiles,
    #[cfg(feature = "finder")]
    FindBuffers,
    /// The Markdown preview of the window, opened or closed (#35).
    #[cfg(feature = "preview")]
    Preview,
    /// `gx`: the path or URL under the cursor (or selected), the image of
    /// an image buffer, opened with 'openprg' (#34).
    #[cfg(feature = "image")]
    OpenExternal,
    /// `gX`: the same file shown, selected, in the file manager (#220).
    #[cfg(feature = "image")]
    Reveal,
    /// The Ghostty split and kiri's input line (#91): open (or go to the
    /// input line), send the line or the selection, `Ctrl-C`, the
    /// pass-through mode.
    #[cfg(feature = "ghostty")]
    GhosttyOpen,
    #[cfg(feature = "ghostty")]
    GhosttyRun,
    #[cfg(feature = "ghostty")]
    GhosttyInterrupt,
    #[cfg(feature = "ghostty")]
    GhosttyPassthrough,
    /// The split scrolled from kiri (#114): half a page, a page, a few
    /// lines, to the top, to the bottom.
    #[cfg(feature = "ghostty")]
    GhosttyScrollHalfUp,
    #[cfg(feature = "ghostty")]
    GhosttyScrollHalfDown,
    #[cfg(feature = "ghostty")]
    GhosttyScrollPageUp,
    #[cfg(feature = "ghostty")]
    GhosttyScrollPageDown,
    #[cfg(feature = "ghostty")]
    GhosttyScrollLineUp,
    #[cfg(feature = "ghostty")]
    GhosttyScrollLineDown,
    #[cfg(feature = "ghostty")]
    GhosttyScrollTop,
    #[cfg(feature = "ghostty")]
    GhosttyScrollBottom,
    /// Every cell of 'ghosttygrid' (#103), with the agents of 'gridagents'
    /// (#166) or with shells.
    #[cfg(feature = "ghostty")]
    GridAgents,
    #[cfg(feature = "ghostty")]
    GridShell,
    /// The AI agents to start, in a popup (#245, `:Agents`).
    #[cfg(feature = "ghostty")]
    Agents,
    /// `CTRL-]` in the help: the topic under the cursor (#94).
    #[cfg(feature = "help")]
    HelpFollow,
    /// The switches in a popup (#43).
    #[cfg(feature = "toggles")]
    Toggles,
    /// A reference to the cursor line or the lines selected, to Claude
    /// Code (#17, `at_mentioned`). No default key.
    #[cfg(feature = "claude")]
    ClaudeSend,
    /// The language servers (#143): to the definition, the type's
    /// definition, the implementations, the references; to a diagnostic,
    /// and all of them in quickfix.
    #[cfg(feature = "lsp")]
    LspDefinition,
    #[cfg(feature = "lsp")]
    LspTypeDefinition,
    #[cfg(feature = "lsp")]
    LspImplementation,
    #[cfg(feature = "lsp")]
    LspReferences,
    #[cfg(feature = "lsp")]
    LspDiagnosticNext,
    #[cfg(feature = "lsp")]
    LspDiagnosticPrev,
    #[cfg(feature = "lsp")]
    LspDiagnosticFirst,
    #[cfg(feature = "lsp")]
    LspDiagnosticLast,
    #[cfg(feature = "lsp")]
    LspDiagnostics,
    /// What the server says of the name (`K`), renaming it everywhere
    /// (`grn`), the code actions (`gra`), the document's symbols (`gO`).
    #[cfg(feature = "lsp")]
    LspHover,
    #[cfg(feature = "lsp")]
    LspRename,
    #[cfg(feature = "lsp")]
    LspCodeAction,
    #[cfg(feature = "lsp")]
    LspSymbols,
}

impl Builtin {
    const ALL: &[(Builtin, &'static str)] = &[
        (Builtin::Comment, "kiri-comment"),
        (Builtin::CommentLine, "kiri-comment-line"),
        (Builtin::CommentObject, "kiri-comment-object"),
        #[cfg(feature = "explorer")]
        (Builtin::ExploreHere, "kiri-explore-here"),
        #[cfg(feature = "finder")]
        (Builtin::FindFiles, "kiri-find-files"),
        #[cfg(feature = "finder")]
        (Builtin::FindBuffers, "kiri-find-buffers"),
        #[cfg(feature = "preview")]
        (Builtin::Preview, "kiri-preview"),
        #[cfg(feature = "image")]
        (Builtin::OpenExternal, "kiri-open-external"),
        #[cfg(feature = "image")]
        (Builtin::Reveal, "kiri-reveal"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyOpen, "kiri-ghostty-open"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyRun, "kiri-ghostty-run"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyInterrupt, "kiri-ghostty-interrupt"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyPassthrough, "kiri-ghostty-passthrough"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyScrollHalfUp, "kiri-ghostty-scroll-half-up"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyScrollHalfDown, "kiri-ghostty-scroll-half-down"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyScrollPageUp, "kiri-ghostty-scroll-page-up"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyScrollPageDown, "kiri-ghostty-scroll-page-down"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyScrollLineUp, "kiri-ghostty-scroll-line-up"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyScrollLineDown, "kiri-ghostty-scroll-line-down"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyScrollTop, "kiri-ghostty-scroll-top"),
        #[cfg(feature = "ghostty")]
        (Builtin::GhosttyScrollBottom, "kiri-ghostty-scroll-bottom"),
        #[cfg(feature = "ghostty")]
        (Builtin::GridAgents, "kiri-grid-agents"),
        // Its name before 'gridagents' (#166), for the kirircs that have it.
        #[cfg(feature = "ghostty")]
        (Builtin::GridAgents, "kiri-grid-claude"),
        #[cfg(feature = "ghostty")]
        (Builtin::GridShell, "kiri-grid-shell"),
        #[cfg(feature = "ghostty")]
        (Builtin::Agents, "kiri-agents"),
        #[cfg(feature = "help")]
        (Builtin::HelpFollow, "kiri-help-follow"),
        #[cfg(feature = "toggles")]
        (Builtin::Toggles, "kiri-toggles"),
        #[cfg(feature = "claude")]
        (Builtin::ClaudeSend, "kiri-claude-send"),
        #[cfg(feature = "lsp")]
        (Builtin::LspDefinition, "kiri-lsp-definition"),
        #[cfg(feature = "lsp")]
        (Builtin::LspTypeDefinition, "kiri-lsp-type-definition"),
        #[cfg(feature = "lsp")]
        (Builtin::LspImplementation, "kiri-lsp-implementation"),
        #[cfg(feature = "lsp")]
        (Builtin::LspReferences, "kiri-lsp-references"),
        #[cfg(feature = "lsp")]
        (Builtin::LspDiagnosticNext, "kiri-lsp-diagnostic-next"),
        #[cfg(feature = "lsp")]
        (Builtin::LspDiagnosticPrev, "kiri-lsp-diagnostic-prev"),
        #[cfg(feature = "lsp")]
        (Builtin::LspDiagnosticFirst, "kiri-lsp-diagnostic-first"),
        #[cfg(feature = "lsp")]
        (Builtin::LspDiagnosticLast, "kiri-lsp-diagnostic-last"),
        #[cfg(feature = "lsp")]
        (Builtin::LspDiagnostics, "kiri-lsp-diagnostics"),
        #[cfg(feature = "lsp")]
        (Builtin::LspHover, "kiri-lsp-hover"),
        #[cfg(feature = "lsp")]
        (Builtin::LspRename, "kiri-lsp-rename"),
        #[cfg(feature = "lsp")]
        (Builtin::LspCodeAction, "kiri-lsp-code-action"),
        #[cfg(feature = "lsp")]
        (Builtin::LspSymbols, "kiri-lsp-symbols"),
    ];

    pub fn name(self) -> &'static str {
        Builtin::ALL.iter().find(|(b, _)| *b == self).map_or("", |(_, n)| n)
    }

    pub fn from_name(name: &str) -> Option<Builtin> {
        Builtin::ALL.iter().find(|(_, n)| *n == name).map(|(b, _)| *b)
    }
}

impl Key {
    /// Parse Vim key notation, e.g. `ihello<Esc>:wq<CR>`.
    /// Unrecognised `<...>` sequences are taken literally.
    pub fn parse_seq(s: &str) -> Vec<Key> {
        let chars: Vec<char> = s.chars().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '<' {
                if let Some(rel) = chars[i + 1..].iter().take(12).position(|&c| c == '>') {
                    let name: String = chars[i + 1..i + 1 + rel].iter().collect();
                    if let Some(k) = Key::from_name(&name) {
                        out.push(k);
                        i += rel + 2;
                        continue;
                    }
                }
            }
            out.push(Key::Char(chars[i]));
            i += 1;
        }
        out
    }

    pub(crate) fn from_name(name: &str) -> Option<Key> {
        let lower = name.to_ascii_lowercase();
        let k = match lower.as_str() {
            "esc" => Key::Esc,
            "cr" | "enter" | "return" => Key::Enter,
            "bs" | "backspace" => Key::Backspace,
            "del" | "delete" => Key::Delete,
            "tab" => Key::Tab,
            "s-tab" => Key::BackTab,
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "lt" => Key::Char('<'),
            "space" => Key::Char(' '),
            "bar" => Key::Char('|'),
            "bslash" => Key::Char('\\'),
            "nl" => Key::Ctrl('j'),
            "plug" => Key::Plug,
            _ => {
                let rest = lower.strip_prefix("c-")?;
                let mut it = rest.chars();
                return match (it.next(), it.next()) {
                    (Some('['), None) => Some(Key::Esc),
                    (Some(c), None) => Some(Key::Ctrl(c)),
                    _ => None,
                };
            }
        };
        Some(k)
    }
}

impl Key {
    /// Inverse of `parse_seq` for one key (used to store macros in registers).
    pub fn to_notation(self) -> String {
        match self {
            Key::Char('<') => "<lt>".into(),
            Key::Char(c) => c.to_string(),
            Key::Ctrl(c) => format!("<C-{c}>"),
            other => other.to_string(),
        }
    }
}

/// Keys with no character of their own, as they are written in a register.
const NAMED: [(&str, Key); 10] = [
    ("<Up>", Key::Up),
    ("<Down>", Key::Down),
    ("<Left>", Key::Left),
    ("<Right>", Key::Right),
    ("<Del>", Key::Delete),
    ("<Home>", Key::Home),
    ("<End>", Key::End),
    ("<PageUp>", Key::PageUp),
    ("<PageDown>", Key::PageDown),
    ("<S-Tab>", Key::BackTab),
];

impl Key {
    /// A recorded macro as register text: like Vim, the control characters
    /// themselves (`<CR>` is `\r`, `<C-a>` is `\x01`), so that the register
    /// can be pasted, edited and yanked back.
    pub fn to_register(keys: &[Key]) -> String {
        let mut s = String::new();
        for &k in keys {
            match k {
                Key::Char(c) => s.push(c),
                Key::Enter => s.push('\r'),
                Key::Esc => s.push('\x1b'),
                Key::Tab => s.push('\t'),
                Key::Backspace => s.push('\x08'),
                Key::Ctrl(c @ ('a'..='z' | '\\' | ']' | '^' | '_')) => s.push((c.to_ascii_uppercase() as u8 & 0x1f) as char),
                other => s.push_str(&other.to_string()),
            }
        }
        s
    }

    /// The keys a register stands for when it is run with `@`.
    pub fn parse_register(s: &str) -> Vec<Key> {
        let mut out = Vec::new();
        let mut rest = s;
        'next: while let Some(c) = rest.chars().next() {
            if c == '<' {
                for (name, k) in NAMED {
                    if let Some(r) = rest.strip_prefix(name) {
                        out.push(k);
                        rest = r;
                        continue 'next;
                    }
                }
            }
            out.push(match c {
                '\r' => Key::Enter,
                '\x1b' => Key::Esc,
                '\t' => Key::Tab,
                '\x08' | '\x7f' => Key::Backspace,
                '\x01'..='\x1a' => Key::Ctrl((c as u8 | 0x60) as char),
                '\x1c'..='\x1f' => Key::Ctrl((c as u8 | 0x40) as char),
                c => Key::Char(c),
            });
            rest = &rest[c.len_utf8()..];
        }
        out
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Char(c) => write!(f, "{c}"),
            Key::Ctrl(c) => write!(f, "^{}", c.to_ascii_uppercase()),
            Key::Esc => f.write_str("<Esc>"),
            Key::Enter => f.write_str("<CR>"),
            Key::Backspace => f.write_str("<BS>"),
            Key::Delete => f.write_str("<Del>"),
            Key::Tab => f.write_str("<Tab>"),
            Key::BackTab => f.write_str("<S-Tab>"),
            Key::Up => f.write_str("<Up>"),
            Key::Down => f.write_str("<Down>"),
            Key::Left => f.write_str("<Left>"),
            Key::Right => f.write_str("<Right>"),
            Key::Home => f.write_str("<Home>"),
            Key::End => f.write_str("<End>"),
            Key::PageUp => f.write_str("<PageUp>"),
            Key::PageDown => f.write_str("<PageDown>"),
            Key::Plug => f.write_str("<Plug>"),
            Key::Builtin(b) => write!(f, "<Plug>({})", b.name()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notation_roundtrip() {
        let keys = Key::parse_seq("a<lt>b<C-w><Esc><CR>:x<Tab>");
        let s: String = keys.iter().map(|k| k.to_notation()).collect();
        assert_eq!(Key::parse_seq(&s), keys);
    }

    #[test]
    fn register_text() {
        let keys = Key::parse_seq("a<lt>b<C-w><Esc><CR>:x<Tab><C-a><Up><Del><BS><C-]>");
        let s = Key::to_register(&keys);
        assert_eq!(s, "a<b\x17\x1b\r:x\t\x01<Up><Del>\x08\x1d");
        assert_eq!(Key::parse_register(&s), keys);
        // Text that looks like key notation is just text; a line break
        // (a yanked line) is CTRL-J.
        assert_eq!(Key::parse_register("<CR>\n"), Key::parse_seq("<lt>CR><C-j>"));
    }

    #[test]
    fn notation() {
        let k = Key::parse_seq("ia<Esc>:w<CR><C-r><lt>x<foo>");
        assert_eq!(
            k,
            vec![
                Key::Char('i'),
                Key::Char('a'),
                Key::Esc,
                Key::Char(':'),
                Key::Char('w'),
                Key::Enter,
                Key::Ctrl('r'),
                Key::Char('<'),
                Key::Char('x'),
                Key::Char('<'),
                Key::Char('f'),
                Key::Char('o'),
                Key::Char('o'),
                Key::Char('>'),
            ]
        );
    }
}
