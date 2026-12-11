//! Key mappings (`:map`, `:noremap`, `:unmap`, ...): one table per mode,
//! the parsing of `{lhs} {rhs}`, and the lookup the typeahead uses.
//!
//! The keys of built-in features are mappings too (as Neovim does for `Y`):
//! they start out in the tables from `DEFAULTS`, so `:nunmap` removes them
//! and `:nnoremap` replaces them like any other.
//!
//! `:map <buffer>` (#129) puts a mapping in the current buffer's tables
//! (`Buffer::maps`, none until the first one), which the lookup sees
//! before the global ones.

use crate::key::Key;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapMode {
    Normal,
    Visual,
    /// After an operator, waiting for the motion.
    OpPending,
    Insert,
    Cmdline,
}

const MODES: [(MapMode, char); 5] = [(MapMode::Normal, 'n'), (MapMode::Visual, 'x'), (MapMode::OpPending, 'o'), (MapMode::Insert, 'i'), (MapMode::Cmdline, 'c')];

/// One step of a mapping's right-hand side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Key(Key),
    /// `<Cmd>…<CR>`: an Ex command run without leaving the mode.
    Cmd(String),
}

#[derive(Clone, Debug)]
pub struct Mapping {
    pub lhs: Vec<Key>,
    pub rhs: Vec<Item>,
    /// `:map` (the result is mapped again) rather than `:noremap`.
    pub remap: bool,
    /// `<nowait>`: used at once when it matches, without waiting for keys
    /// that may make a longer mapping (keys already typed still count).
    pub nowait: bool,
    /// As typed, for the listing.
    text: (String, String),
}

/// The mappings of each mode: the global ones (`Maps::global`), or a
/// buffer's (`Buffer::maps`).
#[derive(Clone, Debug, Default)]
pub struct Table([Vec<Mapping>; 5]);

impl Table {
    fn get(&self, mode: MapMode) -> &Vec<Mapping> {
        &self.0[mode as usize]
    }

    fn add(&mut self, modes: &[MapMode], m: &Mapping) {
        for &mode in modes {
            let t = &mut self.0[mode as usize];
            t.retain(|x| x.lhs != m.lhs);
            t.push(m.clone());
        }
    }

    /// Remove the mappings of `lhs`: false if no mode had one.
    fn remove(&mut self, modes: &[MapMode], lhs: &[Key]) -> bool {
        let mut found = false;
        for &mode in modes {
            let t = &mut self.0[mode as usize];
            let n = t.len();
            t.retain(|x| x.lhs != lhs);
            found |= t.len() != n;
        }
        found
    }

    fn clear(&mut self, modes: &[MapMode]) {
        for &mode in modes {
            self.0[mode as usize].clear();
        }
    }
}

pub enum Lookup<'a> {
    None,
    /// The keys are the start of a mapping: more may complete it.
    Partial,
    Full(&'a Mapping),
}

/// What a mapping command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Map { remap: bool },
    Unmap,
    Clear,
}

