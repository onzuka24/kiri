//! Quickfix (#16): a list of places to go through, as Vim has it. `:make`
//! runs 'makeprg' and reads its output with 'errorformat'; `:cnext`,
//! `:cprev`, `:cc` and the others go from entry to entry; `:copen` shows the
//! list in a window at the bottom. With 'lint' (kiri only), writing a file
//! runs its 'makeprg' on a thread of its own and the result replaces the
//! list when it is ready: neither writing nor typing waits for it.
//!
//! An 'errorformat' item becomes one regex (`compile`), tried on each line
//! of the output in order; a line that no item matches is an entry with
//! its text only (not "valid": `:cnext` passes it), as in Vim.
//!
//! The lines of the entries get signs in the sign column ('signcolumn'):
//! each buffer keeps its own (`Buffer::signs`), given again whenever the
//! list changes and when a file is opened.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use regex::Regex;

use crate::buffer::{self, Pos};
use crate::editor::{Editor, Mode};
use crate::window::{View, Window};

/// Neovim's default 'errorformat'.
pub const DEFAULT_EFM: &str = concat!(
    r#"%*[^"]"%f"%*\D%l: %m,"%f"%*\D%l: %m,%-Gg%\?make[%*\d]: *** [%f:%l:%m,%-Gg%\?make: *** [%f:%l:%m,"#,
    r#"%-G%f:%l: (Each undeclared identifier is reported only once,%-G%f:%l: for each function it appears in.),"#,
    r#"%-GIn file included from %f:%l:%c:,%-GIn file included from %f:%l:%c\,,%-GIn file included from %f:%l:%c,"#,
    r#"%-GIn file included from %f:%l,%-G%*[ ]from %f:%l:%c,%-G%*[ ]from %f:%l:,%-G%*[ ]from %f:%l\,,%-G%*[ ]from %f:%l,"#,
    r#"%f:%l:%c:%m,%f(%l):%m,%f:%l:%m,"%f"\, line %l%*\D%c%*[^ ] %m,"#,
    r#"%D%*\a[%*\d]: Entering directory %*[`']%f',%X%*\a[%*\d]: Leaving directory %*[`']%f',"#,
    r#"%D%*\a: Entering directory %*[`']%f',%X%*\a: Leaving directory %*[`']%f',%DMaking %*\a in %f,%f|%l| %m"#
);

/// Wakes the screen's loop when a result is ready on another thread.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// One entry of the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub path: Option<PathBuf>,
    /// From 1; 0 when there is none.
    pub line: usize,
    /// In bytes, from 1; 0 when there is none.
    pub col: usize,
    /// `%t`: `e`, `w`, ... (`'\0'` when there is none).
    pub kind: char,
    /// `%n`; 0 when there is none.
    pub nr: usize,
    pub text: String,
    /// An item of 'errorformat' matched the line.
    pub valid: bool,
}

/// The quickfix list, and what goes with it.
#[derive(Default)]
pub struct Quickfix {
    pub entries: Vec<Entry>,
    /// The current entry.
    pub idx: usize,
    /// `Buffer::id` of the buffer the list is shown in (`:copen`).
    buf: Option<usize>,
    /// The lint thread, made when 'lint' is first used.
    lint: Option<Lint>,
    /// The signs of the entries, by the real path of their file.
    signs: HashMap<PathBuf, Vec<buffer::Sign>>,
}

impl Quickfix {
    /// With no valid entry at all, every entry counts as one (Vim).
    fn usable(&self, i: usize) -> bool {
        self.entries[i].valid || !self.entries.iter().any(|e| e.valid)
    }
}

// ---- 'errorformat' ---------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sign {
    None,
    /// `%-`: the line is left out.
    Minus,
    /// `%+`: the whole line is the text.
    Plus,
}

/// One item of 'errorformat'.
struct Fmt {
    /// `%E`, `%C`, `%D`, ... (`'\0'` for none).
    prefix: char,
    sign: Sign,
    re: Regex,
    /// The conversion of each group of `re`: `f`, `l`, `c`, `t`, `n`, `m`.
    fields: Vec<char>,
}

/// The items of an option value: split at `,`, except `\,`.
fn split_items(efm: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut it = efm.chars();
    while let Some(c) = it.next() {
        let last = out.last_mut().expect("never empty");
        match c {
            '\\' => {
                last.push('\\');
                last.extend(it.next());
            }
            ',' => out.push(String::new()),
            c => last.push(c),
        }
    }
    out.retain(|s| !s.is_empty());
    out
}

/// A Vim character class (`\d`, `\a`, ...) as a Rust regex.
fn class(c: char) -> String {
    match c {
        'd' => r"\d",
        'D' => r"\D",
        's' => r"[ \t]",
        'S' => r"[^ \t]",
        'a' => "[A-Za-z]",
        'A' => "[^A-Za-z]",
        'w' => "[0-9A-Za-z_]",
        'W' => "[^0-9A-Za-z_]",
        'x' => "[0-9A-Fa-f]",
        'l' => "[a-z]",
        'u' => "[A-Z]",
        c => return regex::escape(&c.to_string()),
    }
    .to_string()
}

/// `[...]` from `c[*i]` (the `[`) on, as a Rust class; `*i` ends on `]`.
fn bracket(c: &[char], i: &mut usize) -> Result<String, String> {
    let mut out = String::from("[");
    *i += 1;
    if c.get(*i) == Some(&'^') {
        out.push('^');
        *i += 1;
    }
    let first = *i;
    loop {
        match c.get(*i) {
            None => return Err("E374: Missing ] in format string".into()),
            Some(']') if *i > first => break,
            Some('[') => out.push_str(r"\["),
            Some(&ch) => out.push(ch),
        }
        *i += 1;
    }
    out.push(']');
    Ok(out)
}

