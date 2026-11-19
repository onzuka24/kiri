//! `:set` options.

pub struct Settings {
    pub number: bool,
    pub relativenumber: bool,
    pub tabstop: usize,
    pub shiftwidth: usize,
    pub expandtab: bool,
    pub autoindent: bool,
    pub smartindent: bool,
    pub ignorecase: bool,
    pub smartcase: bool,
    pub hlsearch: bool,
    pub incsearch: bool,
    pub wrapscan: bool,
    pub scrolloff: usize,
    pub syntax: bool,
    pub cursorline: bool,
    pub splitbelow: bool,
    pub splitright: bool,
    pub startofline: bool,
    pub wrap: bool,
    pub textwidth: usize,
    /// Keep the undo tree of a file across sessions.
    pub undofile: bool,
    /// Directory for the undo files (one directory, not a list).
    pub undodir: String,
    /// Wait this long (ms) for the rest of a mapping; without `timeout`, forever.
    pub timeout: bool,
    pub timeoutlen: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            number: true,
            relativenumber: false,
            tabstop: 8,
            shiftwidth: 4,
            expandtab: true,
            autoindent: true,
            smartindent: true,
            ignorecase: true,
            smartcase: true,
            hlsearch: true,
            incsearch: true,
            wrapscan: true,
            scrolloff: 3,
            syntax: true,
            cursorline: false,
            splitbelow: false,
            splitright: false,
            startofline: false,
            wrap: true,
            textwidth: 0,
            undofile: false,
            undodir: crate::undo::default_dir().to_string_lossy().into_owned(),
            timeout: true,
            timeoutlen: 1000,
        }
    }
}

