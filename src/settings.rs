//! `:set` options.

pub struct Settings {
    pub number: bool,
    pub relativenumber: bool,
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
    /// Keep the undo tree of a file across sessions.
    pub undofile: bool,
    /// Directory for the undo files (one directory, not a list).
    pub undodir: String,
    /// Wait this long (ms) for the rest of a mapping; without `timeout`, forever.
    pub timeout: bool,
    pub timeoutlen: usize,
    /// In the indent, `<Tab>` and `<BS>` go by 'shiftwidth'.
    pub smarttab: bool,
    /// Show tabs, trailing blanks and line ends as 'listchars' says.
    pub list: bool,
    pub listchars: String,
    /// `unnamed` / `unnamedplus`: yank and put without a register use the
    /// system clipboard.
    pub clipboard: String,
    /// Accepted so that a kirirc shared with Neovim loads; kiri never rings
    /// the bell and never takes the mouse.
    pub belloff: String,
    pub mouse: String,
    /// Show full-width spaces (U+3000), which otherwise look like nothing
    /// or like two spaces. Only kiri has this: `silent! set …` in a kirirc
    /// that Neovim reads too.
    pub ideographicspace: bool,
    /// Deep fog (#75): edits from outside are not minded on the way, and
    /// looked at as one diff when it clears. kiri only (`silent! set …`).
    pub deepfog: bool,
    /// Show the marks (`a`-`z`, `A`-`Z`) beside the line numbers, in two
    /// more columns of the gutter. kiri only (`silent! set …`); off.
    pub showmarks: bool,
    /// Show on the status line how many agents are connected (#81). kiri
    /// only (`silent! set …`); on: it costs nothing without `--listen`.
    pub showagents: bool,
    /// The global values of 'makeprg' and 'errorformat', which are
    /// global-local: they apply where a buffer has no value of its own.
    pub makeprg: String,
    pub errorformat: String,
    /// After a file is written, run its 'makeprg' in the background and
    /// fill the quickfix list (#16). kiri only (`silent! set …`); off.
    pub lint: bool,
    /// `auto` (shown when the buffer has signs), `yes` or `no`: the two
    /// cells left of the line numbers for the signs of the quickfix
    /// entries (#16). 'showmarks' uses the same two cells.
    pub signcolumn: String,
    /// Draw the `gui` colours of the highlight groups in 24-bit colour;
    /// off, the `cterm` colours (#62). The default comes from the
    /// environment (`builtin::highlight::truecolor_default`).
    pub termguicolors: bool,
    /// Switch the input source to 'imeabc' (or run 'imecmd') when Insert
    /// mode or the command line is left, when Insert mode is entered, at
    /// start-up and when the terminal gets the focus back (#57). kiri only
    /// (`silent! set …`); off.
    pub imeauto: bool,
    /// The id of the alphanumeric input source (macOS).
    pub imeabc: String,
    /// A shell command run instead of the macOS API; `%s` in it is the id
    /// of the source to switch to. Empty: the API.
    pub imecmd: String,
    /// A file changed outside and the buffer has no changes: read it again
    /// (#39). On, as in Neovim.
    pub autoread: bool,
    /// Playful words in the messages of kiri's own fog features (#39-#41);
    /// off, plain ones. Vim's own messages never change. kiri only; on.
    /// Pick the text with `Settings::humor`.
    pub humor: bool,
    /// What `:Fog` without an argument leaves clear (#106): a number N (the
    /// cursor's line and N lines above and below it), `paragraph` or
    /// `indent`. kiri only (`silent! set …`); `5`.
    pub fogfocus: String,
    /// How the fogs are drawn (#171, `mist`): `auto` (`image` where the
    /// terminal shows Kitty's pictures, else `cells`), `image` (a
    /// translucent picture over the text), `cells` (the fog's colours in
    /// the cells), `flat` (the text in the fog's colour). kiri only; `auto`.
    pub fogstyle: String,
    /// The fog of `image` drifts slowly (#171). kiri only; on.
    pub fogdrift: bool,
    /// Look at the open files again when a buffer is shown and when the
    /// terminal gets the focus back (#39, `builtin::gaslight`). kiri only
    /// (Vim always does); on. `:checktime` works either way.
    pub gaslight: bool,
    /// Opening a file goes back to where its cursor was when it was last
    /// closed (#40, `builtin::brainfog`). kiri only; on.
    pub brainfog: bool,
    /// The kiri plugin's hooks write each Claude Code conversation into
    /// `.kiri/claude/` under kiri's working directory, a file per cell of
    /// the grid (#113). Only the answer of `agent_state` reads it. kiri
    /// only (`silent! set …`); off.
    pub claudelog: bool,
    /// The directory listings and the tree (#14) list the dot files too;
    /// `gh` in a listing flips it. kiri only (`silent! set …`); off.
    pub explorerdotfiles: bool,
    /// The program that opens a file in another application (images and
    /// diagrams of the previews, #34-#36; `builtin::open_external`): a
    /// command, the path added after it. kiri only; `open` on macOS,
    /// `xdg-open` elsewhere (`qlmanage -p`, `code`, ...).
    pub openprg: String,
    /// The program `:Diagram` draws a Mermaid diagram with (#36): `%i` is
    /// the source file, `%o` the image. kiri only (`silent! set …`).
    pub diagramprg: String,
    /// A program that draws a Mermaid diagram as text from its standard
    /// input (`mermaid-ascii`), for the Markdown preview (#36). kiri only;
    /// empty: none.
    pub diagramtext: String,
    /// The program `:Hub` runs (#182): it starts this kiri's hub, or finds
    /// it running, and opens its window. kiri only; `kiri-hub`, which
    /// `cargo install` puts next to kiri.
    pub hubprg: String,
    /// The drawing program `:Draw` runs (#261), the sketch directory
    /// (`.kiri/sketch/` of the working directory) its last argument: it
    /// saves its pictures there. kiri only; `kiri-draw`, from `draw/` of
    /// kiri's repository.
    pub drawprg: String,
    /// How pictures are shown in the terminal (#34, `builtin::picture`):
    /// `kitty` (the Kitty graphics protocol: Ghostty, Kitty), `none`, or
    /// `auto` (kitty when the environment says Ghostty or Kitty). kiri only;
    /// `auto`.
    pub imageprotocol: String,
    /// The languages of `:help`, the first first (#94): `ja,en` when the
    /// locale's variables say Japanese, else `en,ja`.
    pub helplang: String,
    /// The cells of the Ghostty grid (#103, `builtin::grid`): rows split by
    /// `/`, `c` an agent ('gridagents', or a shell), `k` this kiri, `s` the
    /// status, `l` the lookout (`g` too, its letter of before #188). kiri
    /// only; `cccc/kksl`.
    pub ghosttygrid: String,
    /// The commands of the agents' cells of the Ghostty grid, in turn and
    /// the last again for the rest, split by `,` (#166, `builtin::grid`);
    /// the first is `:Agent`'s without one. kiri only; `claude`.
    pub gridagents: String,
    /// The agents of a Ghostty grid made again go on with the conversations
    /// of the one before (`builtin::grid`, `.kiri/grid.json`). kiri only; on.
    pub gridresume: bool,
    /// The language servers (#143, `builtin::lsp`): a buffer whose
    /// 'filetype' has one in 'lspservers' starts it. kiri only (`silent!
    /// set …`); off. A build without the lsp feature takes it and does
    /// nothing.
    pub lsp: bool,
    /// `{filetype}:{command}`, split at commas: the server of each file
    /// type. kiri only; `rust:rust-analyzer`.
    pub lspservers: String,
    /// The global values of the options each buffer has its own copy of:
    /// what a new buffer starts with.
    pub buf: BufOpts,
    /// The global values of the options each window has its own copy of.
    pub win: crate::window::WinOpts,
}