fn compile(item: &str) -> Result<Fmt, String> {
    let c: Vec<char> = item.chars().collect();
    let (mut sign, mut prefix, mut i) = (Sign::None, '\0', 0);
    if c.first() == Some(&'%') {
        let mut j = 1;
        match c.get(1) {
            Some('-') => (sign, j) = (Sign::Minus, 2),
            Some('+') => (sign, j) = (Sign::Plus, 2),
            _ => {}
        }
        match c.get(j) {
            Some(&p) if "DXAEWINCZGOPQ".contains(p) => (prefix, i) = (p, j + 1),
            Some(&p) if sign != Sign::None => return Err(format!("E376: Invalid %{p} in format string prefix")),
            _ => {}
        }
    }
    let mut re = String::from("^");
    let mut fields = Vec::new();
    while i < c.len() {
        match c[i] {
            '%' => {
                i += 1;
                let k = *c.get(i).ok_or("E377: Invalid % in format string")?;
                match k {
                    'f' | 'l' | 'c' | 'v' | 't' | 'n' | 'm' | 'r' | 'p' | 's' | 'o' | 'e' | 'k' => {
                        if k == 'f' && fields.contains(&'f') {
                            return Err("E372: Too many %f in format string".into());
                        }
                        fields.push(k);
                        re.push_str(match k {
                            // A file name may hold anything, up to what follows it.
                            'f' if i + 1 < c.len() => "(.+?)",
                            'f' | 'm' | 's' | 'o' => "(.+)",
                            't' => "(.)",
                            'r' => "(.*)",
                            'p' => r"([- \t.]*)",
                            _ => r"(\d+)",
                        });
                    }
                    // `%*\d`, `%*[^"]`: skip one or more of them.
                    '*' => {
                        i += 1;
                        match c.get(i) {
                            Some('[') => re.push_str(&bracket(&c, &mut i)?),
                            Some('\\') if i + 1 < c.len() => {
                                i += 1;
                                re.push_str(&class(c[i]));
                            }
                            _ => return Err("E377: Invalid %* in format string".into()),
                        }
                        re.push('+');
                    }
                    '[' => re.push_str(&bracket(&c, &mut i)?),
                    // `%.%#` is `.*`.
                    '.' | '^' | '$' => re.push(k),
                    '#' => re.push('*'),
                    '~' | '%' => re.push_str(&regex::escape(&k.to_string())),
                    // `%\?`: the regex item after the backslash.
                    '\\' => {
                        i += 1;
                        match c.get(i) {
                            Some('?' | '=') => re.push('?'),
                            Some('+') => re.push('+'),
                            Some('|') => re.push('|'),
                            Some('(') => re.push_str("(?:"),
                            Some(')') => re.push(')'),
                            Some(&x) => re.push_str(&class(x)),
                            None => re.push_str(r"\\"),
                        }
                    }
                    k => return Err(format!("E377: Invalid %{k} in format string")),
                }
            }
            '\\' => {
                i += 1;
                if let Some(&x) = c.get(i) {
                    re.push_str(&regex::escape(&x.to_string()));
                }
            }
            x => re.push_str(&regex::escape(&x.to_string())),
        }
        i += 1;
    }
    re.push('$');
    let re = Regex::new(&re).map_err(|e| format!("E383: Invalid 'errorformat': {e}"))?;
    Ok(Fmt { prefix, sign, re, fields })
}

/// Check an 'errorformat' value.
pub fn check(efm: &str) -> Result<(), String> {
    split_items(efm).iter().try_for_each(|s| compile(s).map(drop))
}

/// The entries `output` gives under 'errorformat' `efm`.
pub fn parse(output: &str, efm: &str) -> Result<Vec<Entry>, String> {
    // `%O`, `%P` and `%Q` (a stack of files) are not kept.
    let fmts: Vec<Fmt> = split_items(efm).iter().map(|s| compile(s)).filter(|f| !matches!(f, Ok(f) if "OPQ".contains(f.prefix))).collect::<Result<_, _>>()?;
    let mut out: Vec<Entry> = Vec::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    // A message of several lines (`%E` ... `%C` ... `%Z`) is going on.
    let mut multi = false;
    for line in output.lines() {
        let hit = fmts.iter().filter(|f| multi || !matches!(f.prefix, 'C' | 'Z')).find_map(|f| f.re.captures(line).map(|c| (f, c)));
        let Some((f, caps)) = hit else {
            multi = false;
            out.push(Entry { text: line.to_string(), ..Default::default() });
            continue;
        };
        let mut e = Entry { valid: true, ..Default::default() };
        for (k, field) in f.fields.iter().enumerate() {
            let Some(s) = caps.get(k + 1).map(|m| m.as_str()) else { continue };
            match field {
                'f' => e.path = Some(PathBuf::from(s)),
                'l' => e.line = s.parse().unwrap_or(0),
                'c' | 'v' => e.col = s.parse().unwrap_or(0),
                't' => e.kind = s.chars().next().unwrap_or('\0'),
                'n' => e.nr = s.parse().unwrap_or(0),
                'm' => e.text = s.to_string(),
                _ => {}
            }
        }
        if f.sign == Sign::Plus {
            e.text = line.to_string();
        }
        // A relative name is looked for in the directories `make` went into.
        if let Some(p) = e.path.as_mut().filter(|p| p.is_relative() && f.prefix != 'D') {
            if let Some(d) = dirs.iter().rev().find(|d| d.join(&*p).exists()) {
                *p = d.join(&*p);
            }
        }
        match f.prefix {
            'D' | 'X' => {
                if f.prefix == 'X' {
                    dirs.pop();
                } else if let Some(p) = e.path.take() {
                    let d = dirs.last().map_or(p.clone(), |top| top.join(&p));
                    dirs.push(d);
                }
                multi = false;
                out.push(Entry { text: line.to_string(), ..Default::default() });
                continue;
            }
            'C' | 'Z' => {
                multi = f.prefix == 'C';
                if f.sign == Sign::Minus {
                    continue;
                }
                let Some(last) = out.last_mut() else { continue };
                if !e.text.is_empty() {
                    last.text = format!("{}\n{}", last.text, e.text);
                }
                if last.line == 0 {
                    last.line = e.line;
                }
                if last.col == 0 {
                    last.col = e.col;
                }
                if last.path.is_none() {
                    last.path = e.path;
                }
                continue;
            }
            'G' => {
                multi = false;
                if f.sign != Sign::Minus {
                    out.push(Entry { text: line.to_string(), ..Default::default() });
                }
                continue;
            }
            p => {
                multi = "AEWIN".contains(p);
                if multi && e.kind == '\0' && p != 'A' {
                    e.kind = p.to_ascii_lowercase();
                }
            }
        }
        if f.sign != Sign::Minus {
            out.push(e);
        }
    }
    Ok(out)
}

