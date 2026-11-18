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

    fn from_name(name: &str) -> Option<Key> {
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
