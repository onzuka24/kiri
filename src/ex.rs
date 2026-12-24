//! Ex command line: addresses/ranges and command implementations.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::buffer::{Buffer, Pos};
use crate::editor::{same_file, Editor, Mode, Range};
use crate::key::Key;
use crate::autocmd::Event;
use crate::settings::{self, BufOpts, Options};
use crate::search;
use crate::undo::Step;

/// Every Ex command kiri takes, as the help names it (#94): the shortest
/// abbreviation, then the rest in brackets. Those of the features a build
/// leaves out are here too (the help is the same in every build).
/// `builtin::help`'s tests keep this list the same as the names the code
/// matches (`is("…", n)`, `builtin::GATED`, the mappings' commands) and
/// check that the help has a topic for each, in both languages.
pub const COMMANDS: &[&str] = &[
    "!", "&", "<", ">", "aug[roup]", "au[tocmd]", "b[uffer]", "bN[ext]", "bd[elete]", "bn[ext]", "bp[revious]", "buffers",
    "bw[ipeout]", "cc", "ccl[ose]", "cd", "cfir[st]", "changes", "checkt[ime]", "cla[st]", "cle[arjumps]", "cl[ist]",
    "clo[se]", "cN[ext]", "cn[ext]", "colo[rscheme]", "cope[n]", "co[py]", "cp[revious]", "cr[ewind]", "d[elete]",
    "delm[arks]", "diffg[et]", "diffo[ff]", "diffpu[t]", "difft[his]", "dif[fupdate]", "di[splay]", "ea[rlier]", "e[dit]",
    "ene[w]", "exi[t]", "f[ile]", "files", "filet[ype]", "fo[ld]", "foldc[lose]", "foldo[pen]", "g[lobal]", "h[elp]",
    "hi[ghlight]", "j[oin]", "ju[mps]", "lat[er]", "let", "ls", "lsp", "mak[e]", "marks", "m[ove]", "new", "noh[lsearch]",
    "norm[al]", "on[ly]", "pw[d]", "qa[ll]", "q[uit]", "quita[ll]", "r[ead]", "red[o]", "reg[isters]", "res[ize]",
    "sav[eas]", "se[t]", "setg[lobal]", "setl[ocal]", "sil[ent]", "sor[t]", "so[urce]", "sp[lit]", "s[ubstitute]",
    "sy[ntax]", "t", "tab", "tabN[ext]", "tabc[lose]", "tabe[dit]", "tabfir[st]", "tabl[ast]", "tabm[ove]", "tabnew",
    "tabn[ext]", "tabo[nly]", "tabp[revious]", "tabr[ewind]", "tabs", "u[ndo]", "up[date]", "vert[ical]", "v[global]",
    "vne[w]", "vs[plit]", "wa[ll]", "winc[md]", "wq", "wqa[ll]", "w[rite]", "xa[ll]", "x[it]", "y[ank]",
    // Mappings.
    "map", "no[remap]", "unm[ap]", "mapc[lear]", "nm[ap]", "nn[oremap]", "nun[map]", "nmapc[lear]", "vm[ap]", "vn[oremap]",
    "vu[nmap]", "vmapc[lear]", "xm[ap]", "xn[oremap]", "xu[nmap]", "xmapc[lear]", "om[ap]", "ono[remap]", "ou[nmap]",
    "omapc[lear]", "im[ap]", "ino[remap]", "iu[nmap]", "imapc[lear]", "cm[ap]", "cno[remap]", "cu[nmap]", "cmapc[lear]",
    // kiri's own.
    "Agent", "Agents", "BrainFog", "Buffers", "Claude", "ClaudeCode", "ClaudeCodeAdd", "ClaudeCodeDiffAccept", "ClaudeCodeDiffDeny", "ClaudeCodeSend", "Diagram", "Draw", "Ex[plore]", "Files", "Fog", "FogOfWar", "G", "Gaslight", "Gdiffsplit", "Ghostty",
    "GhosttyGridClose", "GhosttyLog", "GhosttyRun", "Git", "Gread", "Hub",
    "Gvdiffsplit", "Gwrite", "Lex[plore]", "Listen", "Preview", "Toggles",
];

pub fn expand_tilde(s: &str) -> String {
    if let Some(rest) = s.strip_prefix('~') {
        if rest.is_empty() || rest.starts_with('/') {
            if let Ok(h) = std::env::var("HOME") {
                return format!("{h}{rest}");
            }
        }
    }
    s.to_string()
}

fn expand_path(s: &str) -> PathBuf {
    PathBuf::from(expand_tilde(s))
}

/// Which values `:set`, `:setlocal` and `:setglobal` change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Both,
    Local,
    Global,
}

/// The arguments of `:set`: split at blanks, with `\ ` for a blank in a
/// value (`commentstring=--\ %s`). A `"` starts a comment.
fn set_args(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur: Option<String> = None;
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            ' ' | '\t' => out.extend(cur.take()),
            '"' if cur.is_none() => break,
            '\\' => cur.get_or_insert_with(String::new).push(it.next().unwrap_or('\\')),
            c => cur.get_or_insert_with(String::new).push(c),
        }
    }
    out.extend(cur);
    out
}

/// The value of a Vim string literal, as key notation: `"…"` (with `\\`,
/// `\"` and `\<Name>`) or `'…'` (with `''`).
fn string_literal(s: &str) -> Option<String> {
    let lt = |c: char| if c == '<' { "<lt>".to_string() } else { c.to_string() };
    let mut out = String::new();
    let mut it = s.chars().peekable();
    match it.next()? {
        '\'' => loop {
            match it.next()? {
                '\'' if it.peek() == Some(&'\'') => {
                    it.next();
                    out.push('\'');
                }
                '\'' => break,
                c => out.push_str(&lt(c)),
            }
        },
        '"' => loop {
            match it.next()? {
                '"' => break,
                '\\' => match it.next()? {
                    '<' => {
                        // `\<Space>`: keep the key notation.
                        out.push('<');
                        loop {
                            let c = it.next()?;
                            out.push(c);
                            if c == '>' {
                                break;
                            }
                        }
                    }
                    c => out.push_str(&lt(c)),
                },
                c => out.push_str(&lt(c)),
            }
        },
        _ => return None,
    }
    // Only a comment may follow.
    let rest: String = it.collect();
    (rest.trim().is_empty() || rest.trim_start().starts_with('"')).then_some(out)
}

