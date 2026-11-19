//! `:autocmd`: commands to run when a file is read or a file type is set.
//! Only what a setup needs to give some files their own options:
//! `BufNewFile`, `BufRead` (`BufReadPost`) and `FileType`.

use regex::Regex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A file that does not exist yet is being edited.
    BufNewFile,
    /// A file was read into a new buffer.
    BufRead,
    /// 'filetype' was set (the pattern is matched against its value).
    FileType,
}

impl Event {
    fn parse(s: &str) -> Result<Event, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "bufnewfile" => Event::BufNewFile,
            "bufread" | "bufreadpost" => Event::BufRead,
            "filetype" => Event::FileType,
            _ => return Err(format!("E216: No such event: {s} (BufNewFile, BufRead and FileType are supported)")),
        })
    }

    fn name(self) -> &'static str {
        match self {
            Event::BufNewFile => "BufNewFile",
            Event::BufRead => "BufRead",
            Event::FileType => "FileType",
        }
    }
}

struct AutoCmd {
    group: String,
    event: Event,
    /// The pattern as written, and as a regex for the whole name.
    pat: (String, Regex),
    cmd: String,
    once: bool,
}

#[derive(Default)]
pub struct AutoCmds {
    cmds: Vec<AutoCmd>,
    /// Names given to `:augroup`, and the one definitions go to now.
    groups: Vec<String>,
    current: String,
}

/// A file pattern (`*.c`, `*/doc/*.txt`, `{a,b}.rs`) as a regex. One
/// without `/` is for the last part of the path.
fn glob(pat: &str) -> Result<Regex, String> {
    let mut re = String::from(if pat.contains('/') { "^" } else { "^(?:.*/)?" });
    let mut braces = 0;
    let mut it = pat.chars();
    while let Some(c) = it.next() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            '{' => {
                braces += 1;
                re.push_str("(?:");
            }
            '}' if braces > 0 => {
                braces -= 1;
                re.push(')');
            }
            ',' if braces > 0 => re.push('|'),
            '\\' => re.push_str(&regex::escape(&it.next().unwrap_or('\\').to_string())),
            '[' | ']' => re.push(c),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    Regex::new(&re).map_err(|_| format!("E215: Illegal pattern: {pat}"))
}

/// Split at the commas that are not inside `{}`.
fn split_patterns(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0, 0);
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out.into_iter().filter(|p| !p.is_empty()).collect()
}

fn word(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    let end = s.find([' ', '\t']).unwrap_or(s.len());
    (&s[..end], s[end..].trim_start())
}

impl AutoCmds {
    /// `:augroup {name}` / `:augroup END` / `:augroup! {name}`.
    pub fn augroup(&mut self, name: &str, bang: bool) {
        if bang {
            self.cmds.retain(|c| c.group != name);
            self.groups.retain(|g| g != name);
        } else if name.eq_ignore_ascii_case("end") {
            self.current.clear();
        } else {
            if !self.groups.iter().any(|g| g == name) {
                self.groups.push(name.to_string());
            }
            self.current = name.to_string();
        }
    }

    /// `:autocmd[!] [group] {events} {patterns} [++once] [++nested] {cmd}`.
    /// With `!` what matches is removed first; without a command nothing
    /// is added. Returns a listing when there is neither.
    pub fn define(&mut self, arg: &str, bang: bool) -> Result<Option<String>, String> {
        let (mut first, mut rest) = word(arg);
        let group = if self.groups.iter().any(|g| g == first) {
            let g = first.to_string();
            (first, rest) = word(rest);
            g
        } else {
            self.current.clone()
        };
        let events: Vec<Event> = if first.is_empty() || first == "*" { Vec::new() } else { first.split(',').map(Event::parse).collect::<Result<_, _>>()? };
        let (pats, mut cmd) = word(rest);
        let mut once = false;
        while let Some(r) = cmd.strip_prefix("++") {
            let (flag, r) = word(r);
            match flag {
                "once" => once = true,
                "nested" => {}
                _ => return Err(format!("E474: Invalid argument: ++{flag}")),
            }
            cmd = r;
        }
        let pats = split_patterns(pats);
        if bang {
            self.cmds.retain(|c| !(c.group == group && (events.is_empty() || events.contains(&c.event)) && (pats.is_empty() || pats.contains(&c.pat.0.as_str()))));
        }
        if cmd.is_empty() {
            if bang {
                return Ok(None);
            }
            let rows: Vec<String> = self
                .cmds
                .iter()
                .filter(|c| (events.is_empty() || events.contains(&c.event)) && (pats.is_empty() || pats.contains(&c.pat.0.as_str())))
                .map(|c| format!("{:<10} {:<12} {}", c.event.name(), c.pat.0, c.cmd))
                .collect();
            return Ok(Some(if rows.is_empty() { "No matching autocommands".into() } else { rows.join("\n") }));
        }
        if events.is_empty() || pats.is_empty() {
            return Err("E474: Invalid argument".into());
        }
        for &event in &events {
            for p in &pats {
                // A file type is matched as a whole, a file by its path.
                let re = if event == Event::FileType { glob(&p.replace('/', "\\/"))? } else { glob(p)? };
                self.cmds.push(AutoCmd { group: group.clone(), event, pat: (p.to_string(), re), cmd: cmd.to_string(), once });
            }
        }
        Ok(None)
    }

