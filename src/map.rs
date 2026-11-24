//! Key mappings (`:map`, `:noremap`, `:unmap`, ...): one table per mode,
//! the parsing of `{lhs} {rhs}`, and the lookup the typeahead uses.
//!
//! The keys of built-in features are mappings too (as Neovim does for `Y`):
//! they start out in the tables from `DEFAULTS`, so `:nunmap` removes them
//! and `:nnoremap` replaces them like any other.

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
    /// As typed, for the listing.
    text: (String, String),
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
    #[cfg(feature = "help")]
    ("n", "<C-]>", "<Plug>(kiri-help-follow)"),
];


pub struct Maps {
    tables: [Vec<Mapping>; 5],
    /// `mapleader`: what `<Leader>` stands for when a mapping is defined.
    pub leader: String,
    pub local_leader: String,
}

impl Default for Maps {
    fn default() -> Self {
        let mut m = Maps { tables: Default::default(), leader: "\\".into(), local_leader: "\\".into() };
        for (modes, lhs, rhs) in DEFAULTS {
            let modes: Vec<MapMode> = MODES.iter().filter(|(_, c)| modes.contains(*c)).map(|(m, _)| *m).collect();
            m.map(&modes, &format!("{lhs} {rhs}"), false).expect("default mappings are valid");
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
    fn table(&self, mode: MapMode) -> &Vec<Mapping> {
        &self.tables[mode as usize]
    }

    pub fn is_empty(&self, mode: MapMode) -> bool {
        self.table(mode).is_empty()
    }

    /// Length of the longest left-hand side: no more keys than this decide
    /// a lookup.
    pub fn longest(&self, mode: MapMode) -> usize {
        self.table(mode).iter().map(|m| m.lhs.len()).max().unwrap_or(0)
    }

    /// The mapping `keys` start with. With `more` (other keys may follow),
    /// keys that are the start of a longer mapping wait for them, as in Vim
    /// (even when a shorter mapping already matches).
    pub fn lookup(&self, mode: MapMode, keys: &[Key], more: bool) -> Lookup<'_> {
        let mut best: Option<&Mapping> = None;
        for m in self.table(mode) {
            if keys.len() < m.lhs.len() {
                if more && m.lhs.starts_with(keys) {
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

    /// `:map {lhs} {rhs}` for `modes`.
    pub fn map(&mut self, modes: &[MapMode], arg: &str, remap: bool) -> Result<(), String> {
        let (lhs_text, rhs_text) = split_args(arg)?;
        if rhs_text.is_empty() {
            return Err("E474: Invalid argument".into());
        }
        let m = Mapping { lhs: self.lhs(lhs_text)?, rhs: self.parse(rhs_text)?, remap, text: (lhs_text.to_string(), rhs_text.to_string()) };
        for &mode in modes {
            let t = &mut self.tables[mode as usize];
            t.retain(|x| x.lhs != m.lhs);
            t.push(m.clone());
        }
        Ok(())
    }

    /// `:unmap {lhs}`: an error if no mode had it.
    pub fn unmap(&mut self, modes: &[MapMode], arg: &str) -> Result<(), String> {
        let (lhs_text, _) = split_args(arg)?;
        let lhs = self.lhs(lhs_text)?;
        let mut found = false;
        for &mode in modes {
            let t = &mut self.tables[mode as usize];
            let n = t.len();
            t.retain(|x| x.lhs != lhs);
            found |= t.len() != n;
        }
        if found {
            Ok(())
        } else {
            Err("E31: No such mapping".into())
        }
    }

    pub fn clear(&mut self, modes: &[MapMode]) {
        for &mode in modes {
            self.tables[mode as usize].clear();
        }
    }

    /// The listing of `:map` / `:map {lhs}`: the mappings of `modes` whose
    /// left side starts with `arg`.
    pub fn list(&self, modes: &[MapMode], arg: &str) -> String {
        let prefix = self.lhs(arg.trim()).unwrap_or_default();
        let mut rows: Vec<String> = Vec::new();
        for (mode, c) in MODES {
            if !modes.contains(&mode) {
                continue;
            }
            for m in self.table(mode).iter().filter(|m| m.lhs.starts_with(&prefix)) {
                rows.push(format!("{c}  {:<12} {} {}", m.text.0, if m.remap { ' ' } else { '*' }, m.text.1));
            }
        }
        if rows.is_empty() {
            "No mapping found".into()
        } else {
            rows.join("\n")
        }
    }
}

/// Split `[<silent>…] {lhs} {rhs}`. The arguments we have no use for are
/// skipped; the ones that would change what the mapping does are refused.
fn split_args(arg: &str) -> Result<(&str, &str), String> {
    let mut s = arg.trim_start();
    loop {
        let lower = s.get(..s.find('>').map_or(0, |i| i + 1)).unwrap_or("").to_ascii_lowercase();
        match lower.as_str() {
            "<silent>" | "<nowait>" | "<unique>" | "<special>" | "<script>" => s = s[lower.len()..].trim_start(),
            "<buffer>" | "<expr>" => return Err(format!("E474: {lower} mappings are not supported")),
            _ => break,
        }
    }
    let end = s.find([' ', '\t']).unwrap_or(s.len());
    Ok((&s[..end], s[end..].trim_start()))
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

    #[test]
    fn define_lookup_and_remove() {
        let mut m = Maps { leader: " ".into(), ..Default::default() };
        m.map(&[MapMode::Normal], "<silent> <Leader>s  :write<CR>", false).unwrap();
        m.map(&[MapMode::Normal], "gc <Plug>(kiri-comment)", true).unwrap();
        m.map(&[MapMode::Normal], "gcc <Cmd>echo 1<Bar>2<CR>x<Nop>", true).unwrap();
        let hit = |m: &Maps, s: &str, more| match m.lookup(MapMode::Normal, &keys(s), more) {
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
        assert!(matches!(m.lookup(MapMode::Insert, &keys("gc"), false), Lookup::None));
        assert!(matches!(m.lookup(MapMode::Visual, &keys("gc"), false), Lookup::Full(_)));
        assert!(matches!(m.lookup(MapMode::Normal, &keys("Y"), true), Lookup::Full(_)));
        m.unmap(&[MapMode::Normal], "Y").unwrap();
        assert!(matches!(m.lookup(MapMode::Normal, &keys("Y"), true), Lookup::None));
        assert_eq!(m.unmap(&[MapMode::Normal], "Y").unwrap_err(), "E31: No such mapping");
        assert!(m.list(&[MapMode::Normal], "g").contains("n  gc             <Plug>(kiri-comment)"));
        assert!(m.list(&[MapMode::Normal], " ").contains("* :write<CR>"));
        assert_eq!(m.list(&[MapMode::Insert], ""), "No mapping found");
        assert!(m.map(&[MapMode::Normal], "x <Cmd>echo", false).is_err());
        assert!(m.map(&[MapMode::Normal], "<expr> x y", false).is_err());
        assert!(m.map(&[MapMode::Normal], "x", false).is_err());
        m.clear(&[MapMode::Normal]);
        assert!(m.is_empty(MapMode::Normal));
    }
}