/// Options that are local to a buffer. `:set` changes the buffer's copy and
/// the global value, `:setlocal` only the buffer's, `:setglobal` only the
/// global one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufOpts {
    pub tabstop: usize,
    /// `<Tab>` and `<BS>` in Insert mode count in units of this (0: off).
    pub softtabstop: usize,
    pub shiftwidth: usize,
    pub expandtab: bool,
    pub autoindent: bool,
    pub smartindent: bool,
    pub textwidth: usize,
    /// Set from the file name when a file is read; decides the syntax
    /// colours and the defaults that depend on the language.
    pub filetype: String,
    /// How `gc` writes a comment, with `%s` for the text.
    pub commentstring: String,
    /// The buffer's own 'makeprg' and 'errorformat' (`:setlocal`); empty
    /// when the global value applies.
    pub makeprg: String,
    pub errorformat: String,
}

impl Default for BufOpts {
    fn default() -> Self {
        BufOpts { tabstop: 8, softtabstop: 0, shiftwidth: 4, expandtab: true, autoindent: true, smartindent: true, textwidth: 0, filetype: String::new(), commentstring: String::new(), makeprg: String::new(), errorformat: String::new() }
    }
}

impl BufOpts {
    /// Whether `name` (in full or short) is one of these options.
    pub fn is_local(name: &str) -> bool {
        matches!(
            name,
            "tabstop" | "ts" | "softtabstop" | "sts" | "shiftwidth" | "sw" | "expandtab" | "et" | "autoindent" | "ai" | "smartindent" | "si" | "textwidth" | "tw" | "filetype" | "ft" | "commentstring" | "cms"
        )
    }