    /// The commands for `event` on `name` (a path, or a file type), in the
    /// order they were defined. `++once` ones are taken out.
    pub fn matching(&mut self, event: Event, name: &str) -> Vec<String> {
        let hit = |c: &AutoCmd| c.event == event && c.pat.1.is_match(name);
        let cmds = self.cmds.iter().filter(|c| hit(c)).map(|c| c.cmd.clone()).collect();
        self.cmds.retain(|c| !(c.once && hit(c)));
        cmds
    }

    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        let m = |p: &str, s: &str| glob(p).unwrap().is_match(s);
        assert!(m("*.yaml", "/a/b/c.yaml") && m("*.yaml", "c.yaml") && !m("*.yaml", "c.yaml.bak") && !m("*.yaml", "/a.yaml/c"));
        assert!(m("*.{yml,yaml}", "x.yml") && m("*.{yml,yaml}", "/p/x.yaml") && !m("*.{yml,yaml}", "x.y"));
        assert!(m("Makefile", "/src/Makefile") && !m("Makefile", "/src/GNUMakefile"));
        assert!(m("*/doc/*.txt", "/a/doc/b.txt") && !m("*/doc/*.txt", "/a/b.txt"));
        assert!(m("a?c.[ch]", "abc.h") && !m("a?c.[ch]", "abc.x") && m("a+b.c", "a+b.c") && !m("a.c", "abc"));
        assert_eq!(split_patterns("*.c,*.{h,hpp},,x"), ["*.c", "*.{h,hpp}", "x"]);
    }

    #[test]
    fn define_match_and_remove() {
        let mut a = AutoCmds::default();
        a.define("BufNewFile,BufRead *.yaml,*.yml setlocal ts=2 sw=2", false).unwrap();
        a.define("FileType c,cpp ++once setlocal noet", false).unwrap();
        a.augroup("mine", false);
        a.define("BufReadPost * set list", false).unwrap();
        a.augroup("END", false);
        assert_eq!(a.matching(Event::BufRead, "/x/a.yml"), ["setlocal ts=2 sw=2", "set list"]);
        assert_eq!(a.matching(Event::BufNewFile, "/x/a.yaml"), ["setlocal ts=2 sw=2"]);
        assert_eq!(a.matching(Event::BufNewFile, "/x/a.rs"), Vec::<String>::new());
        assert_eq!(a.matching(Event::FileType, "cpp"), ["setlocal noet"]);
        assert_eq!(a.matching(Event::FileType, "cpp"), Vec::<String>::new());
        assert_eq!(a.matching(Event::FileType, "c"), ["setlocal noet"]);
        // `autocmd!` in a group empties that group only; with an event and
        // a pattern, only those.
        a.define("mine", true).unwrap();
        assert_eq!(a.matching(Event::BufRead, "/x/a.yml"), ["setlocal ts=2 sw=2"]);
        a.define("BufRead *.yml", true).unwrap();
        assert_eq!(a.matching(Event::BufRead, "/x/a.yml"), Vec::<String>::new());
        assert_eq!(a.matching(Event::BufRead, "/x/a.yaml"), ["setlocal ts=2 sw=2"]);
        assert!(a.define("BufRead *.yaml", false).unwrap().unwrap().contains("BufRead    *.yaml       setlocal ts=2 sw=2"));
        a.define("", true).unwrap();
        assert!(a.is_empty());
        assert!(a.define("VimEnter * echo", false).unwrap_err().starts_with("E216"));
        assert!(a.define("BufRead *.c ++bogus x", false).is_err());
    }
}