/// Mappings every session starts with: `(modes, lhs, rhs)`, not remapped.
/// These are Neovim's defaults (its `gc` is Lua; ours is `builtin::comment`).
const DEFAULTS: &[(&str, &str, &str)] = &[
    ("n", "Y", "y$"),
    ("n", "&", ":&&<CR>"),
    ("n", "<C-l>", "<Cmd>nohlsearch<CR>"),
    ("nx", "gc", "<Plug>(kiri-comment)"),
    ("n", "gcc", "<Plug>(kiri-comment-line)"),
    ("o", "gc", "<Plug>(kiri-comment-object)"),
    #[cfg(feature = "image")]
    ("nx", "gx", "<Plug>(kiri-open-external)"),
    // Not Neovim's: kiri's own (#220).
    #[cfg(feature = "image")]
    ("nx", "gX", "<Plug>(kiri-reveal)"),
    #[cfg(feature = "help")]
    ("n", "<C-]>", "<Plug>(kiri-help-follow)"),
    // Neovim 0.12's keys of the language servers (#143). With the help,
    // its `CTRL-]` goes to the definition outside the help.
    #[cfg(all(feature = "lsp", not(feature = "help")))]
    ("n", "<C-]>", "<Plug>(kiri-lsp-definition)"),
    #[cfg(feature = "lsp")]
    ("n", "grt", "<Plug>(kiri-lsp-type-definition)"),
    #[cfg(feature = "lsp")]
    ("n", "gri", "<Plug>(kiri-lsp-implementation)"),
    #[cfg(feature = "lsp")]
    ("n", "grr", "<Plug>(kiri-lsp-references)"),
    #[cfg(feature = "lsp")]
    ("n", "]d", "<Plug>(kiri-lsp-diagnostic-next)"),
    #[cfg(feature = "lsp")]
    ("n", "[d", "<Plug>(kiri-lsp-diagnostic-prev)"),
    #[cfg(feature = "lsp")]
    ("n", "[D", "<Plug>(kiri-lsp-diagnostic-first)"),
    #[cfg(feature = "lsp")]
    ("n", "]D", "<Plug>(kiri-lsp-diagnostic-last)"),
    // Neovim maps `K` in a buffer a server is attached to; kiri has no
    // other `K` ('keywordprg'), so it is one for every buffer.
    #[cfg(feature = "lsp")]
    ("n", "K", "<Plug>(kiri-lsp-hover)"),
    #[cfg(feature = "lsp")]
    ("n", "grn", "<Plug>(kiri-lsp-rename)"),
    #[cfg(feature = "lsp")]
    ("nx", "gra", "<Plug>(kiri-lsp-code-action)"),
    #[cfg(feature = "lsp")]
    ("n", "gO", "<Plug>(kiri-lsp-symbols)"),
];


pub struct Maps {
    pub global: Table,
    /// `mapleader`: what `<Leader>` stands for when a mapping is defined.
    pub leader: String,
    pub local_leader: String,
}

impl Default for Maps {
    fn default() -> Self {
        let mut m = Maps { global: Table::default(), leader: "\\".into(), local_leader: "\\".into() };
        for (modes, lhs, rhs) in DEFAULTS {
            let modes: Vec<MapMode> = MODES.iter().filter(|(_, c)| modes.contains(*c)).map(|(m, _)| *m).collect();
            m.run(&mut None, &modes, Kind::Map { remap: false }, &format!("{lhs} {rhs}")).expect("default mappings are valid");
        }
        m
    }
}

/// The modes and the action of an Ex command name (`nnoremap`, `vu`, `map!`
/// with `bang`), with Vim's abbreviations.
pub fn command(name: &str, bang: bool) -> Option<(Vec<MapMode>, Kind)> {
    use MapMode::*;
    let is = |full: &str, min: usize| name.len() >= min && full.starts_with(name);
    let all = |k| Some((if bang { vec![Insert, Cmdline] } else { vec![Normal, Visual, OpPending] }, k));
    if name == "map" {
        return all(Kind::Map { remap: true });
    } else if is("noremap", 2) {
        return all(Kind::Map { remap: false });
    } else if is("unmap", 3) {
        return all(Kind::Unmap);
    } else if is("mapclear", 4) {
        return all(Kind::Clear);
    }
    if bang {
        return None; // only `:map!` and friends take one
    }
    // (mode letter, modes, shortest `Xmap`, `Xnoremap`, `Xunmap`).
    let per_mode: [(&str, &[MapMode], usize, usize, usize); 6] =
        [("n", &[Normal], 2, 2, 3), ("v", &[Visual], 2, 2, 2), ("x", &[Visual], 2, 2, 2), ("o", &[OpPending], 2, 3, 2), ("i", &[Insert], 2, 3, 2), ("c", &[Cmdline], 2, 3, 2)];
    for (c, modes, map, noremap, unmap) in per_mode {
        let kind = if is(&format!("{c}map"), map) {
            Kind::Map { remap: true }
        } else if is(&format!("{c}noremap"), noremap) {
            Kind::Map { remap: false }
        } else if is(&format!("{c}unmap"), unmap) {
            Kind::Unmap
        } else if is(&format!("{c}mapclear"), 5) {
            Kind::Clear
        } else {
            continue;
        };
        return Some((modes.to_vec(), kind));
    }
    None
}

impl Maps {
    /// The mappings of `mode`: those of the buffer (`local`) first.
    fn all<'a>(&'a self, local: Option<&'a Table>, mode: MapMode) -> impl Iterator<Item = &'a Mapping> {
        local.into_iter().chain([&self.global]).flat_map(move |t| t.get(mode))
    }