    /// Whether `name` is a global-local option: `:set` gives the global
    /// value and clears the buffer's, `:setlocal` gives the buffer's.
    pub fn is_global_local(name: &str) -> bool {
        matches!(name, "makeprg" | "mp" | "errorformat" | "efm")
    }

    /// The buffer's own value of a global-local option.
    pub fn own(&mut self, name: &str) -> Option<&mut String> {
        match name {
            "makeprg" | "mp" => Some(&mut self.makeprg),
            "errorformat" | "efm" => Some(&mut self.errorformat),
            _ => None,
        }
    }
}

impl Options for BufOpts {
    fn opt(&mut self, name: &str) -> Option<(&'static str, Opt<'_>)> {
        Some(match name {
            "tabstop" | "ts" => ("tabstop", Opt::Num(&mut self.tabstop)),
            "softtabstop" | "sts" => ("softtabstop", Opt::Num(&mut self.softtabstop)),
            "shiftwidth" | "sw" => ("shiftwidth", Opt::Num(&mut self.shiftwidth)),
            "expandtab" | "et" => ("expandtab", Opt::Bool(&mut self.expandtab)),
            "autoindent" | "ai" => ("autoindent", Opt::Bool(&mut self.autoindent)),
            "smartindent" | "si" => ("smartindent", Opt::Bool(&mut self.smartindent)),
            "textwidth" | "tw" => ("textwidth", Opt::Num(&mut self.textwidth)),
            "filetype" | "ft" => ("filetype", Opt::Str(&mut self.filetype)),
            "commentstring" | "cms" => ("commentstring", Opt::Str(&mut self.commentstring)),
            "makeprg" | "mp" => ("makeprg", Opt::Str(&mut self.makeprg)),
            "errorformat" | "efm" => ("errorformat", Opt::Str(&mut self.errorformat)),
            _ => return None,
        })
    }
}

/// 'listchars', parsed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListChars {
    pub eol: Option<char>,
    /// First cell, the cells after it, and (three characters given) the last.
    pub tab: Option<(char, char, Option<char>)>,
    pub space: Option<char>,
    pub lead: Option<char>,
    pub trail: Option<char>,
    pub nbsp: Option<char>,
}

impl ListChars {
    pub fn parse(s: &str) -> Result<ListChars, String> {
        let mut l = ListChars::default();
        let bad = || format!("E474: Invalid argument: listchars={s}");
        for item in s.split(',').filter(|i| !i.is_empty()) {
            let (k, v) = item.split_once(':').ok_or_else(bad)?;
            let c: Vec<char> = v.chars().collect();
            let one = || if c.len() == 1 { Ok(Some(c[0])) } else { Err(bad()) };
            match k {
                "eol" => l.eol = one()?,
                "space" => l.space = one()?,
                "lead" => l.lead = one()?,
                "trail" => l.trail = one()?,
                "nbsp" => l.nbsp = one()?,
                "tab" => match c[..] {
                    [a, b] => l.tab = Some((a, b, None)),
                    [a, b, z] => l.tab = Some((a, b, Some(z))),
                    _ => return Err(bad()),
                },
                // Known to Vim, not drawn here.
                "extends" | "precedes" | "conceal" | "multispace" | "leadmultispace" => {}
                _ => return Err(bad()),
            }
        }
        Ok(l)
    }
}