// ---- how entries are shown ---------------------------------------------------

/// The type and number, as `:clist` shows them (Vim's `qf_types`).
fn types(e: &Entry) -> String {
    let p = match e.kind {
        'w' | 'W' => " warning".to_string(),
        'i' | 'I' => " info".to_string(),
        'n' | 'N' => " note".to_string(),
        'e' | 'E' => " error".to_string(),
        '\0' if e.nr > 0 => " error".to_string(),
        '\0' => String::new(),
        c => format!(" {c}"),
    };
    if e.nr > 0 {
        format!("{p} {:3}", e.nr)
    } else {
        p
    }
}

/// The file's name, relative to the working directory when it is under it.
fn name(e: &Entry) -> String {
    let Some(p) = &e.path else { return String::new() };
    let rel = std::env::current_dir().ok().and_then(|cwd| p.strip_prefix(cwd).ok().map(Path::to_path_buf));
    rel.unwrap_or_else(|| p.clone()).display().to_string()
}

/// `2 col 3`, or nothing without a line.
fn place(e: &Entry) -> String {
    match (e.line, e.col) {
        (0, _) => String::new(),
        (l, 0) => l.to_string(),
        (l, c) => format!("{l} col {c}"),
    }
}

/// The text on one line: the blanks before it are dropped (from a valid
/// entry), its line breaks become spaces.
fn text(e: &Entry) -> String {
    let t = if e.valid { e.text.trim_start_matches([' ', '\t']) } else { &e.text };
    t.replace('\n', " ")
}

/// Entry `i` (from 0) as `:clist` lists it.
fn list_line(i: usize, e: &Entry) -> String {
    let file = if e.path.is_some() { format!(" {}", name(e)) } else { String::new() };
    let at = if e.line > 0 { format!(":{}", place(e)) } else { String::new() };
    format!("{:2}{file}{at}{}: {}", i + 1, types(e), text(e))
}

/// An entry as the quickfix window shows it: `file|2 col 3 error| text`.
fn window_line(e: &Entry) -> String {
    format!("{}|{}{}| {}", name(e), place(e), types(e), text(e))
}

/// The sign of an entry: one without a type is an error (as `:clist`).
fn sign_kind(e: &Entry) -> char {
    match e.kind {
        '\0' | 'e' | 'E' => 'E',
        'w' | 'W' => 'W',
        _ => 'I',
    }
}

/// The key the signs of a file are kept by: its real path if it has one.
fn sign_key(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The signs of the valid entries with a line, by file: one per line, an
/// error before a warning before the rest, else the first entry.
fn signs(entries: &[Entry]) -> HashMap<PathBuf, Vec<buffer::Sign>> {
    let mut keys: HashMap<&Path, PathBuf> = HashMap::new();
    let mut out: HashMap<PathBuf, Vec<buffer::Sign>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        let Some(p) = e.path.as_deref().filter(|_| e.valid && e.line > 0) else { continue };
        let key = keys.entry(p).or_insert_with(|| sign_key(p)).clone();
        out.entry(key).or_default().push(buffer::Sign { line: e.line - 1, kind: sign_kind(e), entry: i });
    }
    for v in out.values_mut() {
        v.sort_by_key(|s| (s.line, "EWI".find(s.kind), s.entry));
        v.dedup_by_key(|s| s.line);
    }
    out
}

/// The byte column `col` (from 1) of `line` as a char index.
fn char_col(line: &str, col: usize) -> usize {
    line.char_indices().take_while(|&(b, _)| b < col.saturating_sub(1)).count()
}

// ---- running 'makeprg' ---------------------------------------------------

/// Run `cmd` through the shell: its output and its errors, as one text.
pub fn run(cmd: &str) -> Result<String, String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".into());
    let out = std::process::Command::new(shell)
        .arg("-c")
        .arg(format!("{cmd} 2>&1"))
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("E282: Cannot execute shell: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The command `:make {args}` runs: `$*` in 'makeprg' is the arguments
/// (else they go at the end), `%` the file's name (`\%` a `%`).
fn command(prg: &str, args: &str, file: Option<&str>) -> Result<String, String> {
    let full = if prg.contains("$*") {
        prg.replace("$*", args)
    } else if args.is_empty() {
        prg.to_string()
    } else {
        format!("{prg} {args}")
    };
    let mut out = String::new();
    let mut it = full.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if it.peek() == Some(&'%') => out.push(it.next().expect("peeked")),
            '%' => out.push_str(file.ok_or("E499: Empty file name for '%' or '#', only works with \":p:h\"")?),
            c => out.push(c),
        }
    }
    Ok(out)
}