    pub fn is_empty(&self, local: Option<&Table>, mode: MapMode) -> bool {
        self.all(local, mode).next().is_none()
    }

    /// Length of the longest left-hand side: no more keys than this decide
    /// a lookup.
    pub fn longest(&self, local: Option<&Table>, mode: MapMode) -> usize {
        self.all(local, mode).map(|m| m.lhs.len()).max().unwrap_or(0)
    }

    /// The mapping `keys` start with, the longest of the buffer's (`local`)
    /// and the global ones; of the same left-hand side, the buffer's. With
    /// `more` (other keys may follow), keys that are the start of a longer
    /// mapping wait for them, as in Vim (even when a shorter mapping already
    /// matches), unless a `<nowait>` one matching was seen before it (the
    /// buffer's come first). Neovim does the same (`:h map-nowait`).
    pub fn lookup<'a>(&'a self, local: Option<&'a Table>, mode: MapMode, keys: &[Key], more: bool) -> Lookup<'a> {
        let mut best: Option<&Mapping> = None;
        for m in self.all(local, mode) {
            if keys.len() < m.lhs.len() {
                if more && m.lhs.starts_with(keys) && !best.is_some_and(|b| b.nowait) {
                    return Lookup::Partial;
                }
            } else if keys.starts_with(&m.lhs) && best.is_none_or(|b| m.lhs.len() > b.lhs.len()) {
                best = Some(m);
            }
        }
        best.map_or(Lookup::None, Lookup::Full)
    }

    /// Keys of a mapping's side: `<Leader>`, `<Cmd>…<CR>` and `<Nop>` on
    /// top of the key notation.
    fn parse(&self, s: &str) -> Result<Vec<Item>, String> {
        let chars: Vec<char> = s.chars().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let name: Option<String> = (chars[i] == '<').then(|| chars[i + 1..].iter().take(16).position(|&c| c == '>').map(|n| chars[i + 1..i + 1 + n].iter().collect())).flatten();
            let Some(name) = name else {
                out.push(Item::Key(Key::Char(chars[i])));
                i += 1;
                continue;
            };
            let after = i + name.chars().count() + 2;
            match name.to_ascii_lowercase().as_str() {
                "leader" => out.extend(Key::parse_seq(&self.leader).into_iter().map(Item::Key)),
                "localleader" => out.extend(Key::parse_seq(&self.local_leader).into_iter().map(Item::Key)),
                "nop" => {}
                "cmd" => {
                    let rest: String = chars[after..].iter().collect();
                    let end = rest.to_ascii_lowercase().find("<cr>").ok_or("E1255: <Cmd> mapping must end with <CR>")?;
                    // Key notation inside the command (`<Bar>`, `<lt>`).
                    let cmd: String = Key::parse_seq(&rest[..end]).iter().map(|k| if let Key::Char(c) = k { c.to_string() } else { k.to_string() }).collect();
                    out.push(Item::Cmd(cmd));
                    i = after + rest[..end].chars().count() + 4;
                    continue;
                }
                _ => match Key::from_name(&name) {
                    Some(k) => out.push(Item::Key(k)),
                    None => {
                        out.push(Item::Key(Key::Char('<')));
                        i += 1;
                        continue;
                    }
                },
            }
            i = after;
        }
        Ok(out)
    }

    fn lhs(&self, s: &str) -> Result<Vec<Key>, String> {
        let keys: Option<Vec<Key>> = self.parse(s)?.into_iter().map(|i| if let Item::Key(k) = i { Some(k) } else { None }).collect();
        keys.filter(|k| !k.is_empty()).ok_or_else(|| format!("E474: Invalid argument: {s}"))
    }

    /// A mapping command (`:nmap`, `:unmap`, `:mapclear`, ... from
    /// `command`) with its arguments, for `modes`: on the global tables, or
    /// with `<buffer>` on `local` (the current buffer's, made by its first
    /// mapping). `:map` with no right-hand side lists: the text to show.
    /// As in Neovim, `:unmap` and `:mapclear` without `<buffer>` leave the
    /// buffer's mappings alone.
    pub fn run(&mut self, local: &mut Option<Box<Table>>, modes: &[MapMode], kind: Kind, arg: &str) -> Result<Option<String>, String> {
        let a = split_args(arg)?;
        let m = match kind {
            Kind::Map { .. } if a.rhs.is_empty() => return Ok(Some(self.list(local.as_deref(), a.buffer, modes, a.lhs))),
            Kind::Map { remap } => Some(Mapping { lhs: self.lhs(a.lhs)?, rhs: self.parse(a.rhs)?, remap, nowait: a.nowait, text: (a.lhs.to_string(), a.rhs.to_string()) }),
            Kind::Clear if !a.lhs.is_empty() => return Err(format!("E474: Invalid argument: {}", a.lhs)),
            _ => None,
        };
        let lhs = if kind == Kind::Unmap { self.lhs(a.lhs)? } else { Vec::new() };
        if a.buffer && local.is_none() {
            match kind {
                Kind::Map { .. } => *local = Some(Box::default()),
                Kind::Unmap => return Err("E31: No such mapping".into()),
                Kind::Clear => return Ok(None),
            }
        }
        let table = match local {
            Some(t) if a.buffer => &mut **t,
            _ => &mut self.global,
        };
        match (kind, m) {
            (_, Some(m)) => table.add(modes, &m),
            (Kind::Unmap, _) if !table.remove(modes, &lhs) => return Err("E31: No such mapping".into()),
            (Kind::Clear, _) => table.clear(modes),
            _ => {}
        }
        Ok(None)
    }

    /// The listing of `:map` / `:map {lhs}`: the mappings of `modes` whose
    /// left side starts with `arg`, those of the buffer (`local`) first,
    /// marked `@` (`only_local`: no others), in Neovim's columns.
    pub fn list(&self, local: Option<&Table>, only_local: bool, modes: &[MapMode], arg: &str) -> String {
        let prefix = self.lhs(arg.trim()).unwrap_or_default();
        let mut rows: Vec<String> = Vec::new();
        let tables = local.map(|t| (t, '@')).into_iter().chain((!only_local).then_some((&self.global, ' ')));
        for (table, at) in tables {
            for (mode, c) in MODES {
                if !modes.contains(&mode) {
                    continue;
                }
                for m in table.get(mode).iter().filter(|m| m.lhs.starts_with(&prefix)) {
                    let pad = 12usize.saturating_sub(m.text.0.chars().count()).max(1);
                    rows.push(format!("{c}  {}{:pad$}{}{at}{}", m.text.0, "", if m.remap { ' ' } else { '*' }, m.text.1));
                }
            }
        }
        if rows.is_empty() {
            "No mapping found".into()
        } else {
            rows.join("\n")
        }
    }
}