/// Neovim's default 'errorformat'. Here and not in `builtin::quickfix`: the
/// option is there in a build without that feature too.
pub const DEFAULT_EFM: &str = concat!(
    r#"%*[^"]"%f"%*\D%l: %m,"%f"%*\D%l: %m,%-Gg%\?make[%*\d]: *** [%f:%l:%m,%-Gg%\?make: *** [%f:%l:%m,"#,
    r#"%-G%f:%l: (Each undeclared identifier is reported only once,%-G%f:%l: for each function it appears in.),"#,
    r#"%-GIn file included from %f:%l:%c:,%-GIn file included from %f:%l:%c\,,%-GIn file included from %f:%l:%c,"#,
    r#"%-GIn file included from %f:%l,%-G%*[ ]from %f:%l:%c,%-G%*[ ]from %f:%l:,%-G%*[ ]from %f:%l\,,%-G%*[ ]from %f:%l,"#,
    r#"%f:%l:%c:%m,%f(%l):%m,%f:%l:%m,"%f"\, line %l%*\D%c%*[^ ] %m,"#,
    r#"%D%*\a[%*\d]: Entering directory %*[`']%f',%X%*\a[%*\d]: Leaving directory %*[`']%f',"#,
    r#"%D%*\a: Entering directory %*[`']%f',%X%*\a: Leaving directory %*[`']%f',%DMaking %*\a in %f,%f|%l| %m"#
);

impl Default for Settings {
    fn default() -> Self {
        Settings {
            number: true,
            relativenumber: false,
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
            undofile: false,
            undodir: crate::undo::default_dir().to_string_lossy().into_owned(),
            timeout: true,
            timeoutlen: 1000,
            smarttab: true,
            list: false,
            listchars: "tab:> ,trail:-,nbsp:+".into(),
            clipboard: String::new(),
            belloff: "all".into(),
            mouse: String::new(),
            ideographicspace: true,
            deepfog: false,
            showmarks: false,
            showagents: true,
            makeprg: "make".into(),
            errorformat: DEFAULT_EFM.into(),
            lint: false,
            signcolumn: "auto".into(),
            termguicolors: crate::builtin::highlight::truecolor_default(),
            imeauto: false,
            imeabc: "com.apple.keylayout.ABC".into(),
            imecmd: String::new(),
            autoread: true,
            humor: true,
            fogfocus: "5".into(),
            fogstyle: "auto".into(),
            fogdrift: true,
            gaslight: true,
            brainfog: true,
            claudelog: false,
            explorerdotfiles: false,
            openprg: if cfg!(target_os = "macos") { "open" } else { "xdg-open" }.into(),
            diagramprg: "mmdc -i %i -o %o".into(),
            diagramtext: String::new(),
            hubprg: "kiri-hub".into(),
            drawprg: "kiri-draw".into(),
            imageprotocol: "auto".into(),
            helplang: helplang_default(),
            ghosttygrid: "cccc/kksl".into(),
            gridagents: "claude".into(),
            gridresume: true,
            lsp: false,
            lspservers: "rust:rust-analyzer".into(),
            buf: BufOpts::default(),
            win: Default::default(),
        }
    }
}

/// 'helplang' from the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is
/// set, as the locale is chosen.
fn helplang_default() -> String {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()).unwrap_or_default();
    if locale.starts_with("ja") { "ja,en" } else { "en,ja" }.into()
}

