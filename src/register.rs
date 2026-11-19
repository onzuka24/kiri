//! Vim registers: unnamed, yank (0), numbered delete (1-9), small delete (-),
//! named (a-z, A-Z appends), black hole (_) and system clipboard (+, *).

use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reg {
    pub text: String,
    pub linewise: bool,
    /// Blockwise (`CTRL-V`), with the block's width: one line of the block
    /// per line of `text`.
    pub block: Option<usize>,
}

#[derive(Default)]
pub struct Registers {
    map: HashMap<char, Reg>,
    /// Disable system clipboard (tests / headless).
    pub no_clipboard: bool,
    clip_fallback: Option<Reg>,
    /// 'clipboard' has `unnamed` or `unnamedplus`: yanks, deletes and puts
    /// that name no register use the system clipboard.
    pub unnamed_clip: bool,
}

pub fn valid_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || "\"-_+*.:/".contains(c)
}

impl Registers {
    pub fn get(&self, name: char) -> Option<Reg> {
        match name {
            '+' | '*' => self.clip_reg(),
            '"' if self.unnamed_clip => self.clip_reg().or_else(|| self.map.get(&'"').cloned()),
            '_' => None,
            c => self.map.get(&c.to_ascii_lowercase()).cloned(),
        }
    }

    /// Set a read-only/special register (`/`, `:`, `.`).
    /// A register as text for a buffer (`p`, `CTRL-R`). A recorded macro
    /// holds `<CR>` as `\r`, which a buffer never does: it becomes a line
    /// break (Vim would put a literal `^M`).
    pub fn get_text(&self, name: char) -> Option<Reg> {
        let mut r = self.get(name)?;
        if r.text.contains('\r') {
            r.text = r.text.replace('\r', "\n");
        }
        Some(r)
    }

    pub fn set_special(&mut self, name: char, text: String) {
        self.map.insert(name, Reg { text, linewise: false, block: None });
    }

    /// Store a recorded macro (`q{name}`; upper case appends). Unlike a
    /// yank, this leaves the unnamed register alone.
    pub fn record(&mut self, name: char, text: String) {
        if name.is_ascii_uppercase() {
            let e = self.map.entry(name.to_ascii_lowercase()).or_insert(Reg { text: String::new(), linewise: false, block: None });
            e.text.push_str(&text);
        } else {
            self.set_special(name, text);
        }
    }

    fn put_named(&mut self, name: char, reg: Reg) -> bool {
        match name {
            '_' => return false,
            '+' | '*' => {
                self.clip_set(&reg);
                self.clip_fallback = Some(reg.clone());
            }
            'A'..='Z' => {
                let k = name.to_ascii_lowercase();
                let e = self.map.entry(k).or_insert(Reg { text: String::new(), linewise: reg.linewise, block: reg.block });
                if reg.linewise && !e.linewise && !e.text.is_empty() {
                    e.text.push('\n');
                }
                e.text.push_str(&reg.text);
                e.linewise |= reg.linewise;
                let v = e.clone();
                self.map.insert('"', v);
                return true;
            }
            c => {
                self.map.insert(c, reg.clone());
            }
        }
        self.map.insert('"', reg);
        true
    }

    pub fn yank(&mut self, name: Option<char>, reg: Reg) {
        match name {
            Some(n) if n != '"' => {
                self.put_named(n, reg);
            }
            _ => {
                self.copy_out(&reg);
                self.map.insert('0', reg.clone());
                self.map.insert('"', reg);
            }
        }
    }

    /// With 'clipboard' set, what goes to the unnamed register goes to the
    /// system clipboard too.
    fn copy_out(&mut self, reg: &Reg) {
        if self.unnamed_clip {
            self.clip_set(reg);
            self.clip_fallback = Some(reg.clone());
        }
    }

    /// The system clipboard as a register. If it still holds what we put
    /// there, with the type it had (the clipboard itself is only text).
    fn clip_reg(&self) -> Option<Reg> {
        match (self.clip_get(), &self.clip_fallback) {
            (Some(c), Some(f)) if c.text == f.text => Some(f.clone()),
            (Some(c), _) => Some(c),
            (None, f) => f.clone(),
        }
    }

    pub fn delete(&mut self, name: Option<char>, reg: Reg) {
        match name {
            Some(n) if n != '"' => {
                self.put_named(n, reg);
            }
            _ => {
                if reg.linewise || reg.text.contains('\n') {
                    for i in (1..9).rev() {
                        let from = char::from_digit(i, 10).unwrap();
                        let to = char::from_digit(i + 1, 10).unwrap();
                        if let Some(r) = self.map.remove(&from) {
                            self.map.insert(to, r);
                        }
                    }
                    self.map.insert('1', reg.clone());
                } else {
                    self.map.insert('-', reg.clone());
                }
                self.copy_out(&reg);
                self.map.insert('"', reg);
            }
        }
    }

    pub fn list(&self) -> Vec<(char, Reg)> {
        let mut v: Vec<(char, Reg)> = self.map.iter().map(|(k, r)| (*k, r.clone())).collect();
        v.sort_by_key(|(k, _)| match k {
            '"' => (0, *k),
            '0'..='9' => (1, *k),
            'a'..='z' => (2, *k),
            _ => (3, *k),
        });
        v
    }

    fn clip_set(&self, reg: &Reg) {
        if self.no_clipboard {
            return;
        }
        for (cmd, args) in [("pbcopy", &[][..]), ("wl-copy", &[][..]), ("xclip", &["-selection", "clipboard"][..])] {
            if let Ok(mut child) = Command::new(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                if let Some(mut si) = child.stdin.take() {
                    let _ = si.write_all(reg.text.as_bytes());
                }
                let _ = child.wait();
                return;
            }
        }
    }

    fn clip_get(&self) -> Option<Reg> {
        if self.no_clipboard {
            return None;
        }
        for (cmd, args) in [("pbpaste", &[][..]), ("wl-paste", &["-n"][..]), ("xclip", &["-selection", "clipboard", "-o"][..])] {
            if let Ok(out) = Command::new(cmd).args(args).stderr(Stdio::null()).output() {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
                    let linewise = text.ends_with('\n');
                    return Some(Reg { text, linewise, block: None });
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_shift_and_append() {
        let mut r = Registers { no_clipboard: true, ..Default::default() };
        r.delete(None, Reg { text: "a\n".into(), linewise: true, block: None });
        r.delete(None, Reg { text: "b\n".into(), linewise: true, block: None });
        assert_eq!(r.get('1').unwrap().text, "b\n");
        assert_eq!(r.get('2').unwrap().text, "a\n");
        r.delete(None, Reg { text: "x".into(), linewise: false, block: None });
        assert_eq!(r.get('-').unwrap().text, "x");
        // 'clipboard' unnamed: the unnamed register is the clipboard (kept
        // in memory here, with its type).
        r.unnamed_clip = true;
        r.yank(None, Reg { text: "col".into(), linewise: false, block: Some(3) });
        assert_eq!(r.get('+').unwrap().block, Some(3));
        r.delete(None, Reg { text: "d\n".into(), linewise: true, block: None });
        assert_eq!(r.get('"').unwrap().text, "d\n");
        assert_eq!(r.get('+').unwrap().text, "d\n");
        assert_eq!(r.get('0').unwrap().text, "col");
        r.unnamed_clip = false;
        r.yank(Some('q'), Reg { text: "1".into(), linewise: false, block: None });
        r.yank(Some('Q'), Reg { text: "2".into(), linewise: false, block: None });
        assert_eq!(r.get('q').unwrap().text, "12");
        assert_eq!(r.get('"').unwrap().text, "12");
    }
}