/// The arguments of a mapping command.
struct Args<'a> {
    /// `<buffer>`: the current buffer's mappings.
    buffer: bool,
    nowait: bool,
    lhs: &'a str,
    rhs: &'a str,
}

/// Split `[<buffer>…] {lhs} {rhs}`. The arguments we have no use for are
/// skipped; the ones that would change what the mapping does and that we
/// do not have are refused.
fn split_args(arg: &str) -> Result<Args<'_>, String> {
    let mut a = Args { buffer: false, nowait: false, lhs: "", rhs: "" };
    let mut s = arg.trim_start();
    loop {
        let lower = s.get(..s.find('>').map_or(0, |i| i + 1)).unwrap_or("").to_ascii_lowercase();
        match lower.as_str() {
            "<buffer>" => a.buffer = true,
            "<nowait>" => a.nowait = true,
            "<silent>" | "<unique>" | "<special>" | "<script>" => {}
            l if l == "<expr>" || l.starts_with("<buffer=") => return Err(format!("E474: {lower} mappings are not supported")),
            _ => break,
        }
        s = s[lower.len()..].trim_start();
    }
    let end = s.find([' ', '\t']).unwrap_or(s.len());
    (a.lhs, a.rhs) = (&s[..end], s[end..].trim_start());
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(s: &str) -> Vec<Key> {
        Key::parse_seq(s)
    }

    #[test]
    fn command_names() {
        use MapMode::*;
        let c = |n: &str, bang| command(n, bang);
        assert_eq!(c("map", false), Some((vec![Normal, Visual, OpPending], Kind::Map { remap: true })));
        assert_eq!(c("map", true), Some((vec![Insert, Cmdline], Kind::Map { remap: true })));
        assert_eq!(c("no", false).unwrap().1, Kind::Map { remap: false });
        assert_eq!(c("nnoremap", false), Some((vec![Normal], Kind::Map { remap: false })));
        assert_eq!(c("nn", false), Some((vec![Normal], Kind::Map { remap: false })));
        assert_eq!(c("nm", false), Some((vec![Normal], Kind::Map { remap: true })));
        assert_eq!(c("vn", false), Some((vec![Visual], Kind::Map { remap: false })));
        assert_eq!(c("xu", false), Some((vec![Visual], Kind::Unmap)));
        assert_eq!(c("nun", false), Some((vec![Normal], Kind::Unmap)));
        assert_eq!(c("ino", false), Some((vec![Insert], Kind::Map { remap: false })));
        assert_eq!(c("cnoremap", false), Some((vec![Cmdline], Kind::Map { remap: false })));
        assert_eq!(c("omap", false), Some((vec![OpPending], Kind::Map { remap: true })));
        assert_eq!(c("nmapc", false), Some((vec![Normal], Kind::Clear)));
        assert_eq!(c("unm", false).unwrap().1, Kind::Unmap);
        // Other commands that start alike.
        for n in ["norm", "normal", "noh", "nu", "n", "vne", "vnew", "on", "new", "i", "cd", "un", "u", "x", "mark", "ma", "nmapx"] {
            assert_eq!(c(n, false), None, "{n}");
        }
        assert_eq!(c("nmap", true), None);
    }

    /// `:nmap` and the others on the global tables, as `ex.rs` runs them.
    fn cmd(m: &mut Maps, name: &str, arg: &str) -> Result<Option<String>, String> {
        let (modes, kind) = command(name, false).unwrap();
        m.run(&mut None, &modes, kind, arg)
    }

    #[test]
    fn define_lookup_and_remove() {
        let mut m = Maps { leader: " ".into(), ..Default::default() };
        let n = |m: &mut Maps, name, arg| cmd(m, name, arg).unwrap();
        n(&mut m, "nnoremap", "<silent> <Leader>s  :write<CR>");
        n(&mut m, "nmap", "gc <Plug>(kiri-comment)");
        n(&mut m, "nmap", "gcc <Cmd>echo 1<Bar>2<CR>x<Nop>");
        let hit = |m: &Maps, s: &str, more| match m.lookup(None, MapMode::Normal, &keys(s), more) {
            Lookup::None => "none".to_string(),
            Lookup::Partial => "partial".to_string(),
            Lookup::Full(x) => format!("{:?}", x.rhs),
        };
        assert_eq!(hit(&m, " ", true), "partial");
        assert_eq!(hit(&m, " ", false), "none");
        assert!(hit(&m, " sx", true).starts_with("[Key(Char(':')), Key(Char('w'))"));
        assert_eq!(hit(&m, "g", true), "partial");
        // A longer mapping may follow: wait, although `gc` is one already.
        assert_eq!(hit(&m, "gc", true), "partial");
        assert!(hit(&m, "gc", false).starts_with("[Key(Plug), Key(Char('('))"));
        assert_eq!(hit(&m, "gcc", true), "[Cmd(\"echo 1|2\"), Key(Char('x'))]");
        assert_eq!(hit(&m, "gz", true), "none");
        // Each mode has its own table; the defaults are ordinary mappings.
        assert!(matches!(m.lookup(None, MapMode::Insert, &keys("gc"), false), Lookup::None));
        assert!(matches!(m.lookup(None, MapMode::Visual, &keys("gc"), false), Lookup::Full(_)));
        assert!(matches!(m.lookup(None, MapMode::Normal, &keys("Y"), true), Lookup::Full(_)));
        n(&mut m, "nunmap", "Y");
        assert!(matches!(m.lookup(None, MapMode::Normal, &keys("Y"), true), Lookup::None));
        assert_eq!(cmd(&mut m, "nunmap", "Y").unwrap_err(), "E31: No such mapping");
        // Neovim's columns: the left side, `*` for `:noremap`, the right.
        assert!(m.list(None, false, &[MapMode::Normal], "g").contains("n  gc            <Plug>(kiri-comment)"));
        assert!(m.list(None, false, &[MapMode::Normal], " ").contains("n  <Leader>s   * :write<CR>"));
        assert_eq!(m.list(None, false, &[MapMode::Insert], ""), "No mapping found");
        assert_eq!(n(&mut m, "nmap", "gz").as_deref(), Some("No mapping found"));
        assert!(cmd(&mut m, "nmap", "x <Cmd>echo").is_err());
        assert!(cmd(&mut m, "nmap", "<expr> x y").is_err());
        assert!(cmd(&mut m, "nmap", "<buffer=1> x y").is_err());
        assert!(cmd(&mut m, "nmapclear", "x").is_err());
        n(&mut m, "nmapclear", "");
        assert!(m.is_empty(None, MapMode::Normal));
    }

    /// `<buffer>` (#129): the buffer's mappings come first, apart from the
    /// global ones; the rules are Neovim's (`tools/vim_compat.py` has them
    /// as cases too).
    #[test]
    fn buffer_mappings() {
        let mut m = Maps::default();
        let mut local: Option<Box<Table>> = None;
        let run = |m: &mut Maps, local: &mut Option<Box<Table>>, name: &str, arg: &str| {
            let (modes, kind) = command(name, false).unwrap();
            m.run(local, &modes, kind, arg)
        };
        let hit = |m: &Maps, local: Option<&Table>, s: &str, more| match m.lookup(local, MapMode::Normal, &keys(s), more) {
            Lookup::None => "none".to_string(),
            Lookup::Partial => "partial".to_string(),
            Lookup::Full(x) => x.text.1.clone(),
        };
        // Nothing to remove or clear makes no table.
        assert_eq!(run(&mut m, &mut local, "nunmap", "<buffer> x").unwrap_err(), "E31: No such mapping");
        run(&mut m, &mut local, "nmapclear", "<buffer>").unwrap();
        assert!(local.is_none());
        run(&mut m, &mut local, "nnoremap", "x dd").unwrap();
        run(&mut m, &mut local, "nnoremap", "<buffer> x J").unwrap();
        run(&mut m, &mut local, "nnoremap", "<silent> <buffer> <nowait> y k").unwrap();
        run(&mut m, &mut local, "nnoremap", "yz j").unwrap();
        run(&mut m, &mut local, "nnoremap", "<buffer> qa j").unwrap();
        run(&mut m, &mut local, "nnoremap", "q k").unwrap();
        // The same left side: the buffer's. Not in another buffer.
        assert_eq!(hit(&m, local.as_deref(), "x", true), "J");
        assert_eq!(hit(&m, None, "x", true), "dd");
        // `<nowait>`: no waiting for `yz`; typed already, `yz` is longer.
        assert_eq!(hit(&m, local.as_deref(), "y", true), "k");
        assert_eq!(hit(&m, local.as_deref(), "yz", true), "j");
        // A global `q` waits for the buffer's `qa`; the longest wins.
        assert_eq!(hit(&m, local.as_deref(), "q", true), "partial");
        assert_eq!(hit(&m, local.as_deref(), "qb", true), "k");
        assert_eq!(m.longest(local.as_deref(), MapMode::Normal), 3);
        // The listing: the buffer's first, marked `@`; `<buffer>` alone.
        let all = run(&mut m, &mut local, "nmap", "").unwrap().unwrap();
        assert!(all.starts_with("n  x           *@J\nn  y           *@k\nn  qa          *@j\n"), "{all}");
        assert!(all.contains("\nn  x           * dd\n"), "{all}");
        assert_eq!(run(&mut m, &mut local, "nmap", "<buffer> q").unwrap().unwrap(), "n  qa          *@j");
        assert_eq!(run(&mut m, &mut local, "map", "<buffer> Y").unwrap().unwrap(), "No mapping found");
        // Without `<buffer>`, `:nunmap` and `:nmapclear` are the global ones.
        run(&mut m, &mut local, "nunmap", "x").unwrap();
        assert_eq!(run(&mut m, &mut local, "nunmap", "x").unwrap_err(), "E31: No such mapping");
        assert_eq!(hit(&m, local.as_deref(), "x", true), "J");
        run(&mut m, &mut local, "nunmap", "<buffer> y").unwrap();
        assert_eq!(hit(&m, local.as_deref(), "y", true), "partial");
        run(&mut m, &mut local, "mapclear", "").unwrap();
        assert_eq!(hit(&m, local.as_deref(), "x", true), "J");
        run(&mut m, &mut local, "nmapclear", "<buffer>").unwrap();
        assert!(m.is_empty(local.as_deref(), MapMode::Normal));
    }
}