struct Job {
    cmd: String,
    efm: String,
}

/// The lint thread: it takes the newest command, runs it, parses its
/// output and wakes the screen's loop.
struct Lint {
    jobs: Sender<Job>,
    done: Receiver<Result<Vec<Entry>, String>>,
}

impl Lint {
    fn start(wake: Option<Waker>) -> Lint {
        let (jobs, rx) = mpsc::channel::<Job>();
        let (tx, done) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(mut job) = rx.recv() {
                // Writes that came meanwhile: only the last one counts.
                while let Ok(j) = rx.try_recv() {
                    job = j;
                }
                let res = run(&job.cmd).and_then(|out| parse(&out, &job.efm));
                if tx.send(res).is_err() {
                    break;
                }
                if let Some(w) = &wake {
                    w();
                }
            }
        });
        Lint { jobs, done }
    }
}

// ---- the editor's side ------------------------------------------------------

impl Editor {
    /// 'makeprg' of buffer `i`: its own value, else the global one.
    fn makeprg(&self, i: usize) -> String {
        let own = &self.bufs[i].opt.makeprg;
        if own.is_empty() { &self.set.makeprg } else { own }.clone()
    }

    fn errorformat(&self, i: usize) -> String {
        let own = &self.bufs[i].opt.errorformat;
        if own.is_empty() { &self.set.errorformat } else { own }.clone()
    }

    fn make_command(&self, i: usize, args: &str) -> Result<String, String> {
        let file = self.bufs[i].path.as_ref().map(|p| p.display().to_string());
        command(&self.makeprg(i), args, file.as_deref())
    }

    /// The quickfix commands; `None` for any other command. They come
    /// before the range is parsed: what is before the name is a count.
    pub(crate) fn ex_quickfix(&mut self, count: &str, name: &str, after: &str) -> Option<Result<(), String>> {
        let is = |full: &str, min: usize| name.len() >= min && full.starts_with(name);
        let known = name == "cc" || ["cnext", "cNext", "cprevious", "crewind", "clist"].iter().any(|n| is(n, 2)) || is("cfirst", 4) || is("clast", 3) || is("copen", 4) || is("cclose", 3) || is("make", 3);
        if !known {
            return None;
        }
        let (bang, arg) = match after.strip_prefix('!') {
            Some(rest) => (true, rest.trim()),
            None => (false, after.trim()),
        };
        Some((|| {
            let count = if count.is_empty() { None } else { Some(count.parse::<usize>().map_err(|_| "E16: Invalid range".to_string())?) };
            // `:cc 3` as well as `:3cc`.
            let n = if arg.is_empty() || name.starts_with('m') { count } else { Some(arg.parse::<usize>().map_err(|_| format!("E488: Trailing characters: {arg}"))?) };
            if is("make", 3) {
                return self.make(arg, bang);
            }
            if is("copen", 4) {
                return self.qf_open(n);
            }
            if is("cclose", 3) {
                self.qf_close();
                return Ok(());
            }
            if self.qf.entries.is_empty() {
                return Err("E42: No Errors".into());
            }
            if is("clist", 2) {
                let lines: Vec<String> = (0..self.qf.entries.len()).filter(|&i| bang || self.qf.usable(i)).map(|i| list_line(i, &self.qf.entries[i])).collect();
                self.info(lines.join("\n") + "\nPress ENTER to continue");
                return Ok(());
            }
            let last = self.qf.entries.len();
            let idx = match name {
                "cc" => n.map_or(self.qf.idx, |n| n.clamp(1, last) - 1),
                _ if is("cfirst", 4) || is("crewind", 2) => n.unwrap_or(1).clamp(1, last) - 1,
                _ if is("clast", 3) => n.unwrap_or(last).clamp(1, last) - 1,
                _ => self.qf_step(n.unwrap_or(1), name.starts_with("cn"))?,
            };
            self.qf_goto(idx)
        })())
    }

    /// The entry `n` usable entries after (or before) the current one.
    /// Stops at the last one reached; fails if there is none at all.
    fn qf_step(&self, n: usize, forward: bool) -> Result<usize, String> {
        let qf = &self.qf;
        let mut idx = qf.idx;
        for k in 0..n.max(1) {
            let next = if forward { (idx + 1..qf.entries.len()).find(|&i| qf.usable(i)) } else { (0..idx).rev().find(|&i| qf.usable(i)) };
            match next {
                Some(i) => idx = i,
                None if k == 0 => return Err("E553: No more items".into()),
                None => break,
            }
        }
        Ok(idx)
    }

    /// Make entry `idx` the current one and go there: its file (a jump),
    /// its line and column.
    fn qf_goto(&mut self, idx: usize) -> Result<(), String> {
        self.qf.idx = idx;
        let e = self.qf.entries[idx].clone();
        let n = self.qf.entries.len();
        if self.qf.usable(idx) && (e.path.is_some() || e.line > 0) {
            self.qf_leave_window()?;
            match &e.path {
                Some(p) => match self.bufs.iter().position(|b| b.path.as_deref().is_some_and(|q| crate::editor::same_file(q, p))) {
                    Some(i) if i == self.cur => self.set_pcmark(),
                    Some(i) => self.switch_buffer(i),
                    // `open` makes the jump.
                    None => self.open(p)?,
                },
                None => self.set_pcmark(),
            }
        }
        // Its line if it has one; its column, else the first non-blank
        // (also for an entry without a place, as in Neovim).
        if !self.qf_here() {
            let b = self.bufm();
            let l = if e.line > 0 { (e.line - 1).min(b.last_line()) } else { b.cursor.line };
            let col = if e.col > 0 && e.line > 0 { char_col(&b.line_string(l), e.col) } else { b.first_non_blank(l) };
            b.cursor = Pos::new(l, col.min(b.line_len(l).saturating_sub(1)));
        }
        self.qf_show_current();
        self.info(format!("({} of {n}){}: {}", idx + 1, types(&e), text(&e)));
        Ok(())
    }