enum Opt<'a> {
    Bool(&'a mut bool),
    Num(&'a mut usize),
    Str(&'a mut String),
}

impl Settings {
    fn opt(&mut self, name: &str) -> Option<(&'static str, Opt<'_>)> {
        Some(match name {
            "number" | "nu" => ("number", Opt::Bool(&mut self.number)),
            "relativenumber" | "rnu" => ("relativenumber", Opt::Bool(&mut self.relativenumber)),
            "tabstop" | "ts" => ("tabstop", Opt::Num(&mut self.tabstop)),
            "shiftwidth" | "sw" => ("shiftwidth", Opt::Num(&mut self.shiftwidth)),
            "expandtab" | "et" => ("expandtab", Opt::Bool(&mut self.expandtab)),
            "autoindent" | "ai" => ("autoindent", Opt::Bool(&mut self.autoindent)),
            "smartindent" | "si" => ("smartindent", Opt::Bool(&mut self.smartindent)),
            "ignorecase" | "ic" => ("ignorecase", Opt::Bool(&mut self.ignorecase)),
            "smartcase" | "scs" => ("smartcase", Opt::Bool(&mut self.smartcase)),
            "hlsearch" | "hls" => ("hlsearch", Opt::Bool(&mut self.hlsearch)),
            "incsearch" | "is" => ("incsearch", Opt::Bool(&mut self.incsearch)),
            "wrapscan" | "ws" => ("wrapscan", Opt::Bool(&mut self.wrapscan)),
            "scrolloff" | "so" => ("scrolloff", Opt::Num(&mut self.scrolloff)),
            "syntax" | "syn" => ("syntax", Opt::Bool(&mut self.syntax)),
            "cursorline" | "cul" => ("cursorline", Opt::Bool(&mut self.cursorline)),
            "splitbelow" | "sb" => ("splitbelow", Opt::Bool(&mut self.splitbelow)),
            "splitright" | "spr" => ("splitright", Opt::Bool(&mut self.splitright)),
            "startofline" | "sol" => ("startofline", Opt::Bool(&mut self.startofline)),
            "wrap" => ("wrap", Opt::Bool(&mut self.wrap)),
            "textwidth" | "tw" => ("textwidth", Opt::Num(&mut self.textwidth)),
            "undofile" | "udf" => ("undofile", Opt::Bool(&mut self.undofile)),
            "undodir" | "udir" => ("undodir", Opt::Str(&mut self.undodir)),
            "timeout" | "to" => ("timeout", Opt::Bool(&mut self.timeout)),
            "timeoutlen" | "tm" => ("timeoutlen", Opt::Num(&mut self.timeoutlen)),
            _ => return None,
        })
    }

    /// Apply `:set` arguments. Returns text to display (for `opt?`).
    pub fn apply(&mut self, args: &str) -> Result<Option<String>, String> {
        let mut shown = Vec::new();
        if args.trim().is_empty() || args.trim() == "all" {
            for n in ["number", "relativenumber", "tabstop", "shiftwidth", "expandtab", "autoindent", "smartindent", "ignorecase", "smartcase", "hlsearch", "incsearch", "wrapscan", "scrolloff", "syntax", "cursorline", "splitbelow", "splitright", "startofline", "wrap", "textwidth", "undofile", "undodir", "timeout", "timeoutlen"] {
                shown.push(self.show(n).unwrap());
            }
            return Ok(Some(shown.join("  ")));
        }
        for a in args.split_whitespace() {
            if a.starts_with('"') {
                break; // the rest of the line is a comment
            }
            if let Some((k, v)) = a.split_once('=') {
                let (_, o) = self.opt(k).ok_or_else(|| format!("E518: Unknown option: {k}"))?;
                match o {
                    Opt::Num(n) => *n = v.parse().map_err(|_| format!("E521: Number required after =: {a}"))?,
                    Opt::Str(s) => *s = v.to_string(),
                    Opt::Bool(_) => return Err(format!("E474: Invalid argument: {a}")),
                }
                continue;
            }
            if let Some(k) = a.strip_suffix('?') {
                shown.push(self.show(k).ok_or_else(|| format!("E518: Unknown option: {k}"))?);
                continue;
            }
            let (name, val) = if let Some(k) = a.strip_suffix('!') {
                (k, None)
            } else if let Some(k) = a.strip_prefix("inv") {
                (k, None)
            } else if let Some(k) = a.strip_prefix("no").filter(|k| self.opt_is_bool(k)) {
                (k, Some(false))
            } else {
                (a, Some(true))
            };
            let (_, o) = self.opt(name).ok_or_else(|| format!("E518: Unknown option: {name}"))?;
            match o {
                Opt::Bool(b) => *b = val.unwrap_or(!*b),
                Opt::Num(_) | Opt::Str(_) => shown.push(self.show(name).unwrap()),
            }
        }
        Ok(if shown.is_empty() { None } else { Some(shown.join("  ")) })
    }

    fn opt_is_bool(&mut self, name: &str) -> bool {
        matches!(self.opt(name), Some((_, Opt::Bool(_))))
    }

    fn show(&mut self, name: &str) -> Option<String> {
        let (full, o) = self.opt(name)?;
        Some(match o {
            Opt::Bool(b) => {
                if *b {
                    format!("  {full}")
                } else {
                    format!("no{full}")
                }
            }
            Opt::Num(n) => format!("  {full}={n}"),
            Opt::Str(s) => format!("  {full}={s}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set() {
        let mut s = Settings::default();
        s.apply("nonu ts=4 rnu").unwrap();
        assert!(!s.number && s.relativenumber && s.tabstop == 4);
        s.apply("nu! invrnu").unwrap();
        assert!(s.number && !s.relativenumber);
        assert!(s.apply("bogus").is_err());
        assert_eq!(s.apply("ts?").unwrap().unwrap().trim(), "tabstop=4");
        s.apply("udf undodir=~/.cache/undo").unwrap();
        assert!(s.undofile);
        assert_eq!(s.apply("udir?").unwrap().unwrap().trim(), "undodir=~/.cache/undo");
        assert!(s.apply("noundodir").is_err());
        s.apply("tm=300 noto \" a comment").unwrap();
        assert!(s.timeoutlen == 300 && !s.timeout);
    }
}