pub enum Opt<'a> {
    Bool(&'a mut bool),
    Num(&'a mut usize),
    Str(&'a mut String),
}

/// The names shown by `:set` without arguments, in this order.
pub const ALL: &[&str] = &[
    "number", "relativenumber", "tabstop", "shiftwidth", "expandtab", "autoindent", "smartindent", "ignorecase", "smartcase", "hlsearch", "incsearch", "wrapscan", "scrolloff", "syntax",
    "cursorline", "splitbelow", "splitright", "startofline", "wrap", "textwidth", "undofile", "undodir", "timeout", "timeoutlen", "softtabstop", "smarttab", "list", "listchars", "clipboard",
    "belloff", "mouse", "filetype", "commentstring", "ideographicspace", "deepfog", "showmarks", "showagents",
    "makeprg", "errorformat", "lint", "signcolumn", "termguicolors", "imeauto", "imeabc", "imecmd",
    "autoread", "humor", "fogfocus", "fogstyle", "fogdrift", "gaslight", "brainfog", "claudelog", "explorerdotfiles", "openprg", "diagramprg", "diagramtext", "hubprg", "drawprg", "imageprotocol",
    "helplang", "ghosttygrid", "gridagents", "gridresume", "lsp", "lspservers",
];

/// A set of options that `:set` arguments can be applied to.
pub trait Options {
    /// The option `name` (full or short): its full name and its value.
    fn opt(&mut self, name: &str) -> Option<(&'static str, Opt<'_>)>;

    fn opt_is_bool(&mut self, name: &str) -> bool {
        matches!(self.opt(name), Some((_, Opt::Bool(_))))
    }

    /// `name` as `:set` shows it.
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

    /// Apply one `:set` argument (`opt`, `noopt`, `opt!`, `invopt`,
    /// `opt=value`, `opt?`). Returns the text to show, if any.
    fn set_arg(&mut self, a: &str) -> Result<Option<String>, String> {
        if let Some((k, v)) = a.split_once('=') {
            let (_, o) = self.opt(k).ok_or_else(|| format!("E518: Unknown option: {k}"))?;
            match o {
                Opt::Num(n) => *n = v.parse().map_err(|_| format!("E521: Number required after =: {a}"))?,
                Opt::Str(s) => {
                    // Checked before it is taken: a bad value changes nothing.
                    match k {
                        "listchars" | "lcs" => drop(ListChars::parse(v)?),
                        "clipboard" | "cb" if v.split(',').any(|x| !matches!(x, "" | "unnamed" | "unnamedplus")) => return Err(format!("E474: Invalid argument: {a}")),
                        "signcolumn" | "scl" if !matches!(v, "auto" | "yes" | "no") => return Err(format!("E474: Invalid argument: {a}")),
                        "imageprotocol" if !matches!(v, "auto" | "kitty" | "none") => return Err(format!("E474: Invalid argument: {a}")),
                        "fogstyle" if !matches!(v, "auto" | "image" | "cells" | "flat") => return Err(format!("E474: Invalid argument: {a}")),
                        // Checked in every build, as `:Fog` reads it (#106).
                        "fogfocus" if !(matches!(v, "paragraph" | "indent") || v.parse::<usize>().is_ok_and(|n| n > 0)) => return Err(format!("E474: Invalid argument: {a}")),
                        // A build without the grid takes any value (one kirirc for all).
                        #[cfg(feature = "ghostty")]
                        "ghosttygrid" => {
                            if let Err(e) = crate::builtin::grid::parse(v) {
                                return Err(format!("E474: Invalid argument: {a} ({e})"));
                            }
                        }
                        #[cfg(feature = "ghostty")]
                        "gridagents" => {
                            if let Err(e) = crate::builtin::grid::agents(v) {
                                return Err(format!("E474: Invalid argument: {a} ({e})"));
                            }
                        }
                        #[cfg(feature = "lsp")]
                        "lspservers" => {
                            if let Err(e) = crate::builtin::lsp::servers(v) {
                                return Err(format!("E474: Invalid argument: {a} ({e})"));
                            }
                        }
                        _ => {}
                    }
                    *s = v.to_string();
                }
                Opt::Bool(_) => return Err(format!("E474: Invalid argument: {a}")),
            }
            return Ok(None);
        }
        if let Some(k) = a.strip_suffix('?') {
            return self.show(k).map(Some).ok_or_else(|| format!("E518: Unknown option: {k}"));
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
            Opt::Num(_) | Opt::Str(_) => return Ok(self.show(name)),
        }
        Ok(None)
    }
}

/// Give option `name` of `to` the value it has in `from` (`:set` changes
/// the buffer's value, then makes the global one the same).
pub fn copy_opt(from: &mut impl Options, to: &mut impl Options, name: &str) {
    if let (Some((_, f)), Some((_, t))) = (from.opt(name), to.opt(name)) {
        match (f, t) {
            (Opt::Bool(a), Opt::Bool(b)) => *b = *a,
            (Opt::Num(a), Opt::Num(b)) => *b = *a,
            (Opt::Str(a), Opt::Str(b)) => b.clone_from(a),
            _ => {}
        }
    }
}

/// The option an argument of `:set` names (`noet`, `et!`, `ts=4`, `ts?`).
pub fn arg_name(a: &str) -> &str {
    let k = a.split_once('=').map_or(a, |(k, _)| k).trim_end_matches(['?', '!']);
    [k.strip_prefix("no"), k.strip_prefix("inv")].into_iter().flatten().find(|k| BufOpts::is_local(k) || crate::window::WinOpts::is_local(k)).unwrap_or(k)
}

impl Options for Settings {
    fn opt(&mut self, name: &str) -> Option<(&'static str, Opt<'_>)> {
        if BufOpts::is_local(name) {
            return self.buf.opt(name);
        }
        if crate::window::WinOpts::is_local(name) {
            return self.win.opt(name);
        }
        Some(match name {
            "number" | "nu" => ("number", Opt::Bool(&mut self.number)),
            "relativenumber" | "rnu" => ("relativenumber", Opt::Bool(&mut self.relativenumber)),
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
            "undofile" | "udf" => ("undofile", Opt::Bool(&mut self.undofile)),
            "undodir" | "udir" => ("undodir", Opt::Str(&mut self.undodir)),
            "timeout" | "to" => ("timeout", Opt::Bool(&mut self.timeout)),
            "timeoutlen" | "tm" => ("timeoutlen", Opt::Num(&mut self.timeoutlen)),
            "smarttab" | "sta" => ("smarttab", Opt::Bool(&mut self.smarttab)),
            "list" => ("list", Opt::Bool(&mut self.list)),
            "listchars" | "lcs" => ("listchars", Opt::Str(&mut self.listchars)),
            "clipboard" | "cb" => ("clipboard", Opt::Str(&mut self.clipboard)),
            "belloff" | "bo" => ("belloff", Opt::Str(&mut self.belloff)),
            "mouse" => ("mouse", Opt::Str(&mut self.mouse)),
            "ideographicspace" | "ids" => ("ideographicspace", Opt::Bool(&mut self.ideographicspace)),
            "deepfog" => ("deepfog", Opt::Bool(&mut self.deepfog)),
            "showmarks" => ("showmarks", Opt::Bool(&mut self.showmarks)),
            "showagents" => ("showagents", Opt::Bool(&mut self.showagents)),
            "makeprg" | "mp" => ("makeprg", Opt::Str(&mut self.makeprg)),
            "errorformat" | "efm" => ("errorformat", Opt::Str(&mut self.errorformat)),
            "lint" => ("lint", Opt::Bool(&mut self.lint)),
            "signcolumn" | "scl" => ("signcolumn", Opt::Str(&mut self.signcolumn)),
            "termguicolors" | "tgc" => ("termguicolors", Opt::Bool(&mut self.termguicolors)),
            "imeauto" => ("imeauto", Opt::Bool(&mut self.imeauto)),
            "imeabc" => ("imeabc", Opt::Str(&mut self.imeabc)),
            "imecmd" => ("imecmd", Opt::Str(&mut self.imecmd)),
            "autoread" | "ar" => ("autoread", Opt::Bool(&mut self.autoread)),
            "humor" => ("humor", Opt::Bool(&mut self.humor)),
            "fogfocus" => ("fogfocus", Opt::Str(&mut self.fogfocus)),
            "fogstyle" => ("fogstyle", Opt::Str(&mut self.fogstyle)),
            "fogdrift" => ("fogdrift", Opt::Bool(&mut self.fogdrift)),
            "gaslight" => ("gaslight", Opt::Bool(&mut self.gaslight)),
            "brainfog" => ("brainfog", Opt::Bool(&mut self.brainfog)),
            "claudelog" => ("claudelog", Opt::Bool(&mut self.claudelog)),
            "explorerdotfiles" => ("explorerdotfiles", Opt::Bool(&mut self.explorerdotfiles)),
            "openprg" => ("openprg", Opt::Str(&mut self.openprg)),
            "diagramprg" => ("diagramprg", Opt::Str(&mut self.diagramprg)),
            "diagramtext" => ("diagramtext", Opt::Str(&mut self.diagramtext)),
            "hubprg" => ("hubprg", Opt::Str(&mut self.hubprg)),
            "drawprg" => ("drawprg", Opt::Str(&mut self.drawprg)),
            "imageprotocol" => ("imageprotocol", Opt::Str(&mut self.imageprotocol)),
            "helplang" | "hlg" => ("helplang", Opt::Str(&mut self.helplang)),
            "ghosttygrid" => ("ghosttygrid", Opt::Str(&mut self.ghosttygrid)),
            "gridagents" => ("gridagents", Opt::Str(&mut self.gridagents)),
            "gridresume" => ("gridresume", Opt::Bool(&mut self.gridresume)),
            "lsp" => ("lsp", Opt::Bool(&mut self.lsp)),
            "lspservers" => ("lspservers", Opt::Str(&mut self.lspservers)),
            _ => return None,
        })
    }

}

impl Settings {
    /// One of two texts of a kiri message: `playful` with 'humor', `plain`
    /// without (#39-#41).
    pub fn humor<T>(&self, playful: T, plain: T) -> T {
        if self.humor { playful } else { plain }
    }

    /// Apply `:set` arguments to the global values. Returns text to display
    /// (for `opt?`, or all options when there are no arguments).
    pub fn apply(&mut self, args: &str) -> Result<Option<String>, String> {
        let mut shown = Vec::new();
        if args.trim().is_empty() || args.trim() == "all" {
            shown.extend(ALL.iter().filter_map(|n| self.show(n)));
        }
        for a in args.split_whitespace().filter(|a| *a != "all") {
            if a.starts_with('"') {
                break; // the rest of the line is a comment
            }
            shown.extend(self.set_arg(a)?);
        }
        Ok(if shown.is_empty() { None } else { Some(shown.join("  ")) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set() {
        let mut s = Settings::default();
        s.apply("nonu ts=4 rnu").unwrap();
        assert!(!s.number && s.relativenumber && s.buf.tabstop == 4);
        s.apply("nu! invrnu").unwrap();
        assert!(s.number && !s.relativenumber);
        assert!(s.apply("bogus").is_err());
        assert_eq!(s.apply("ts?").unwrap().unwrap().trim(), "tabstop=4");
        s.apply("udf undodir=~/.cache/undo").unwrap();
        assert!(s.undofile);
        assert_eq!(s.apply("udir?").unwrap().unwrap().trim(), "undodir=~/.cache/undo");
        assert!(s.apply("noundodir").is_err());
        s.apply("sts=4 nosta list lcs=eol:$,tab:>.,trail:_ cb=unnamedplus mouse= belloff=all").unwrap();
        assert!(s.buf.softtabstop == 4 && !s.smarttab && s.list && s.mouse.is_empty());
        let l = ListChars::parse(&s.listchars).unwrap();
        assert_eq!((l.eol, l.tab, l.trail, l.space), (Some('$'), Some(('>', '.', None)), Some('_'), None));
        assert_eq!(ListChars::parse("tab:<->,lead:.,extends:>").unwrap().tab, Some(('<', '-', Some('>'))));
        for bad in ["lcs=tab:x", "lcs=eol:ab", "lcs=bogus:x", "lcs=eol", "cb=nosuch"] {
            assert!(s.apply(bad).is_err(), "{bad}");
        }
        assert_eq!(s.listchars, "eol:$,tab:>.,trail:_");
        s.apply("scl=yes").unwrap();
        assert_eq!(s.signcolumn, "yes");
        assert!(s.apply("scl=sometimes").is_err());
        s.apply("fogfocus=indent fogfocus=12").unwrap();
        assert_eq!(s.fogfocus, "12");
        for bad in ["fogfocus=0", "fogfocus=-3", "fogfocus=lines", "fogfocus="] {
            assert!(s.apply(bad).is_err(), "{bad}");
        }
        assert_eq!(s.fogfocus, "12");
        s.apply("tm=300 noto \" a comment").unwrap();
        assert!(s.timeoutlen == 300 && !s.timeout);
    }
}