    /// `:make[!] [args]`: run 'makeprg', fill the list from its output and
    /// go to the first error (not with `!`).
    fn make(&mut self, args: &str, bang: bool) -> Result<(), String> {
        let cmd = self.make_command(self.cur, args)?;
        let efm = self.errorformat(self.cur);
        check(&efm)?;
        let out = run(&cmd)?;
        self.qf_set(parse(&out, &efm)?);
        if !bang && !self.qf.entries.is_empty() {
            return self.qf_goto(self.qf.idx);
        }
        if !out.trim().is_empty() {
            self.info(out.trim_end().to_string() + "\nPress ENTER to continue");
        }
        Ok(())
    }

    /// A new list: its current entry is the first valid one.
    fn qf_set(&mut self, entries: Vec<Entry>) {
        self.qf.idx = entries.iter().position(|e| e.valid).unwrap_or(0);
        self.qf.entries = entries;
        self.qf.signs = signs(&self.qf.entries);
        for i in 0..self.bufs.len() {
            self.bufs[i].signs = self.qf_signs(self.bufs[i].path.as_deref());
        }
        if let Some(bi) = self.qf_buffer_index() {
            self.qf_fill(bi);
            self.qf_show_current();
        }
        // The sign column may have come or gone: the text is narrower or wider.
        self.sync_layout();
    }

    /// The signs of the file `p` under the list (for a buffer being opened).
    pub(crate) fn qf_signs(&self, p: Option<&Path>) -> Vec<buffer::Sign> {
        if self.qf.signs.is_empty() {
            return Vec::new();
        }
        p.and_then(|p| self.qf.signs.get(&sign_key(p))).cloned().unwrap_or_default()
    }

    /// With 'lint', the cursor resting in Normal mode on a line with an
    /// entry shows the entry on the message line, unless another message
    /// is showing (kiri's own, as ALE does). Only with a screen (#52).
    pub(crate) fn lint_echo(&mut self) {
        if !self.set.lint || !self.has_screen || self.msg.is_some() || self.mode != Mode::Normal || !self.pending.is_empty() {
            return;
        }
        let b = self.buf();
        let Some(e) = b.signs.iter().find(|s| s.line == b.cursor.line).and_then(|s| self.qf.entries.get(s.entry)) else { return };
        let t = types(e);
        let m = if t.is_empty() { text(e) } else { format!("{}: {}", t.trim_start(), text(e)) };
        self.info(m);
    }

    /// The buffer the list is shown in, if it is still there.
    fn qf_buffer_index(&self) -> Option<usize> {
        let id = self.qf.buf?;
        self.bufs.iter().position(|b| b.id == id)
    }

    /// Write the list into buffer `bi`.
    fn qf_fill(&mut self, bi: usize) {
        let lines: Vec<String> = self.qf.entries.iter().map(window_line).collect();
        let b = &mut self.bufs[bi];
        b.set_rope(ropey::Rope::from_str(&lines.join("\n")));
        b.empty = lines.is_empty();
        b.mark_saved();
    }

    /// Whether the active window shows the list.
    pub(crate) fn qf_here(&self) -> bool {
        self.qf.buf.is_some() && self.qf.buf == Some(self.buf().id)
    }

    /// Put the cursor of the windows showing the list on the current entry.
    fn qf_show_current(&mut self) {
        let Some(bi) = self.qf_buffer_index() else { return };
        let line = self.qf.idx.min(self.bufs[bi].last_line());
        if self.cur == bi {
            self.bufm().cursor = Pos::new(line, 0);
        }
        let active = self.win;
        for w in self.wins.iter_mut().filter(|w| w.id != active && w.buf == bi) {
            w.view.cursor = Pos::new(line, 0);
        }
        self.sync_layout();
    }

    /// `:copen [height]`: the window of the list, at the bottom across the
    /// whole width (10 lines high, as in Neovim); to it if it is open.
    fn qf_open(&mut self, height: Option<usize>) -> Result<(), String> {
        let bi = match self.qf_buffer_index() {
            Some(bi) => bi,
            None => {
                let mut b = self.empty_buffer();
                b.scratch_name = Some("[Quickfix List]".into());
                b.set_filetype("qf");
                self.qf.buf = Some(b.id);
                self.bufs.push(b);
                self.bufs.len() - 1
            }
        };
        self.qf_fill(bi);
        let active = self.win;
        if self.cur != bi {
            if let Some(id) = self.wins.iter().find(|w| w.id != active && w.buf == bi).map(|w| w.id) {
                self.goto_win(id);
            } else {
                let id = self.next_win;
                // Less than half the screen when it is small; the status
                // line is the window's too.
                let h = height.unwrap_or(10).min(self.layout.size().1 / 2).max(1);
                self.layout.split_edge(id, false, true, h + 1)?;
                self.next_win += 1;
                self.save_view();
                let w = &self.wins[self.win_idx(self.win)];
                let (jumps, alt) = (w.jumps.clone(), w.alt);
                self.wins.push(Window { id, buf: bi, view: View::of(&self.bufs[bi]), jumps, alt, opt: self.set.win, scb_pos: 0 });
                self.prev_win = Some(self.win);
                self.win = id;
                self.load_view();
            }
        } else if let Some(h) = height {
            self.resize_window(false, h);
        }
        self.qf_show_current();
        Ok(())
    }