pub fn run_shell(cmd: &str, input: Option<String>) -> Result<String, String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".into());
    let mut child = Command::new(shell)
        .arg("-c")
        .arg(cmd)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("E282: Cannot execute shell: {e}"))?;
    let writer = input.map(|inp| {
        let mut si = child.stdin.take().unwrap();
        std::thread::spawn(move || {
            let _ = si.write_all(inp.as_bytes());
        })
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if let Some(w) = writer {
        let _ = w.join();
    }
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() && stdout.is_empty() {
        return Err(format!("shell returned {}: {}", out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(stdout)
}

fn split_sub(s: &str) -> Result<(String, String, String), String> {
    let mut it = s.chars();
    let d = it.next().ok_or("E35: No previous regular expression")?;
    if d.is_alphanumeric() || d == '\\' || d == '"' || d == '|' || d == ' ' {
        return Err("E146: Regular expressions can't be delimited by letters".into());
    }
    let rest: Vec<char> = it.collect();
    let mut fields = vec![String::new()];
    let mut i = 0;
    while i < rest.len() {
        let c = rest[i];
        if c == '\\' && i + 1 < rest.len() {
            let f = fields.last_mut().unwrap();
            if rest[i + 1] == d {
                f.push(d);
            } else {
                f.push('\\');
                f.push(rest[i + 1]);
            }
            i += 2;
            continue;
        }
        if c == d && fields.len() < 3 {
            fields.push(String::new());
            i += 1;
            continue;
        }
        fields.last_mut().unwrap().push(c);
        i += 1;
    }
    let flags = fields.get(2).map(|f| f.trim().to_string()).unwrap_or_default();
    Ok((fields[0].clone(), fields.get(1).cloned().unwrap_or_default(), flags))
}

impl Editor {
    fn parse_addr(&mut self, c: &[char], i: &mut usize) -> Result<Option<usize>, String> {
        // A pattern in an address becomes the last search pattern and
        // direction (for `//`, `n`, `N`).
        let mut used_pat = None;
        let b = self.buf();
        let cur = b.cursor.line as isize;
        let last = b.last_line() as isize;
        let mut base: Option<isize> = None;
        match c.get(*i) {
            Some('.') => {
                *i += 1;
                base = Some(cur);
            }
            Some('$') => {
                *i += 1;
                base = Some(last);
            }
            Some(d) if d.is_ascii_digit() => {
                let mut n: isize = 0;
                while let Some(d) = c.get(*i).and_then(|c| c.to_digit(10)) {
                    n = n.saturating_mul(10).saturating_add(d as isize);
                    *i += 1;
                }
                base = Some(n - 1);
            }
            Some('\'') => {
                let m = *c.get(*i + 1).ok_or("E20: Mark not set")?;
                *i += 2;
                let p = self.mark(m).ok_or("E20: Mark not set")?;
                base = Some(p.line as isize);
            }
            Some(&d @ ('/' | '?')) => {
                let mut j = *i + 1;
                let mut pat = String::new();
                while j < c.len() && c[j] != d {
                    if c[j] == '\\' && c.get(j + 1) == Some(&d) {
                        j += 1;
                    }
                    pat.push(c[j]);
                    j += 1;
                }
                *i = (j + 1).min(c.len());
                let pat = if pat.is_empty() { self.last_search.clone().ok_or("E35: No previous regular expression")? } else { pat };
                let re = self.regex_for(&pat)?;
                let from = if d == '/' { Pos::new(cur as usize, b.line_len(cur as usize)) } else { Pos::new(cur as usize, 0) };
                let (p, _, _) = search::find(b, &re, from, d == '/', self.set.wrapscan).ok_or_else(|| format!("E486: Pattern not found: {pat}"))?;
                base = Some(p.line as isize);
                used_pat = Some((pat, d == '/'));
            }
            _ => {}
        }
        if let Some((pat, fwd)) = used_pat {
            self.last_search = Some(pat);
            self.last_search_fwd = fwd;
            self.hl_off = false;
        }
        loop {
            let sign = match c.get(*i) {
                Some('+') => 1,
                Some('-') => -1,
                _ => break,
            };
            *i += 1;
            let mut n: isize = 0;
            let mut has = false;
            while let Some(d) = c.get(*i).and_then(|c| c.to_digit(10)) {
                n = n * 10 + d as isize;
                *i += 1;
                has = true;
            }
            base = Some(base.unwrap_or(cur) + sign * if has { n } else { 1 });
        }
        Ok(base.map(|v| v.clamp(0, last) as usize))
    }

    fn parse_range(&mut self, c: &[char], i: &mut usize) -> Result<Option<(usize, usize)>, String> {
        if c.get(*i) == Some(&'%') {
            *i += 1;
            return Ok(Some((0, self.buf().last_line())));
        }
        let Some(a) = self.parse_addr(c, i)? else { return Ok(None) };
        if let Some(&sep @ (',' | ';')) = c.get(*i) {
            *i += 1;
            if sep == ';' {
                // `a;b`: the cursor moves to `a` before `b` is read.
                let b = self.bufm();
                b.cursor.line = a;
                b.cursor.col = b.cursor.col.min(b.line_len(a).saturating_sub(1));
            }
            let z = self.parse_addr(c, i)?.unwrap_or(a);
            return Ok(Some((a.min(z), a.max(z))));
        }
        Ok(Some((a, a)))
    }

    /// Execute one Ex command line (without undo bookkeeping; see `run_ex`).
    pub fn exec_ex(&mut self, input: &str) -> Result<(), String> {
        let s = input.trim_start_matches(|c: char| c == ':' || c.is_whitespace());
        if s.is_empty() || s.starts_with('"') {
            return Ok(());
        }
        // The commands for tab pages take a tab page number where others
        // take a line range (`:-tabnew`, `:$tabnext`).
        let (count, rest) = s.split_at(s.find(|c: char| !"+-$.0123456789".contains(c)).unwrap_or(s.len()));
        let (word, after) = rest.split_at(rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len()));
        if word.starts_with("tab") {
            // In the input line of a Ghostty grid's cell, the editing kiri's (#103).
            #[cfg(feature = "ghostty")]
            if let Some(res) = crate::builtin::grid::elsewhere(self, s) {
                return res;
            }
            if let Some(res) = self.ex_tab(count, word, after.trim_start_matches('!').trim()) {
                return res;
            }
        }
        // So do the quickfix commands (`:3cnext`, `:2cc`).
        #[cfg(feature = "quickfix")]
        if let Some(res) = self.ex_quickfix(count, word, after) {
            return res;
        }
        let c: Vec<char> = s.chars().collect();
        let mut i = 0;
        let range = self.parse_range(&c, &mut i)?;
        while i < c.len() && c[i] == ' ' {
            i += 1;
        }
        let st = i;
        if i < c.len() && c[i].is_ascii_alphabetic() {
            while i < c.len() && c[i].is_ascii_alphabetic() {
                i += 1;
            }
        } else if i < c.len() && "!<>&=".contains(c[i]) {
            let ch = c[i];
            i += 1;
            if ch == '<' || ch == '>' {
                while i < c.len() && c[i] == ch {
                    i += 1;
                }
            }
        }
        let name: String = c[st..i].iter().collect();
        let mut bang = false;
        if name != "!" && c.get(i) == Some(&'!') {
            bang = true;
            i += 1;
        }
        let raw: String = c[i..].iter().collect();
        let arg = raw.trim().to_string();
        let is = |full: &str, min: usize| name.len() >= min && full.starts_with(name.as_str());
        let cur_line = self.buf().cursor.line;
        let lines = range.unwrap_or((cur_line, cur_line));

        if let Some((modes, kind)) = crate::map::command(&name, bang) {
            if range.is_some() {
                return Err("E481: No range allowed".into());
            }
            // The right-hand side is taken as written (trailing blanks too).
            // `<buffer>` is the current buffer's (#129).
            let cur = self.cur;
            if let Some(list) = self.maps.run(&mut self.bufs[cur].maps, &modes, kind, raw.trim_start())? {
                self.info(list);
            }
            return Ok(());
        }
        if let Some(e) = crate::builtin::missing(&name) {
            return Err(e);
        }
        if is("Listen", 6) {
            let p = self.listen(Some(arg.trim()).filter(|a| !a.is_empty()))?;
            self.info(format!("listening on {}", p.display()));
            return Ok(());
        }
        #[cfg(feature = "finder")]
        match name.as_str() {
            "Files" => {
                let d = std::env::current_dir().map_err(|e| e.to_string())?;
                self.find_files(&d);
                return Ok(());
            }
            "Buffers" => {
                self.find_buffers();
                return Ok(());
            }
            _ => {}
        }
        #[cfg(feature = "diagram")]
        if name == "Diagram" {
            return self.diagram();
        }
        #[cfg(feature = "hub")]
        if let Some(res) = crate::builtin::hub::ex(self, &name, &arg) {
            return res;
        }
        #[cfg(feature = "draw")]
        if let Some(res) = crate::builtin::draw::ex(self, &name, &arg) {
            return res;
        }
        #[cfg(feature = "git")]
        if let Some(res) = crate::builtin::git::ex(self, &name, &arg) {
            return res;
        }
        #[cfg(feature = "gaslight")]
        if let Some(res) = crate::builtin::gaslight::ex(self, &name, &arg) {
            return res;
        }
        #[cfg(feature = "diff")]
        if let Some(res) = crate::builtin::diffview::ex(self, &name, bang, range, &arg) {
            return res;
        }
        if let Some(res) = crate::builtin::highlight::ex(self, &name, bang, &arg) {
            return res;
        }
        #[cfg(feature = "fogofwar")]
        if let Some(res) = crate::builtin::fogofwar::ex(self, &name, range, &arg) {
            return res;
        }
        #[cfg(feature = "brainfog")]
        if let Some(res) = crate::builtin::brainfog::ex(self, &name) {
            return res;
        }
        #[cfg(feature = "preview")]
        if let Some(res) = crate::builtin::preview::ex(self, &name, &arg) {
            return res;
        }
        #[cfg(feature = "toggles")]
        if let Some(res) = crate::builtin::toggles::ex(self, &name, &arg) {
            return res;
        }
        #[cfg(feature = "ghostty")]
        if let Some(res) = crate::builtin::ghostty::ex(self, &name, range, &arg) {
            return res;
        }
        #[cfg(feature = "claude")]
        if let Some(res) = crate::builtin::claude::ex(self, &name, range, &arg) {
            return res;
        }
        #[cfg(feature = "lsp")]
        if let Some(res) = crate::builtin::lsp::ex(self, &name, &arg) {
            return res;
        }
        if is("silent", 3) {
            // `:silent! {cmd}`: no message, and no error either (what the
            // kirirc uses for options only one of kiri and Neovim knows).
            let saved = self.msg.clone();
            let res = self.exec_ex(&raw);
            if bang || (res.is_ok() && !matches!(self.msg, Some((_, true)))) {
                self.msg = saved;
            }
            if bang {
                self.beeped = false;
                return Ok(());
            }
            return res;
        }
        if name == "let" {
            return self.ex_let(&arg);
        }
        if is("source", 2) {
            if arg.is_empty() {
                return Err("E471: Argument required".into());
            }
            return self.source(&expand_path(&arg));
        }

        if name.is_empty() {
            if let Some((_, z)) = range {
                // Not a jump in Neovim: `''` and the jump list stay.
                let want = self.buf().want(self.buf().opt.tabstop);
                self.begin_line_sol(z, want);
            }
            return Ok(());
        }

        if is("wqall", 3) || is("xall", 2) {
            self.write_all()?;
            self.quit = true;
        } else if is("wall", 2) {
            self.write_all()?;
        } else if is("wq", 2) {
            self.write(None, &arg, bang)?;
            self.quit_window(bang)?;
        } else if is("xit", 1) || is("exit", 3) {
            if self.buf().modified() || !arg.is_empty() {
                self.write(None, &arg, bang)?;
            }
            self.quit_window(bang)?;
        } else if is("update", 2) {
            if self.buf().modified() {
                self.write(None, &arg, bang)?;
            }
        } else if is("write", 1) {
            if let Some(cmd) = arg.strip_prefix('!') {
                let (a, z) = range.unwrap_or((0, self.buf().last_line()));
                let text = self.range_reg(Range::Lines(a, z)).text;
                let out = run_shell(cmd, Some(text))?;
                self.info(out.trim_end().to_string());
            } else {
                self.write(range, &arg, bang)?;
            }
        } else if is("saveas", 3) {
            if arg.is_empty() {
                return Err("E471: Argument required".into());
            }
            let p = expand_path(&arg);
            // Without a name, or under its own name, `write` does it all.
            let own = self.buf().path.as_ref().is_none_or(|q| same_file(q, &p));
            self.write(None, &arg, bang)?;
            if !own {
                self.bufm().set_path(p);
                self.written(self.cur);
            }
        } else if is("qall", 2) || is("quitall", 5) {
            if !bang {
                if let Some(b) = self.bufs.iter().find(|b| b.modified()) {
                    return Err(format!("E37: No write since last change for buffer \"{}\" (add ! to override)", b.display_name()));
                }
            }
            self.quit = true;
        } else if is("quit", 1) {
            self.quit_window(bang)?;
        } else if is("close", 3) {
            self.close_window(self.win)?;
        } else if is("only", 2) {
            self.only_window();
        } else if is("split", 2) || is("vsplit", 2) {
            self.split_window(self.ex_vertical || name.starts_with('v'), None, None)?;
            if !arg.is_empty() {
                self.open(&expand_path(&arg))?;
            }
        } else if is("new", 3) || is("vnew", 3) {
            self.bufs.push(self.empty_buffer());
            let i = self.bufs.len() - 1;
            if let Err(e) = self.split_window(self.ex_vertical || name.starts_with('v'), Some(i), None) {
                self.bufs.pop();
                return Err(e);
            }
            if !arg.is_empty() {
                self.open(&expand_path(&arg))?;
            }
        } else if is("resize", 3) {
            let vertical = self.ex_vertical;
            let r = self.win_rect(self.win);
            let cur = if vertical { r.text_w() } else { r.text_h() };
            let n = |s: &str| s.parse::<usize>().map_err(|_| format!("E475: Invalid argument: {arg}"));
            let size = match arg.as_bytes().first() {
                None => usize::MAX,
                Some(b'+') => cur + n(&arg[1..])?,
                Some(b'-') => cur.saturating_sub(n(&arg[1..])?),
                _ => n(&arg)?,
            };
            self.resize_window(vertical, size);
        } else if is("vertical", 4) {
            self.ex_vertical = true;
            let r = self.exec_ex(&arg);
            self.ex_vertical = false;
            r?;
        } else if is("wincmd", 4) {
            let mut it = arg.chars();
            let c = it.next().ok_or("E471: Argument required")?;
            if it.next().is_some() {
                return Err("E474: Invalid argument".into());
            }
            self.wincmd(c, None)?;
        } else if is("enew", 3) {
            self.bufs.push(self.empty_buffer());
            self.switch_buffer(self.bufs.len() - 1);
        } else if is("edit", 1) {
            self.edit(&arg, bang)?;
        } else if cfg!(feature = "explorer") && (is("Explore", 2) || is("Lexplore", 3)) {
            #[cfg(feature = "explorer")]
            {
                let res = if name.starts_with('E') { self.ex_explore(&arg) } else { self.ex_lexplore(&arg) };
                res?;
            }
        } else if is("bnext", 2) {
            let n = self.bufs.len();
            self.switch_buffer((self.cur + 1) % n);
        } else if is("bprevious", 2) || is("bNext", 2) {
            let n = self.bufs.len();
            self.switch_buffer((self.cur + n - 1) % n);
        } else if is("bdelete", 2) || is("bwipeout", 2) {
            if self.buf().modified() && !bang {
                return Err(format!("E89: No write since last change for buffer \"{}\" (add ! to override)", self.buf().display_name()));
            }
            self.delete_buffer(self.cur);
        } else if is("buffers", 7) || is("ls", 2) || is("files", 5) {
            let list: Vec<String> = self
                .bufs
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    format!(
                        "{:>3} {}{} \"{}\" line {}",
                        i + 1,
                        if i == self.cur { "%a" } else { "  " },
                        if b.modified() { " +" } else { "  " },
                        b.display_name(),
                        b.cursor.line + 1
                    )
                })
                .collect();
            self.info(list.join("\n") + "\nPress ENTER to continue");
        } else if is("buffer", 1) {
            // A number, `#`, `%` or nothing (the current one), else a name.
            let i = match arg.as_str() {
                "" | "%" => self.cur,
                "#" => self.alt_buffer()?,
                a if a.bytes().all(|c| c.is_ascii_digit()) => {
                    let n: usize = a.parse().map_err(|_| format!("E86: Buffer {a} does not exist"))?;
                    if n == 0 || n > self.bufs.len() {
                        return Err(format!("E86: Buffer {n} does not exist"));
                    }
                    n - 1
                }
                a => self.buffer_named(a)?,
            };
            if i != self.cur {
                self.switch_buffer(i);
            }
        } else if is("set", 2) {
            self.ex_set(&raw, Scope::Both)?;
        } else if is("setlocal", 4) {
            self.ex_set(&raw, Scope::Local)?;
        } else if is("setglobal", 4) {
            self.ex_set(&raw, Scope::Global)?;
        } else if is("autocmd", 2) {
            if let Some(list) = self.autocmds.define(raw.trim_start(), bang)? {
                self.info(list);
            }
        } else if is("augroup", 3) {
            self.autocmds.augroup(&arg, bang);
        } else if is("filetype", 5) {
            // Accepted for a kirirc shared with Neovim: the file type
            // always comes from the file name.
        } else if is("syntax", 2) {
            match arg.as_str() {
                "on" | "enable" => self.set.syntax = true,
                "off" => self.set.syntax = false,
                _ => return Err(format!("E410: Invalid :syntax subcommand: {arg}")),
            }
        } else if is("nohlsearch", 3) {
            self.hl_off = true;
        } else if is("global", 1) || is("vglobal", 1) {
            let r = range.unwrap_or((0, self.buf().last_line()));
            self.global(r, raw.trim_start(), bang || name.starts_with('v'))?;
        } else if is("substitute", 1) || name == "&" {
            self.substitute(lines, raw.trim_start(), name == "&")?;
        } else if is("delete", 1) {
            // `:d`, `:>` and `:<` are jumps (Vim's `ex_operators`).
            self.set_pcmark();
            let reg = arg.chars().next();
            let r = Range::Lines(lines.0, lines.1);
            let rg = self.range_reg(r);
            self.regs.delete(reg, rg);
            self.delete_range(r);
        } else if is("yank", 1) {
            let reg = arg.chars().next();
            let rg = self.range_reg(Range::Lines(lines.0, lines.1));
            self.regs.yank(reg, rg);
        } else if is("join", 1) {
            let (a, z) = lines;
            let n = if range.is_some() && z > a { z - a + 1 } else { 2 };
            self.join_lines(a, n, !bang);
            // Unlike `J`, `:join` leaves the cursor on the first non-blank.
            let b = self.bufm();
            b.cursor = Pos::new(a, b.first_non_blank(a));
        } else if is("fold", 2) {
            self.fold_create(lines.0, lines.1);
        } else if is("foldopen", 5) || is("foldclose", 5) {
            self.fold_open_range(lines.0, lines.1, name.starts_with("foldo"), bang);
        } else if name.starts_with('>') || name.starts_with('<') {
            self.set_pcmark();
            let v = self.buf().version;
            self.shift_lines(lines.0, lines.1, name.starts_with('>'), name.len());
            // Shifting empty lines changes nothing, but it is an undo step (Vim).
            if self.buf().version == v {
                self.bufm().touch();
            }
            // Like Vim, `:>` leaves the cursor on the last line of the range.
            let b = self.bufm();
            b.cursor = Pos::new(lines.1, b.first_non_blank(lines.1));
        } else if is("normal", 4) {
            // `:normal!` runs the keys without mappings.
            // Blanks before the keys are not part of them (`:h :normal`).
            let keys = raw.trim_start().to_string();
            self.ex_normal(range, &keys, !bang);
        } else if is("sort", 3) {
            let r = range.unwrap_or((0, self.buf().last_line()));
            self.sort(r, bang, &arg);
        } else if is("read", 1) {
            self.read(&arg)?;
        } else if name == "!" {
            self.bang(range, &raw)?;
        } else if is("registers", 3) || is("display", 2) {
            let mut out = vec!["Type Name Content".to_string()];
            for (k, r) in self.regs.list() {
                let t: String = r.text.replace('\n', "^J").replace('\t', "^I").chars().take(self.width.saturating_sub(10)).collect();
                out.push(format!("  {}  \"{k}   {t}", if r.linewise { 'l' } else { 'c' }));
            }
            self.info(out.join("\n") + "\nPress ENTER to continue");
        } else if is("jumps", 2) {
            self.list_jumps();
        } else if is("clearjumps", 3) {
            *self.jumplist() = Default::default();
        } else if is("delmarks", 4) {
            // A `"` starts a comment (Neovim).
            let arg = arg.split('"').next().unwrap_or_default().trim();
            if bang {
                if !arg.is_empty() {
                    return Err("E474: Invalid argument".into());
                }
                self.bufm().marks.retain(|m, _| !m.is_ascii_lowercase());
            } else if arg.is_empty() {
                return Err("E471: Argument required".into());
            } else {
                self.delmarks(arg)?;
            }
        } else if is("marks", 5) {
            self.list_marks(&arg)?;
        } else if is("pwd", 2) {
            let d = std::env::current_dir().map_err(|e| e.to_string())?;
            self.info(d.display().to_string());
        } else if is("cd", 2) {
            let target = if arg.is_empty() { std::env::var("HOME").unwrap_or_default() } else { expand_tilde(&arg) };
            std::env::set_current_dir(&target).map_err(|e| format!("E344: Can't find directory \"{target}\": {e}"))?;
        } else if is("help", 1) {
            // (Without the feature, `builtin::missing` said so before.)
            #[cfg(feature = "help")]
            crate::builtin::help::ex(self, &arg)?;
        } else if is("syntax", 2) {
            match arg.as_str() {
                "on" | "enable" | "" => self.set.syntax = true,
                "off" => self.set.syntax = false,
                _ => return Err(format!("E28: No such highlight group name: {arg}")),
            }
        } else if is("undo", 1) {
            self.undo_managed = true;
            if arg.is_empty() {
                self.undo_run(&[Step::Undo], true);
            } else {
                // `:undo N`: to the state after change N (0: the original).
                let n: u64 = arg.parse().map_err(|_| format!("E474: Invalid argument: {arg}"))?;
                let Some(steps) = self.buf().undo.path_to(n).filter(|_| !self.buf().undo.is_empty()).or((n == 0).then(Vec::new)) else {
                    return Err(format!("E830: Undo number {n} not found"));
                };
                if !steps.is_empty() {
                    let older = n < self.buf().undo.seq().0;
                    self.undo_run(&steps, older);
                }
            }
        } else if is("redo", 3) {
            self.undo_managed = true;
            self.undo_run(&[Step::Redo(None)], false);
        } else if is("earlier", 2) || is("later", 3) {
            // `:earlier {N}`, `{N}s`, `{N}m`, `{N}h`, `{N}d`, `{N}f`.
            self.undo_managed = true;
            let older = name.starts_with('e');
            let digits = arg.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let n: i64 = if digits.is_empty() { 1 } else { digits.parse().map_err(|_| format!("E475: Invalid argument: {arg}"))? };
            let n = if older { -n } else { n };
            let tree = &self.buf().undo;
            let seq = match &arg[digits.len()..] {
                "" => tree.seq_by_count(n),
                "s" => tree.seq_by_time(n),
                "m" => tree.seq_by_time(n.saturating_mul(60)),
                "h" => tree.seq_by_time(n.saturating_mul(3600)),
                "d" => tree.seq_by_time(n.saturating_mul(86_400)),
                "f" => tree.seq_by_write(n),
                _ => return Err(format!("E475: Invalid argument: {arg}")),
            };
            self.undo_goto(seq, older);
        } else if is("copy", 2) || name == "t" {
            self.copy_move(lines, &arg, false)?;
        } else if is("move", 1) {
            self.copy_move(lines, &arg, true)?;
        } else if is("file", 1) {
            if !arg.is_empty() {
                self.bufm().set_path(expand_path(&arg));
            }
            self.file_info();
        } else {
            return Err(format!("E492: Not an editor command: {s}"));
        }
        Ok(())
    }

    /// `:delmarks {marks}`: marks and ranges of them (`a-d`), blanks between.
    /// Like Neovim, the marks before a bad one are deleted.
    fn delmarks(&mut self, arg: &str) -> Result<(), String> {
        let c: Vec<char> = arg.chars().collect();
        let class = |m: char| (m.is_ascii_lowercase(), m.is_ascii_uppercase(), m.is_ascii_digit());
        let mut i = 0;
        while i < c.len() {
            let bad = || format!("E475: Invalid argument: {}", c[i..].iter().collect::<String>());
            let m = c[i];
            if m.is_ascii_alphanumeric() {
                let mut to = m;
                if c.get(i + 1) == Some(&'-') {
                    to = c.get(i + 2).copied().filter(|&t| t >= m && class(t) == class(m)).ok_or_else(bad)?;
                    i += 2;
                }
                self.bufm().marks.retain(|k, _| !(m..=to).contains(k));
                self.file_marks.retain(|k, _| !(m..=to).contains(k));
            } else if m == '<' || m == '>' {
                self.bufm().marks.remove(&m);
            } else if !" ^.[]".contains(m) {
                // Marks kiri does not keep yet are accepted, `'` is not.
                return Err(bad());
            }
            i += 1;
        }
        Ok(())
    }

    /// `:marks [{marks}]`, in Neovim's order and columns (the column in
    /// bytes, the text without its indent).
    fn list_marks(&mut self, arg: &str) -> Result<(), String> {
        let mut out = vec!["mark line  col file/text".to_string()];
        let names = std::iter::once('\'').chain('a'..='z').chain('A'..='Z').chain(['<', '>']);
        for m in names.filter(|m| arg.is_empty() || arg.contains(*m)) {
            // A file mark in another file shows the file's name.
            if let Some(fm) = self.file_marks.get(&m).filter(|_| self.file_mark_elsewhere(m)) {
                let name = match self.bufs.iter().find(|b| b.id == fm.buf) {
                    Some(b) => b.display_name(),
                    None => fm.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
                };
                out.push(format!(" {m} {:>6} {:>4} {name}", fm.pos.line + 1, fm.pos.col));
                continue;
            }
            let Some(p) = self.mark(m) else { continue };
            let line = self.buf().line_string(p.line);
            let col: usize = line.chars().take(p.col).map(char::len_utf8).sum();
            let text: String = line.trim_start_matches([' ', '\t']).replace('\t', "^I").chars().take(self.width.saturating_sub(20)).collect();
            out.push(format!(" {m} {:>6} {col:>4} {text}", p.line + 1));
        }
        if out.len() == 1 {
            return Err(format!("E283: No marks matching \"{arg}\""));
        }
        self.info(out.join("\n") + "\nPress ENTER to continue");
        Ok(())
    }

    pub(crate) fn check_quit(&mut self, bang: bool) -> Result<(), String> {
        if !bang {
            if self.buf().modified() {
                return Err("E37: No write since last change (add ! to override)".into());
            }
            if let Some(b) = self.bufs.iter().find(|b| b.modified()) {
                return Err(format!("E162: No write since last change for buffer \"{}\"", b.display_name()));
            }
        }
        self.quit = true;
        Ok(())
    }

    fn write(&mut self, range: Option<(usize, usize)>, arg: &str, bang: bool) -> Result<(), String> {
        let path = if arg.is_empty() { self.buf().path.clone().ok_or("E32: No file name")? } else { expand_path(arg) };
        #[cfg(feature = "image")]
        if let Some(res) = crate::builtin::image::write(self.buf(), &path) {
            return res.map(|m| self.info(m));
        }
        let mut is_own = self.buf().path.as_ref().is_some_and(|p| same_file(p, &path));
        if !arg.is_empty() && !is_own && path.exists() && !bang {
            return Err("E13: File exists (add ! to override)".into());
        }
        let last = self.buf().last_line();
        let partial = range.filter(|&r| r != (0, last));
        #[cfg(feature = "gaslight")]
        if is_own && partial.is_none() && !bang {
            crate::builtin::gaslight::may_write(self, self.cur)?;
        }
        let (nlines, nbytes) = match partial {
            Some((a, z)) => {
                let mut tmp = Buffer::from_text(&self.range_reg(Range::Lines(a, z)).text);
                tmp.crlf = self.buf().crlf;
                let n = tmp.write_to(&path).map_err(|e| format!("E212: Can't open file for writing: {e}"))?;
                is_own = false;
                (z - a + 1, n)
            }
            None => {
                let n = self.buf().write_to(&path).map_err(|e| format!("E212: Can't open file for writing: {e}"))?;
                (self.buf().line_count(), n)
            }
        };
        if self.buf().path.is_none() && partial.is_none() {
            self.bufm().set_path(path.clone());
            is_own = true;
        }
        self.info(format!("\"{}\" {nlines}L, {nbytes}B written", path.display()));
        if is_own {
            self.written(self.cur);
        }
        Ok(())
    }

    fn write_all(&mut self) -> Result<(), String> {
        for i in 0..self.bufs.len() {
            if !self.bufs[i].modified() {
                continue;
            }
            #[cfg(feature = "gaslight")]
            crate::builtin::gaslight::may_write(self, i)?;
            let b = &mut self.bufs[i];
            let p = b.path.clone().ok_or("E141: No file name for buffer")?;
            b.write_to(&p).map_err(|e| format!("E212: Can't open file for writing: {e}"))?;
            self.written(i);
        }
        Ok(())
    }

    fn edit(&mut self, arg: &str, bang: bool) -> Result<(), String> {
        if arg == "#" {
            let i = self.alt_buffer()?;
            self.switch_buffer(i);
            return Ok(());
        }
        if !arg.is_empty() {
            return self.open(&expand_path(arg));
        }
        let p = self.buf().path.clone().ok_or("E32: No file name")?;
        if self.buf().modified() && !bang {
            return Err("E37: No write since last change (add ! to override)".into());
        }
        let (nb, msg) = Buffer::open(&p).map_err(|e| e.to_string())?;
        let b = self.bufm();
        b.crlf = nb.crlf;
        #[cfg(feature = "gaslight")]
        {
            b.disk = nb.disk;
        }
        #[cfg(feature = "image")]
        {
            b.image = nb.image;
        }
        b.set_rope(nb.text);
        b.empty = nb.empty;
        b.mark_saved();
        self.info(msg);
        self.buf_read_events(true);
        Ok(())
    }

    fn substitute(&mut self, (l1, l2): (usize, usize), arg: &str, repeat: bool) -> Result<(), String> {
        let (pat, rep, flags) = if repeat || arg.is_empty() || arg.starts_with(|c: char| c.is_ascii_alphabetic() || c == '&') {
            let (p, r, f) = self.last_sub.clone().ok_or("E33: No previous substitute regular expression")?;
            let extra = arg.trim_start_matches('&');
            (p, r, if arg.starts_with('&') { f + extra } else { extra.to_string() })
        } else {
            split_sub(arg)?
        };
        let pat = if pat.is_empty() { self.last_search.clone().ok_or("E35: No previous regular expression")? } else { pat };
        let (mut ic, mut scs) = (self.set.ignorecase, self.set.smartcase);
        if flags.contains('i') {
            ic = true;
            scs = false;
        }
        if flags.contains('I') {
            ic = false;
        }
        let re = search::build_regex(&pat, ic, scs)?;
        let from = self.buf().cursor;
        let res = search::substitute(self.bufm(), l1, l2, &re, &rep, flags.contains('g'));
        self.last_sub = Some((pat.clone(), rep, flags.clone()));
        self.last_search = Some(pat.clone());
        self.hl_off = false;
        if res.count == 0 {
            if flags.contains('e') {
                return Ok(());
            }
            return Err(format!("E486: Pattern not found: {pat}"));
        }
        // A jump, when something was substituted.
        self.set_pcmark_at(from);
        let b = self.bufm();
        let l = res.last_line.min(b.last_line());
        b.cursor = Pos::new(l, b.first_non_blank(l));
        if res.count > 1 {
            self.info(format!("{} substitution{} on {} line{}", res.count, if res.count == 1 { "" } else { "s" }, res.lines, if res.lines == 1 { "" } else { "s" }));
        }
        Ok(())
    }

    /// `:g/pat/cmd` and `:v/pat/cmd`: run `cmd` on every (non-)matching line.
    /// Later target lines are tracked through line-count changes.
    fn global(&mut self, (a, z): (usize, usize), arg: &str, invert: bool) -> Result<(), String> {
        let d = arg.chars().next().ok_or("E476: Invalid command")?;
        let rest: Vec<char> = arg.chars().skip(1).collect();
        let mut pat = String::new();
        let mut i = 0;
        while i < rest.len() && rest[i] != d {
            if rest[i] == '\\' && rest.get(i + 1) == Some(&d) {
                i += 1;
            }
            pat.push(rest[i]);
            i += 1;
        }
        let cmd: String = rest.get(i + 1..).map(|c| c.iter().collect()).unwrap_or_default();
        let pat = if pat.is_empty() { self.last_search.clone().ok_or("E35: No previous regular expression")? } else { pat };
        let re = self.regex_for(&pat)?;
        self.last_search = Some(pat.clone());
        let b = self.buf();
        let targets: Vec<usize> = (a..=z.min(b.last_line())).filter(|&l| re.is_match(&b.line_cow(l)) != invert).collect();
        if targets.is_empty() {
            // A message, not an error (a macro goes on), as in Vim.
            self.info(if invert { format!("Pattern found in every line: {pat}") } else { format!("Pattern not found: {pat}") });
            return Ok(());
        }
        let cmd = cmd.trim();
        if cmd.is_empty() || cmd == "p" || cmd == "print" {
            let lines: Vec<String> = targets.iter().map(|&l| format!("{:>4} {}", l + 1, b.line_string(l))).collect();
            self.info(lines.join("\n") + "\nPress ENTER to continue");
            return Ok(());
        }
        // One jump for all the lines, from where the cursor was.
        self.set_pcmark();
        if cmd == "d" || cmd == "delete" {
            self.delete_lines_bulk(&targets);
            return Ok(());
        }
        self.undo_suspend += 1;
        self.jumps_off += 1;
        let mut delta: isize = 0;
        let mut res = Ok(());
        for t in targets {
            let l = t as isize + delta;
            if l < 0 || l as usize > self.buf().last_line() {
                continue;
            }
            self.bufm().cursor = Pos::new(l as usize, 0);
            let before = self.buf().line_count() as isize;
            res = self.exec_ex(cmd);
            delta += self.buf().line_count() as isize - before;
            if res.is_err() || self.quit {
                break;
            }
        }
        self.undo_suspend -= 1;
        self.jumps_off -= 1;
        res
    }

    /// Delete many (sorted) lines in one streaming rebuild: the fast path for
    /// `:g/pat/d`. Like Vim, the last deleted line ends up in the registers.
    fn delete_lines_bulk(&mut self, targets: &[usize]) {
        let b = self.buf();
        let total = b.line_count();
        // Each `:d` shifts the numbered registers, so they end up holding the
        // last nine deleted lines; deleting those one by one gives the same.
        let last_deleted: Vec<String> =
            targets[targets.len().saturating_sub(9)..].iter().map(|&t| format!("{}\n", b.line_string(t))).collect();
        let mut bld = ropey::RopeBuilder::new();
        let mut keep_from = 0;
        for &t in targets {
            if t > keep_from {
                for c in b.text.slice(b.line_start(keep_from)..b.line_start(t)).chunks() {
                    bld.append(c);
                }
            }
            keep_from = t + 1;
        }
        if keep_from < total {
            for c in b.text.slice(b.line_start(keep_from)..).chunks() {
                bld.append(c);
            }
        }
        let mut rope = bld.finish();
        // Deleting the final line leaves the previous line's '\n' dangling.
        let len = rope.len_chars();
        if keep_from >= total && len > 0 {
            rope.remove(len - 1..len);
        }
        let all = targets.len() == total;
        let b = self.bufm();
        b.set_rope(rope);
        if all {
            b.empty = true;
        }
        let l = (targets.last().unwrap() + 1 - targets.len()).min(b.last_line());
        b.cursor = Pos::new(l, b.first_non_blank(l));
        for text in last_deleted {
            self.regs.delete(None, crate::register::Reg { text, linewise: true, block: None });
        }
        if targets.len() > 2 {
            self.info(format!("{} fewer lines", targets.len()));
        }
    }

    /// `:set`: the options of `Settings`, and the ones that live elsewhere
    /// ('fileformat' is the buffer's line ending).
    fn ex_set(&mut self, arg: &str, scope: Scope) -> Result<(), String> {
        let fog_was = self.set.deepfog;
        #[cfg(feature = "explorer")]
        let dots_were = self.set.explorerdotfiles;
        let res = self.ex_set_args(arg, scope);
        self.fog_switched(fog_was);
        #[cfg(feature = "explorer")]
        if self.set.explorerdotfiles != dots_were {
            self.refresh_listings(None);
        }
        res
    }

    fn ex_set_args(&mut self, arg: &str, scope: Scope) -> Result<(), String> {
        let args = set_args(arg);
        let cur = self.cur;
        let mut shown = Vec::new();
        if args.is_empty() || args == ["all"] {
            // Everything, with this buffer's values of the local options.
            for name in settings::ALL {
                let local = BufOpts::is_local(name) && scope != Scope::Global;
                shown.extend(if local { self.bufs[cur].opt.show(name) } else { self.set.show(name) });
            }
        }
        for a in args.iter().filter(|a| *a != "all") {
            let name = settings::arg_name(a);
            if matches!(name, "fileformat" | "ff") {
                match a.split_once('=').map(|(_, v)| v) {
                    Some("unix") => self.bufm().crlf = false,
                    Some("dos") => self.bufm().crlf = true,
                    Some(_) => return Err(format!("E474: Invalid argument: {a}")),
                    None => shown.push(format!("  fileformat={}", if self.buf().crlf { "dos" } else { "unix" })),
                }
            } else if BufOpts::is_global_local(name) {
                // 'makeprg', 'errorformat': the buffer's own value (empty
                // unless `:setlocal` gave one) wins; `:set` clears it.
                let own = self.bufs[cur].opt.own(name).is_some_and(|v| !v.is_empty());
                if !a.contains('=') && (scope == Scope::Local || (scope == Scope::Both && own)) {
                    shown.extend(self.bufs[cur].opt.set_arg(a)?);
                    continue;
                }
                match scope {
                    Scope::Local => shown.extend(self.bufs[cur].opt.set_arg(a)?),
                    Scope::Global => shown.extend(self.set.set_arg(a)?),
                    Scope::Both => {
                        let out = self.set.set_arg(a)?;
                        if let Some(v) = self.bufs[cur].opt.own(name).filter(|_| out.is_none()) {
                            v.clear();
                        }
                        shown.extend(out);
                    }
                }
            } else if crate::window::WinOpts::is_local(name) {
                // The active window's value ('scrollbind'); `:set` makes the
                // global one the same, for the windows to come.
                let i = self.win_idx(self.win);
                if scope == Scope::Global {
                    shown.extend(self.set.win.set_arg(a)?);
                    continue;
                }
                let before = self.wins[i].opt.clone();
                let out = self.wins[i].opt.set_arg(a)?;
                if let Err(e) = crate::fold::check_opts(&self.wins[i].opt) {
                    self.wins[i].opt = before;
                    return Err(format!("{e}: {a}"));
                }
                if out.is_none() && matches!(name, "foldlevel" | "fdl") {
                    self.fold_level_set();
                }
                if out.is_none() && scope == Scope::Both {
                    settings::copy_opt(&mut self.wins[i].opt, &mut self.set.win, name);
                }
                shown.extend(out);
                // Bound from where it is now (Vim's `did_set_scrollbind`).
                self.wins[i].scb_pos = self.buf().top as isize;
            } else if !BufOpts::is_local(name) {
                // (Most options that Vim keeps per window are global here.)
                shown.extend(self.set.set_arg(a)?);
            } else if scope == Scope::Global {
                shown.extend(self.set.buf.set_arg(a)?);
            } else {
                let out = self.bufs[cur].opt.set_arg(a)?;
                let changed = out.is_none();
                shown.extend(out);
                if changed && scope == Scope::Both {
                    settings::copy_opt(&mut self.bufs[cur].opt, &mut self.set.buf, name);
                }
                if changed && matches!(name, "filetype" | "ft") {
                    // What follows from the type, then the autocommands
                    // (later arguments may still override them).
                    let ft = self.buf().opt.filetype.clone();
                    self.bufm().set_filetype(&ft);
                    self.fire(Event::FileType, &ft);
                }
            }
        }
        self.regs.unnamed_clip = self.set.clipboard.split(',').any(|v| v == "unnamed" || v == "unnamedplus");
        if !shown.is_empty() {
            self.info(shown.join("  "));
        }
        Ok(())
    }

    /// `:let mapleader = "…"`: the only variables there are.
    fn ex_let(&mut self, arg: &str) -> Result<(), String> {
        let (name, value) = arg.split_once('=').ok_or_else(|| format!("E15: Invalid expression: {arg}"))?;
        let value = string_literal(value.trim()).ok_or_else(|| format!("E15: Invalid expression: {}", value.trim()))?;
        match name.trim().trim_start_matches("g:") {
            "mapleader" => self.maps.leader = value,
            "maplocalleader" => self.maps.local_leader = value,
            other => return Err(format!("E121: Undefined variable: {other} (only mapleader and maplocalleader can be set)")),
        }
        Ok(())
    }

    /// Run the Ex commands of a file (`:source`, the kirirc). An error does
    /// not stop the rest; the first one is reported.
    pub fn source(&mut self, path: &std::path::Path) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("E484: Can't open file {}: {e}", path.display()))?;
        // A line that starts with `\` continues the one before.
        let mut cmds: Vec<(usize, String)> = Vec::new();
        for (i, line) in text.lines().enumerate() {
            match (line.trim_start().strip_prefix('\\'), cmds.last_mut()) {
                (Some(rest), Some((_, cmd))) => cmd.push_str(rest),
                _ => cmds.push((i + 1, line.to_string())),
            }
        }
        let mut first = None;
        for (n, cmd) in cmds {
            let before = self.msg.clone();
            let err = match self.exec_ex(&cmd) {
                Err(e) => Some(e),
                Ok(()) => match &self.msg {
                    Some((m, true)) if self.msg != before => Some(m.clone()),
                    _ => None,
                },
            };
            if let Some(e) = err {
                first.get_or_insert(format!("{}:{n}: {e}", path.display()));
            }
            if self.quit {
                break;
            }
        }
        self.beeped = false;
        first.map_or(Ok(()), Err)
    }

    fn ex_normal(&mut self, range: Option<(usize, usize)>, keys: &str, remap: bool) {
        let keys = Key::parse_seq(keys);
        let cur = self.buf().cursor.line;
        let (a, z) = range.unwrap_or((cur, cur));
        self.undo_suspend += 1;
        // Like Vim, go by line number: lines the keys add or remove are
        // not followed, and a number past the end means the last line.
        for l in a..=z {
            if range.is_some() {
                let l = l.min(self.buf().last_line());
                self.bufm().cursor = Pos::new(l, 0);
            }
            self.pending.clear();
            // A command that fails ends the keys for this line only.
            self.run_keys(&keys, remap);
            self.beeped = false;
            if self.quit {
                break;
            }
            // An unfinished command is given up, as if `<Esc>` was typed;
            // Visual mode stays (`:normal vj`, or the keys of a `<Cmd>`
            // mapping used in Visual mode).
            if self.mode == Mode::Command {
                self.exec_key(Key::Esc);
            }
            if matches!(self.mode, Mode::Insert | Mode::Replace) {
                self.exec_key(Key::Esc);
            }
            self.pending.clear();
        }
        self.undo_suspend -= 1;
    }

    fn sort(&mut self, (a, z): (usize, usize), reverse: bool, arg: &str) {
        let b = self.buf();
        let mut lines: Vec<String> = (a..=z).map(|l| b.line_string(l)).collect();
        let icase = arg.contains('i');
        if arg.contains('n') {
            let key = |s: &String| -> Option<i64> {
                let re = regex::Regex::new(r"-?\d+").unwrap();
                re.find(s).and_then(|m| m.as_str().parse().ok())
            };
            lines.sort_by_key(key);
        } else if icase {
            lines.sort_by_key(|s| s.to_lowercase());
        } else {
            lines.sort();
        }
        if reverse {
            lines.reverse();
        }
        if arg.contains('u') {
            lines.dedup_by(|x, y| if icase { x.to_lowercase() == y.to_lowercase() } else { x == y });
        }
        let b = self.bufm();
        let (s, e) = (b.line_start(a), b.line_end(z));
        let new = lines.join("\n");
        if b.text.slice(s..e) != new.as_str() {
            b.replace(s..e, &new);
        }
        b.cursor = Pos::new(a, b.first_non_blank(a));
    }

    fn insert_lines_below(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n");
        let text = text.strip_suffix('\n').unwrap_or(&text);
        let b = self.bufm();
        let l = b.cursor.line;
        let i = b.line_end(l);
        b.insert(i, &format!("\n{text}"));
        b.cursor = Pos::new(l + 1, b.first_non_blank(l + 1));
    }

    fn read(&mut self, arg: &str) -> Result<(), String> {
        let text = if let Some(cmd) = arg.strip_prefix('!') {
            run_shell(cmd, None)?
        } else {
            let p = if arg.is_empty() { self.buf().path.clone().ok_or("E32: No file name")? } else { expand_path(arg) };
            std::fs::read_to_string(&p).map_err(|e| format!("E484: Can't open file {}: {e}", p.display()))?
        };
        self.insert_lines_below(&text);
        Ok(())
    }

    fn bang(&mut self, range: Option<(usize, usize)>, raw: &str) -> Result<(), String> {
        let cmd = raw.trim();
        if cmd.is_empty() {
            return Err("E471: Argument required".into());
        }
        match range {
            Some((a, z)) => {
                let input = self.range_reg(Range::Lines(a, z)).text;
                let out = run_shell(cmd, Some(input))?;
                let out = out.replace("\r\n", "\n");
                let out = out.strip_suffix('\n').unwrap_or(&out);
                let b = self.bufm();
                let (s, e) = (b.line_start(a), b.line_end(z));
                b.replace(s..e, out);
                b.cursor = Pos::new(a, b.first_non_blank(a));
                self.info(format!("{} lines filtered", z - a + 1));
            }
            None => {
                let out = run_shell(cmd, None)?;
                let out = out.trim_end();
                if out.contains('\n') {
                    self.info(format!("{out}\nPress ENTER to continue"));
                } else {
                    self.info(out.to_string());
                }
            }
        }
        Ok(())
    }

    fn copy_move(&mut self, (a, z): (usize, usize), arg: &str, mv: bool) -> Result<(), String> {
        let want = self.buf().want(self.buf().opt.tabstop);
        let arg = arg.trim();
        let dest: Option<usize> = if arg == "0" {
            None
        } else {
            let c: Vec<char> = arg.chars().collect();
            let mut i = 0;
            Some(self.parse_addr(&c, &mut i)?.ok_or("E14: Invalid address")?)
        };
        let n = z - a + 1;
        let text = self.range_reg(Range::Lines(a, z)).text;
        let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
        let mut dest = dest;
        if mv {
            if let Some(d) = dest {
                if d >= a && d < z {
                    return Err("E134: Cannot move a range of lines into itself".into());
                }
                if d == z {
                    return Ok(());
                }
            }
            self.delete_range(Range::Lines(a, z));
            if let Some(d) = dest {
                if d > z {
                    dest = Some(d - n);
                }
            }
        }
        let b = self.bufm();
        let empty_after_delete = mv && b.text.len_chars() == 0;
        match dest {
            _ if empty_after_delete => {
                b.insert(0, &text);
                b.cursor = Pos::new(n - 1, 0);
            }
            None => {
                b.insert(0, &format!("{text}\n"));
                b.cursor = Pos::new(n - 1, 0);
            }
            Some(d) => {
                let i = b.line_end(d);
                b.insert(i, &format!("\n{text}"));
                b.cursor = Pos::new(d + n, 0);
            }
        }
        let l = b.cursor.line;
        self.begin_line_sol(l, want);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(text: &str) -> Editor {
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.bufs[0] = Buffer::from_text(text);
        e
    }

    fn line(e: &Editor) -> usize {
        e.buf().cursor.line
    }

    /// The error message of an Ex command, if it failed.
    fn err(e: &mut Editor, cmd: &str) -> String {
        e.exec_ex(cmd).expect_err(cmd)
    }

    const TEXT: &str = "l1\nl2\nfoo\nl4\nbar\nl6";

    #[test]
    fn addresses() {
        let mut e = ed(TEXT);
        for (cmd, want) in [("3", 2), ("$", 5), ("1", 0), (".+2", 2), ("+", 3), ("-2", 1), ("$-1", 4), ("99", 5), ("0", 0)] {
            e.run_ex(cmd);
            assert_eq!(line(&e), want, ":{cmd}");
        }
        // Patterns search from the current line, forward or back, with offsets.
        e.run_ex("1");
        e.run_ex("/foo/");
        assert_eq!(line(&e), 2);
        e.run_ex("/l/+1");
        assert_eq!(line(&e), 4);
        e.run_ex("?l?");
        assert_eq!(line(&e), 3);
        e.run_ex("//"); // the last pattern again, here from `?l?`
        assert_eq!(line(&e), 5);
        e.run_ex("??");
        assert_eq!(line(&e), 3);
        // Marks.
        e.feed_str("2Gma");
        e.run_ex("$");
        e.run_ex("'a");
        assert_eq!(line(&e), 1);
    }

    #[test]
    fn marks_list() {
        // Neovim's columns: the column in bytes, the text without its indent.
        let mut e = ed("one\n\txé\ty\nthree");
        e.feed_str("jlllmaj0llmB");
        e.exec_ex("marks").unwrap();
        let head = "mark line  col file/text\n";
        let a = " a      2    4 xé^Iy\n";
        let b = " B      3    2 three\n";
        assert_eq!(e.msg.clone().unwrap().0, format!("{head} '      1    0 one\n{a}{b}Press ENTER to continue"));
        e.exec_ex("marks Ba").unwrap();
        assert_eq!(e.msg.clone().unwrap().0, format!("{head}{a}{b}Press ENTER to continue"));
        assert_eq!(err(&mut e, "marks x"), "E283: No marks matching \"x\"");
        e.exec_ex("delm a").unwrap();
        assert_eq!(err(&mut e, "marks a"), "E283: No marks matching \"a\"");
    }

    #[test]
    fn ranges() {
        let mut e = ed(TEXT);
        e.run_ex("2,3d");
        assert_eq!(e.buf().contents(), "l1\nl4\nbar\nl6\n");
        let mut e = ed(TEXT);
        e.run_ex("/foo/,/bar/d");
        assert_eq!(e.buf().contents(), "l1\nl2\nl6\n");
        let mut e = ed(TEXT);
        e.run_ex("3;+1d"); // `;`: `+1` counts from line 3
        assert_eq!(e.buf().contents(), "l1\nl2\nbar\nl6\n");
        let mut e = ed(TEXT);
        e.run_ex("2;/l/d");
        assert_eq!(e.buf().contents(), "l1\nbar\nl6\n");
        // Reversed ranges are put in order (Vim asks first; RPC Neovim fails).
        let mut e = ed(TEXT);
        e.run_ex("4,2d");
        assert_eq!(e.buf().contents(), "l1\nbar\nl6\n");
        // The Visual area.
        let mut e = ed(TEXT);
        e.feed_str("jVj<Esc>");
        e.run_ex("'<,'>d");
        assert_eq!(e.buf().contents(), "l1\nl4\nbar\nl6\n");
        let mut e = ed(TEXT);
        e.run_ex("%s/l/L/");
        assert_eq!(e.buf().contents(), "L1\nL2\nfoo\nL4\nbar\nL6\n");
        let mut e = ed(TEXT);
        e.run_ex(".,+1y a");
        assert_eq!(e.regs.get('a').unwrap().text, "l1\nl2\n");
    }

    #[test]
    fn options_outside_settings() {
        let dir = std::env::temp_dir().join(format!("kiri-ff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.txt");
        std::fs::write(&p, "one\r\ntwo\r\n").unwrap();
        let mut e = ed("");
        e.open(&p).unwrap();
        let shown = |e: &mut Editor, cmd: &str| {
            e.msg = None;
            e.exec_ex(cmd).unwrap();
            e.msg.clone().map(|m| m.0).unwrap_or_default()
        };
        // 'fileformat' is the buffer's line ending; changing it makes the
        // buffer modified until it is written.
        assert_eq!(shown(&mut e, "set ff?"), "  fileformat=dos");
        assert_eq!(shown(&mut e, "set ts=4 fileformat=unix sw=2"), "");
        assert_eq!((e.buf().opt.tabstop, e.buf().opt.shiftwidth), (4, 2));
        assert_eq!((e.set.buf.tabstop, e.set.buf.shiftwidth), (4, 2));
        assert_eq!(shown(&mut e, "set ff ts?"), "  fileformat=unix    tabstop=4");
        assert!(e.buf().modified());
        e.exec_ex("w").unwrap();
        assert!(!e.buf().modified());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "one\ntwo\n");
        e.exec_ex("set ff=dos").unwrap();
        e.exec_ex("set ff=unix").unwrap();
        assert!(!e.buf().modified());
        assert_eq!(err(&mut e, "set ff=mac"), "E474: Invalid argument: ff=mac");
        std::fs::remove_dir_all(&dir).unwrap();

        // 'clipboard': yanks without a register go to `+` too.
        e.exec_ex("set clipboard=unnamedplus").unwrap();
        e.feed_str("yiw");
        assert_eq!(e.regs.get('+').unwrap().text, "one");
        e.exec_ex("set clipboard=").unwrap();
        e.feed_str("jyiw");
        assert_eq!(e.regs.get('+').unwrap().text, "one");
        assert_eq!(e.regs.get('"').unwrap().text, "two");

        // Lines of a vimrc that mean nothing here load without an error.
        for cmd in ["colorscheme desert", "filetype plugin indent on", "syntax on", "set belloff=all mouse="] {
            e.exec_ex(cmd).unwrap();
        }
        e.exec_ex("syntax off").unwrap();
        assert!(!e.set.syntax);
        assert!(err(&mut e, "syntax sync fromstart").starts_with("E410"));
    }

    /// `:b {name}`: as Neovim 0.12 picked among the same names (anywhere,
    /// then at the start, at the end, the whole name; one match only).
    #[test]
    fn buffer_by_name() {
        let mut e = ed(TEXT);
        for (i, p) in ["a.txt", "ba.txt", "dir/a.txt", "abc.txt", "2x.txt"].into_iter().enumerate() {
            let mut b = Buffer::from_text("x");
            b.set_path(p.into());
            if i == 0 {
                e.bufs[0] = b;
            } else {
                e.bufs.push(b);
            }
        }
        let mut input = Buffer::from_text("");
        input.scratch_name = Some("[ghostty input]".into());
        e.bufs.push(input);
        let shown = |e: &Editor| e.buf().display_name();
        let cases = [
            ("a.txt", "a.txt"),
            ("ba", "ba.txt"),
            ("abc", "abc.txt"),
            ("dir/a", "dir/a.txt"),
            ("dir", "dir/a.txt"),
            ("2x", "2x.txt"),
            ("2", "ba.txt"),
            ("a.t", "a.txt"),
            ("x.t", "2x.txt"),
            ("b", "ba.txt"),
            ("bc", "abc.txt"),
            ("c.txt", "abc.txt"),
            ("dir/a.txt", "dir/a.txt"),
            ("*c.t?t", "abc.txt"),
            ("input", "[ghostty input]"),
            ("[ghostty", "[ghostty input]"),
            ("%", "[ghostty input]"),
            ("", "[ghostty input]"),
            ("#", "abc.txt"),
        ];
        for (name, want) in cases {
            e.exec_ex(&format!("b {name}")).unwrap_or_else(|m| panic!(":b {name}: {m}"));
            assert_eq!(shown(&e), want, ":b {name}");
        }
        assert_eq!(err(&mut e, "b a"), "E93: More than one match for a");
        assert_eq!(err(&mut e, "b .txt"), "E93: More than one match for .txt");
        assert_eq!(err(&mut e, "b zzz"), "E94: No matching buffer for zzz");
        assert_eq!(err(&mut e, "b 99"), "E86: Buffer 99 does not exist");
        // The full path counts too: what the files share is no choice.
        let dir = std::env::current_dir().unwrap().display().to_string();
        assert!(err(&mut e, &format!("b {dir}")).starts_with("E93"));
        // Case: ignored on macOS (Neovim's 'fileignorecase').
        if cfg!(target_os = "macos") {
            e.exec_ex("b A.TXT").unwrap();
            assert_eq!(shown(&e), "a.txt");
        } else {
            assert_eq!(err(&mut e, "b A.TXT"), "E94: No matching buffer for A.TXT");
        }
    }

    #[test]
    fn error_messages() {
        let mut e = ed(TEXT);
        assert_eq!(err(&mut e, "nope"), "E492: Not an editor command: nope");
        assert_eq!(err(&mut e, "'z"), "E20: Mark not set");
        assert_eq!(err(&mut e, "/zzz/"), "E486: Pattern not found: zzz");
        assert_eq!(err(&mut e, "s"), "E33: No previous substitute regular expression");
        assert_eq!(err(&mut e, "w"), "E32: No file name");
        assert_eq!(err(&mut e, "b 9"), "E86: Buffer 9 does not exist");
        assert_eq!(err(&mut e, "close"), "E444: Cannot close last window");
        assert_eq!(err(&mut e, "wincmd"), "E471: Argument required");
        assert_eq!(err(&mut e, "resize x"), "E475: Invalid argument: x");
        assert_eq!(err(&mut e, "saveas"), "E471: Argument required");
        assert_eq!(err(&mut e, "s/zz/y/"), "E486: Pattern not found: zz");
        e.feed_str("x");
        assert_eq!(err(&mut e, "q"), "E37: No write since last change (add ! to override)");
        assert!(e.exec_ex("q!").is_ok());
        assert!(e.quit);
    }

    #[test]
    fn sub_fields() {
        assert_eq!(split_sub("/a\\/b/c/g").unwrap(), ("a/b".into(), "c".into(), "g".into()));
        assert_eq!(split_sub("#x#y").unwrap(), ("x".into(), "y".into(), "".into()));
        assert_eq!(split_sub(r"/\d+/<&>/").unwrap(), (r"\d+".into(), "<&>".into(), "".into()));
        assert!(split_sub("axbxc").is_err());
    }
}