    /// `:cclose`: close the windows of the list in this tab page.
    fn qf_close(&mut self) {
        let Some(bi) = self.qf_buffer_index() else { return };
        let (active, cur) = (self.win, self.cur);
        let ids: Vec<usize> = self.wins.iter().filter(|w| if w.id == active { cur == bi } else { w.buf == bi }).map(|w| w.id).collect();
        for id in ids {
            // The last window stays (Neovim).
            let _ = self.close_window(id);
        }
    }

    /// From the window of the list, an entry opens in the window used
    /// before it, or another one (a new one if there is none).
    fn qf_leave_window(&mut self) -> Result<(), String> {
        if !self.qf_here() {
            return Ok(());
        }
        let bi = self.cur;
        let others: Vec<usize> = self.layout.ids().into_iter().filter(|&id| id != self.win && self.wins[self.win_idx(id)].buf != bi).collect();
        match self.prev_win.filter(|id| others.contains(id)).or(others.first().copied()) {
            Some(id) => self.goto_win(id),
            None => self.split_window(false, None, None)?,
        }
        Ok(())
    }

    /// `<CR>` in the window of the list: to the entry under the cursor.
    pub(crate) fn qf_enter(&mut self) {
        let idx = self.buf().cursor.line;
        if idx < self.qf.entries.len() {
            if let Err(e) = self.qf_goto(idx) {
                self.error(e);
            }
        }
    }

    /// Buffer `i` was written: with 'lint', its 'makeprg' runs on the lint
    /// thread (made now if it is the first time). Only with a screen: the
    /// automatic features are for the person at it (#52).
    pub(crate) fn lint_written(&mut self, i: usize) {
        if !self.set.lint || !self.has_screen {
            return;
        }
        let (Ok(cmd), efm) = (self.make_command(i, ""), self.errorformat(i)) else { return };
        let wake = self.waker.clone();
        let lint = self.qf.lint.get_or_insert_with(|| Lint::start(wake));
        let _ = lint.jobs.send(Job { cmd, efm });
    }

    /// Take what work on other threads has finished (the screen's loop
    /// calls it when woken): a lint result replaces the list.
    pub fn take_background(&mut self) {
        let Some(res) = self.qf.lint.as_ref().and_then(|l| l.done.try_iter().last()) else { return };
        match res {
            Ok(entries) => {
                let n = entries.iter().filter(|e| e.valid).count();
                self.qf_set(entries);
                self.info(match n {
                    0 => "lint: no problems".to_string(),
                    1 => "lint: 1 problem".to_string(),
                    n => format!("lint: {n} problems"),
                });
            }
            Err(e) => self.msg = Some((format!("lint: {e}"), true)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, line: usize, col: usize, text: &str) -> Entry {
        Entry { path: Some(path.into()), line, col, text: text.into(), valid: true, ..Default::default() }
    }

    #[test]
    fn errorformat() {
        let out = "a.txt:2:3: error: bad two\nsome noise line\na.txt:4: warning four\nb.txt:3:1:third in b\n";
        let es = parse(out, DEFAULT_EFM).unwrap();
        assert_eq!(es, [entry("a.txt", 2, 3, " error: bad two"), Entry { text: "some noise line".into(), ..Default::default() }, entry("a.txt", 4, 0, " warning four"), entry("b.txt", 3, 1, "third in b")]);
        let lines: Vec<String> = es.iter().enumerate().map(|(i, e)| list_line(i, e)).collect();
        assert_eq!(lines, [" 1 a.txt:2 col 3: error: bad two", " 2: some noise line", " 3 a.txt:4: warning four", " 4 b.txt:3 col 1: third in b"]);
        let lines: Vec<String> = es.iter().map(window_line).collect();
        assert_eq!(lines, ["a.txt|2 col 3| error: bad two", "|| some noise line", "a.txt|4| warning four", "b.txt|3 col 1| third in b"]);
        // `%t` and `%*[...]`; the first item that matches wins.
        let es = parse("a.txt:2:3: error: bad\nb.txt:1:2: w: x", "%f:%l:%c: %t%*[^:]: %m,%f:%l:%c:%m").unwrap();
        assert_eq!((es[0].kind, es[0].text.as_str(), es[1].kind, es[1].text.as_str()), ('e', "bad", '\0', " w: x"));
        assert_eq!(list_line(0, &es[0]), " 1 a.txt:2 col 3 error: bad");
        // Several lines, ignored lines, a type with a number.
        let es = parse("E a.txt 2\n  more\nend 5\nskip me\nx.c:1: W12 oops", "%EE %f %l,%C  %m,%Zend %c,%-Gskip%.%#,%f:%l: %t%n %m").unwrap();
        assert_eq!(es.len(), 2);
        assert_eq!((es[0].line, es[0].col, es[0].kind, es[0].text.as_str()), (2, 5, 'e', "\nmore"));
        assert_eq!(window_line(&es[0]), "a.txt|2 col 5 error|  more");
        assert_eq!(list_line(1, &es[1]), " 2 x.c:1 warning  12: oops");
        // `make` going into a directory: the names are looked for there.
        let dir = std::env::temp_dir().join(format!("kiri-qf-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("in.c"), "").unwrap();
        let out = format!("make: Entering directory '{}'\nin.c:3: x\nnot.c:4: y\nmake: Leaving directory '{}'\nin.c:5: z", dir.display(), dir.display());
        let es = parse(&out, DEFAULT_EFM).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let paths: Vec<Option<PathBuf>> = es.iter().map(|e| e.path.clone()).collect();
        assert_eq!(paths, [None, Some(dir.join("in.c")), Some("not.c".into()), None, Some("in.c".into())]);
        for bad in ["%f:%l:%f", "%f:%q", "%-Q%f%[a"] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn make_command() {
        assert_eq!(command("make", "", Some("a.c")).unwrap(), "make");
        assert_eq!(command("make", "-j2 %", Some("a.c")).unwrap(), "make -j2 a.c");
        assert_eq!(command("cc $* % \\%", "-O", Some("a.c")).unwrap(), "cc -O a.c %");
        assert!(command("lint %", "", None).unwrap_err().starts_with("E499"));
    }

    /// A directory with `a.txt`, `b.txt` and the output of a 'makeprg'.
    fn files(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kiri-qf-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n    four\nfive\n").unwrap();
        std::fs::write(dir.join("b.txt"), "alpha\nbeta\ngamma\n").unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        let out = format!("{}:2:3: error: bad two\nsome noise line\n{}:4: warning four\n{}:3:1:third in b\n{}:1:2: w: typed\n", a.display(), a.display(), b.display(), b.display());
        std::fs::write(dir.join("errors"), out).unwrap();
        dir
    }

    fn ed(dir: &Path) -> Editor {
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.open(&dir.join("a.txt")).unwrap();
        let cmd = format!("cat {}", dir.join("errors").display()).replace(' ', "\\ ");
        e.run_ex(&format!("set makeprg={cmd}"));
        e
    }

    /// The file and the cursor (line and column from 1), and the message.
    fn at(e: &Editor) -> (String, usize, usize, String) {
        let b = e.buf();
        let name = b.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        (name, b.cursor.line + 1, b.cursor.col + 1, e.msg.as_ref().map(|m| m.0.clone()).unwrap_or_default())
    }

    fn step(e: &mut Editor, cmd: &str) -> (String, usize, usize, String) {
        e.msg = None;
        e.run_ex(cmd);
        at(e)
    }

    /// The commands, as Neovim 0.12 does them (the same list there).
    #[test]
    fn commands() {
        let dir = files("cmds");
        let mut e = ed(&dir);
        let s = |f: &str, l: usize, c: usize, m: &str| (f.to_string(), l, c, m.to_string());
        assert_eq!(step(&mut e, "cnext"), s("a.txt", 1, 1, "E42: No Errors"));
        // `:make!` shows the output (not here: `:silent`).
        assert!(step(&mut e, "make!").3.ends_with("w: typed\nPress ENTER to continue"));
        assert_eq!(step(&mut e, "silent make!"), s("a.txt", 1, 1, ""));
        assert_eq!(e.qf.entries.len(), 5);
        assert_eq!(step(&mut e, "make"), s("a.txt", 2, 3, "(1 of 5): error: bad two"));
        // The invalid entry is passed; `^` of a line without a column.
        assert_eq!(step(&mut e, "cnext"), s("a.txt", 4, 5, "(3 of 5): warning four"));
        assert_eq!(step(&mut e, "cn"), s("b.txt", 3, 1, "(4 of 5): third in b"));
        assert_eq!(step(&mut e, "5cnext"), s("b.txt", 1, 2, "(5 of 5): w: typed"));
        assert_eq!(step(&mut e, "cnext"), s("b.txt", 1, 2, "E553: No more items"));
        assert_eq!(step(&mut e, "cprev"), s("b.txt", 3, 1, "(4 of 5): third in b"));
        // `:cc 2` makes the invalid entry current without moving.
        assert_eq!(step(&mut e, "cc 2"), s("b.txt", 3, 1, "(2 of 5): some noise line"));
        assert_eq!(step(&mut e, "cc 9"), s("b.txt", 1, 2, "(5 of 5): w: typed"));
        assert_eq!(step(&mut e, "cfirst"), s("a.txt", 2, 3, "(1 of 5): error: bad two"));
        assert_eq!(step(&mut e, "cNext"), s("a.txt", 2, 3, "E553: No more items"));
        assert_eq!(step(&mut e, "3cc"), s("a.txt", 4, 5, "(3 of 5): warning four"));
        assert_eq!(step(&mut e, "clast"), s("b.txt", 1, 2, "(5 of 5): w: typed"));
        assert_eq!(step(&mut e, "cc"), s("b.txt", 1, 2, "(5 of 5): w: typed"));
        let list = step(&mut e, "clist").3;
        assert!(list.starts_with(" 1 ") && list.contains("\n 3 ") && !list.contains("\n 2:"), "{list}");
        assert!(step(&mut e, "clist!").3.contains("\n 2: some noise line\n"));
        // Each entry was a jump: back through the files with `CTRL-O`.
        e.feed_str("<C-o>");
        assert_eq!(at(&e).0, "a.txt");
        // `:make!` keeps the place, the current entry is the first valid one.
        assert_eq!(step(&mut e, "silent make!"), s("a.txt", 4, 5, ""));
        assert_eq!(step(&mut e, "cc"), s("a.txt", 2, 3, "(1 of 5): error: bad two"));
        assert_eq!(step(&mut e, "cc x"), s("a.txt", 2, 3, "E488: Trailing characters: x"));
        // Without a valid entry each one counts; the cursor only goes to
        // the first non-blank.
        e.run_ex("set makeprg=echo\\ hello");
        assert_eq!(step(&mut e, "make"), s("a.txt", 2, 1, "(1 of 1): hello"));
        assert_eq!(step(&mut e, "cnext"), s("a.txt", 2, 1, "E553: No more items"));
        e.run_ex("set makeprg=true");
        assert_eq!(step(&mut e, "make"), s("a.txt", 2, 1, ""));
        assert_eq!(step(&mut e, "cc"), s("a.txt", 2, 1, "E42: No Errors"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 'makeprg' and 'errorformat' are global-local, as in Neovim.
    #[test]
    fn global_local_options() {
        let mut e = Editor::new();
        let show = |e: &mut Editor, cmd: &str| {
            e.run_ex(cmd);
            e.msg.as_ref().map(|m| m.0.trim().to_string()).unwrap_or_default()
        };
        assert_eq!(show(&mut e, "set mp?"), "makeprg=make");
        e.run_ex("setlocal makeprg=a");
        assert_eq!((e.buf().opt.makeprg.as_str(), e.set.makeprg.as_str(), e.makeprg(0)), ("a", "make", "a".to_string()));
        assert_eq!(show(&mut e, "set mp?"), "makeprg=a");
        e.run_ex("set makeprg=b");
        assert_eq!((e.buf().opt.makeprg.as_str(), e.makeprg(0)), ("", "b".to_string()));
        e.run_ex("setlocal makeprg=c");
        e.run_ex("setglobal makeprg=d");
        assert_eq!((e.makeprg(0), e.set.makeprg.as_str()), ("c".to_string(), "d"));
        // A new buffer has no value of its own.
        e.run_ex("enew");
        assert_eq!(e.makeprg(e.cur), "d");
        assert_eq!(show(&mut e, "set efm?"), format!("errorformat={DEFAULT_EFM}"));
        e.run_ex("setlocal efm=%f:%l:%m");
        assert_eq!(e.errorformat(e.cur), "%f:%l:%m");
    }

    /// `:copen` puts the list in a window across the bottom; `<CR>` there
    /// goes to the entry in the window used before.
    #[test]
    fn window() {
        let dir = files("win");
        let mut e = ed(&dir);
        e.resize(40, 30);
        e.run_ex("vsplit");
        e.run_ex("make!");
        e.run_ex("copen");
        assert!(e.qf_here());
        assert_eq!(e.buf().display_name(), "[Quickfix List]");
        assert_eq!(e.buf().line_string(1), "|| some noise line");
        assert_eq!(e.buf().cursor.line, 0);
        let r = e.win_rect(e.win);
        assert_eq!((r.x, r.w, r.text_h()), (0, 40, 10));
        // `:copen` again stays; `<CR>` on the fourth entry.
        e.run_ex("copen");
        assert_eq!(e.wins.len(), 3);
        e.feed_str("3j<CR>");
        assert_eq!(at(&e).0, "b.txt");
        assert!(!e.qf_here());
        // The window of the list follows the current entry.
        e.run_ex("cnext");
        let qw = e.wins.iter().find(|w| w.id != e.win && e.bufs[w.buf].scratch_name.is_some()).unwrap();
        assert_eq!(qw.view.cursor.line, 4);
        e.run_ex("cclose");
        assert_eq!(e.wins.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The signs: per buffer, one per line (an error wins), given to a file
    /// opened later, gone with the list. With 'lint', the entry of the
    /// cursor's line shows on the message line.
    #[test]
    fn signs_and_echo() {
        let dir = files("signs");
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        let out = format!("{0}:2:w:also two\n{0}:2:e:bad two\n{0}:4:w:four\n{0}:5:x:five\nnoise\n{1}:1:e:in b\n", a.display(), b.display());
        std::fs::write(dir.join("errors"), out).unwrap();
        let mut e = ed(&dir);
        e.run_ex("set efm=%f:%l:%t:%m");
        let signs = |e: &Editor| e.buf().signs.iter().map(|s| (s.line + 1, s.kind, s.entry)).collect::<Vec<_>>();
        assert_eq!(e.gutter_width(), 4);
        e.run_ex("silent make!");
        assert_eq!(signs(&e), [(2, 'E', 1), (4, 'W', 2), (5, 'I', 3)]);
        assert_eq!(e.gutter_width(), 6);
        e.run_ex(&format!("e {}", b.display()));
        assert_eq!(signs(&e), [(1, 'E', 5)]);
        e.run_ex("e #");
        // The message: only with 'lint' and a screen.
        e.has_screen = true;
        e.msg = None;
        e.feed_str("j");
        assert_eq!(e.msg, None);
        e.run_ex("silent! set lint");
        let msg = |e: &mut Editor, keys: &str| {
            e.feed_str(keys);
            e.msg.as_ref().map(|m| m.0.clone()).unwrap_or_default()
        };
        assert_eq!(msg(&mut e, "k"), "");
        assert_eq!(msg(&mut e, "j"), "error: bad two");
        assert_eq!(msg(&mut e, "l"), "error: bad two");
        assert_eq!(msg(&mut e, "j"), "");
        assert_eq!(msg(&mut e, "j"), "warning: four");
        assert_eq!(msg(&mut e, "j"), "x: five");
        // Another message is not covered.
        assert_eq!(msg(&mut e, ":set lint?<CR>").trim(), "lint");
        // A new list without entries takes the signs and the column away.
        e.run_ex("set makeprg=true");
        e.run_ex("silent make!");
        assert!(e.buf().signs.is_empty());
        assert_eq!(e.gutter_width(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 'lint': writing runs 'makeprg' on another thread; the result comes
    /// with a wake-up of the screen's loop.
    #[test]
    fn lint_on_write() {
        let dir = files("lint");
        let mut e = ed(&dir);
        e.has_screen = true;
        let (tx, rx) = mpsc::channel();
        e.waker = Some(Arc::new(move || {
            let _ = tx.send(());
        }));
        // Off by default: nothing runs.
        e.run_ex("w");
        assert!(e.qf.lint.is_none());
        e.run_ex("silent! set lint");
        e.run_ex("w");
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("lint woke the loop");
        e.take_background();
        assert_eq!(e.msg.as_ref().map(|m| m.0.as_str()), Some("lint: 4 problems"));
        assert_eq!(e.qf.entries.len(), 5);
        // The place did not change.
        assert_eq!((e.buf().cursor.line, e.qf.idx), (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
