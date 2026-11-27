//! Colour schemes (#62): every colour kiri draws comes from a table of
//! named highlight groups, as in Vim (`Comment`, `StatusLine`, …, and
//! kiri's own `Kiri…` groups), changed with `:highlight` and swapped with
//! `:colorscheme`.
//!
//! Nothing is made at start-up: the schemes are static tables (`desert`
//! lists only what it changes from `default`), and `:highlight` keeps its
//! changes in a list on top. The renderer asks for a `Palette` per window:
//! every group kiri draws, links followed, as a terminal style.
//!
//! 'termguicolors' picks the side of a group: on, its `gui` colours as
//! 24-bit colour; off, its `cterm` colours (256-colour numbers). A group
//! that sets nothing on that side takes the other one (the gui colours as
//! the nearest of the 256), so the `default` scheme, which is cterm only,
//! looks the same either way.

use crossterm::style::Color;

use crate::editor::Editor;
use crate::render::Style;

/// The attributes of `cterm=` and `gui=`, in the order Neovim shows them.
const FLAGS: [(&str, u8); 7] = [("bold", 1), ("standout", 2), ("underline", 4), ("undercurl", 8), ("italic", 16), ("reverse", 32), ("strikethrough", 64)];

/// What `:highlight` gives a group (colours as 256-colour numbers and as
/// `0xrrggbb`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attr {
    pub cterm: u8,
    pub ctermfg: Option<u8>,
    pub ctermbg: Option<u8>,
    pub gui: u8,
    pub guifg: Option<u32>,
    pub guibg: Option<u32>,
}

impl Attr {
    fn is_empty(&self) -> bool {
        *self == Attr::default()
    }

    fn cterm_set(&self) -> bool {
        self.cterm != 0 || self.ctermfg.is_some() || self.ctermbg.is_some()
    }

    fn gui_set(&self) -> bool {
        self.gui != 0 || self.guifg.is_some() || self.guibg.is_some()
    }

    fn colors(&self, gui: bool) -> bool {
        if gui { self.guifg.is_some() || self.guibg.is_some() } else { self.ctermfg.is_some() || self.ctermbg.is_some() }
    }
}

/// A group in a static table: cterm colours (-1: none), gui colours (-1:
/// none), the same attributes for both, and the group it links to ("").
type Entry = (&'static str, Attr, &'static str);

const fn opt8(n: i16) -> Option<u8> {
    if n < 0 { None } else { Some(n as u8) }
}

const fn opt24(n: i32) -> Option<u32> {
    if n < 0 { None } else { Some(n as u32) }
}

/// Colours for both sides.
const fn both(flags: u8, fg: i16, bg: i16, gfg: i32, gbg: i32) -> (Attr, &'static str) {
    (Attr { cterm: flags, ctermfg: opt8(fg), ctermbg: opt8(bg), gui: flags, guifg: opt24(gfg), guibg: opt24(gbg) }, "")
}

/// Only cterm colours (which 'termguicolors' then uses too).
const fn c(flags: u8, fg: i16, bg: i16) -> (Attr, &'static str) {
    both(flags, fg, bg, -1, -1)
}

const fn link(to: &'static str) -> (Attr, &'static str) {
    (Attr { cterm: 0, ctermfg: None, ctermbg: None, gui: 0, guifg: None, guibg: None }, to)
}

const NONE: (Attr, &str) = link("");
const BOLD: u8 = 1;
const REVERSE: u8 = 32;
const UNDERLINE: u8 = 4;
const ITALIC: u8 = 16;
const STRIKE: u8 = 64;

macro_rules! groups {
    ($($name:ident = $def:expr,)*) => {
        /// The groups kiri draws, in the order `:highlight` lists them.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Hl { $($name),* }

        /// The `default` scheme: the look kiri always had.
        const DEFAULT: &[Entry] = &[$((stringify!($name), $def.0, $def.1)),*];
    };
}

groups! {
    Normal = NONE,
    Comment = c(0, 8, -1),
    Constant = c(0, 14, -1),
    String = c(0, 10, -1),
    Number = link("Constant"),
    Identifier = c(0, 12, -1),
    Function = link("Identifier"),
    Statement = c(0, 13, -1),
    Keyword = link("Statement"),
    Type = c(0, 11, -1),
    PreProc = c(0, 13, -1),
    Special = c(0, 14, -1),
    Title = c(BOLD, 13, -1),
    Added = c(0, 10, -1),
    Removed = c(0, 9, -1),
    LineNr = c(0, 8, -1),
    CursorLineNr = c(0, 11, -1),
    CursorLine = c(0, -1, 236),
    SignColumn = NONE,
    StatusLine = c(REVERSE, -1, -1),
    StatusLineNC = c(0, 7, 238),
    TabLine = c(0, 7, 238),
    TabLineSel = c(BOLD, -1, -1),
    TabLineFill = link("TabLine"),
    Search = c(0, 0, 11),
    IncSearch = c(0, 0, 3),
    Visual = c(REVERSE, -1, -1),
    Folded = c(0, 8, 236),
    FoldColumn = link("SignColumn"),
    NonText = c(0, 12, -1),
    EndOfBuffer = link("NonText"),
    Whitespace = c(0, 8, -1),
    SpecialKey = c(0, 12, -1),
    ErrorMsg = c(BOLD, 9, -1),
    WarningMsg = c(0, 9, -1),
    ModeMsg = c(BOLD, -1, -1),
    MoreMsg = c(0, 10, -1),
    Question = c(0, 10, -1),
    Directory = c(0, 12, -1),
    DiffAdd = c(0, -1, 22),
    DiffChange = c(0, -1, 239),
    DiffDelete = c(BOLD, 9, -1),
    DiffText = c(0, -1, 30),
    VertSplit = c(0, 8, -1),
    WinSeparator = link("VertSplit"),
    Pmenu = c(0, -1, 236),
    PmenuSel = c(BOLD, 0, 14),
    FloatBorder = c(0, 8, 236),
    FloatTitle = c(BOLD, 13, 236),
    KiriModeNormal = c(BOLD, 0, 12),
    KiriModeInsert = c(BOLD, 0, 10),
    KiriModeReplace = c(BOLD, 0, 9),
    KiriModeVisual = c(BOLD, 0, 13),
    KiriAgentsWaiting = c(BOLD, 0, 11),
    // The fogs (#171): the fog's colour (the text in it for `flat` and
    // `cells`, the picture of `image`), and the spots of `cells`. `:Fog`
    // grey, `:FogOfWar` a dark shroud, the deep fog white.
    KiriFog = c(0, 244, 237),
    KiriFogOfWar = c(0, 240, 234),
    KiriDeepFog = c(0, 251, 240),
    KiriIdeographicSpace = c(0, -1, 2),
    KiriMark = c(0, 14, -1),
    KiriMarked = c(BOLD, 11, -1),
    KiriSignError = c(0, 9, -1),
    KiriSignWarning = c(0, 11, -1),
    KiriSignInfo = c(0, 12, -1),
    KiriPreviewHeading1 = c(BOLD, 13, -1),
    KiriPreviewHeading2 = c(BOLD, 12, -1),
    KiriPreviewHeading3 = c(BOLD, 10, -1),
    KiriPreviewHeading4 = c(BOLD, 11, -1),
    KiriPreviewHeading5 = c(BOLD, 14, -1),
    KiriPreviewHeading6 = c(BOLD, 7, -1),
    KiriPreviewMarker = c(0, 8, -1),
    KiriPreviewStrong = c(BOLD, -1, -1),
    KiriPreviewEmphasis = c(ITALIC, -1, -1),
    KiriPreviewStrike = c(STRIKE, -1, -1),
    KiriPreviewCode = c(0, 11, 236),
    KiriPreviewCodeBlock = c(0, -1, 235),
    KiriPreviewLink = c(UNDERLINE, 12, -1),
    KiriPreviewUrl = c(0, 8, -1),
    KiriPreviewQuote = link("Comment"),
    KiriPreviewImage = c(0, 14, -1),
    KiriPreviewTableHead = c(BOLD, -1, -1),
}

const COUNT: usize = DEFAULT.len();

/// `desert`, as Neovim 0.12 reports it with `:highlight` (both sides);
/// the groups not here are `default`'s.
const DESERT: &[Entry] = &[
    ("Normal", both(0, 231, 236, 0xffffff, 0x333333).0, ""),
    ("Comment", both(0, 81, -1, 0x6dceeb, -1).0, ""),
    ("Constant", both(0, 217, -1, 0xffa0a0, -1).0, ""),
    ("String", NONE.0, "Constant"),
    ("Identifier", both(0, 120, -1, 0x89fb98, -1).0, ""),
    ("Statement", both(BOLD, 186, -1, 0xf0e68c, -1).0, ""),
    ("Type", both(BOLD, 143, -1, 0xbdb76b, -1).0, ""),
    ("PreProc", both(0, 167, -1, 0xcd5c5c, -1).0, ""),
    ("Special", both(0, 222, -1, 0xffde9b, -1).0, ""),
    ("Title", both(BOLD, 167, -1, 0xcd5c5c, -1).0, ""),
    ("Added", both(0, 10, -1, 0x32cd32, -1).0, ""),
    ("Removed", both(0, 9, -1, 0xff0000, -1).0, ""),
    ("LineNr", both(0, 226, -1, 0xeeee00, -1).0, ""),
    ("CursorLineNr", both(BOLD, 226, -1, 0xeeee00, -1).0, ""),
    ("CursorLine", both(0, -1, 241, -1, 0x666666).0, ""),
    ("StatusLine", both(0, 236, 144, 0x333333, 0xc2bfa5).0, ""),
    ("StatusLineNC", both(0, 242, 144, 0x7f7f8c, 0xc2bfa5).0, ""),
    ("TabLine", both(0, 236, 144, 0x333333, 0xc2bfa5).0, ""),
    ("TabLineSel", both(0, 236, 186, 0x333333, 0xf0e68c).0, ""),
    ("TabLineFill", both(0, -1, 144, -1, 0xc2bfa5).0, ""),
    ("Search", both(0, 186, 242, 0xf0e68c, 0x7f7f8c).0, ""),
    ("IncSearch", both(0, 186, 172, 0xf0e68c, 0xcd853f).0, ""),
    ("Visual", both(0, 186, 64, 0xf0e68c, 0x6b8e24).0, ""),
    ("Folded", both(0, 226, 239, 0xeeee00, 0x4d4d4d).0, ""),
    ("FoldColumn", both(0, 226, 239, 0xeeee00, 0x4d4d4d).0, ""),
    ("NonText", both(0, 81, 239, 0x6dceeb, 0x4d4d4d).0, ""),
    ("Whitespace", NONE.0, "NonText"),
    ("SpecialKey", both(0, 112, -1, 0x9acd32, -1).0, ""),
    ("ErrorMsg", both(REVERSE, 196, 231, 0xff0000, 0xffffff).0, ""),
    ("WarningMsg", both(BOLD, 167, -1, 0xcd5c5c, -1).0, ""),
    ("ModeMsg", both(BOLD, 222, -1, 0xffde9b, -1).0, ""),
    ("MoreMsg", both(BOLD, 112, -1, 0x9acd32, -1).0, ""),
    ("Question", both(BOLD, 120, -1, 0x89fb98, -1).0, ""),
    ("Directory", both(0, 81, -1, 0x6dceeb, -1).0, ""),
    ("DiffAdd", both(0, 231, 65, 0xffffff, 0x5f875f).0, ""),
    ("DiffChange", both(0, 231, 67, 0xffffff, 0x5f87af).0, ""),
    ("DiffDelete", both(0, 231, 133, 0xffffff, 0xaf5faf).0, ""),
    ("DiffText", both(0, 16, 251, 0x000000, 0xc6c6c6).0, ""),
    ("VertSplit", both(0, 242, 144, 0x7f7f8c, 0xc2bfa5).0, ""),
];

/// The built-in colour schemes: their names and what they change from
/// `default`.
const SCHEMES: [(&str, &[Entry]); 2] = [("default", &[]), ("desert", DESERT)];

/// The colour names of `ctermfg=` / `guifg=`: the number Neovim gives them
/// with 256 colours, and their 24-bit colour.
const NAMES: [(&str, u8, u32); 27] = [
    ("black", 0, 0x000000),
    ("darkblue", 4, 0x00008b),
    ("darkgreen", 2, 0x006400),
    ("darkcyan", 6, 0x008b8b),
    ("darkred", 1, 0x8b0000),
    ("darkmagenta", 5, 0x8b008b),
    ("brown", 130, 0xa52a2a),
    ("darkyellow", 3, 0xbbbb00),
    ("gray", 248, 0x808080),
    ("grey", 248, 0x808080),
    ("lightgray", 7, 0xd3d3d3),
    ("lightgrey", 7, 0xd3d3d3),
    ("darkgray", 242, 0xa9a9a9),
    ("darkgrey", 242, 0xa9a9a9),
    ("blue", 12, 0x0000ff),
    ("lightblue", 81, 0xadd8e6),
    ("green", 10, 0x008000),
    ("lightgreen", 121, 0x90ee90),
    ("cyan", 14, 0x00ffff),
    ("lightcyan", 159, 0xe0ffff),
    ("red", 9, 0xff0000),
    ("lightred", 224, 0xffbbbb),
    ("magenta", 13, 0xff00ff),
    ("lightmagenta", 225, 0xffbbff),
    ("yellow", 11, 0xffff00),
    ("lightyellow", 229, 0xffffe0),
    ("white", 15, 0xffffff),
];

/// More names for `guifg=` only.
const GUI_NAMES: [(&str, u32); 10] = [
    ("orange", 0xffa500),
    ("purple", 0x800080),
    ("seagreen", 0x2e8b57),
    ("slateblue", 0x6a5acd),
    ("violet", 0xee82ee),
    ("gold", 0xffd700),
    ("pink", 0xffc0cb),
    ("navy", 0x000080),
    ("limegreen", 0x32cd32),
    ("dodgerblue", 0x1e90ff),
];

/// What `:highlight` set for a group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Def {
    attr: Attr,
    link: Option<String>,
}

/// A group as it is now, wherever it is defined.
struct Found<'a> {
    name: &'a str,
    attr: Attr,
    link: Option<&'a str>,
}

/// The highlight groups: a scheme, and `:highlight`'s changes on top.
#[derive(Default)]
pub struct Highlights {
    /// Index in `SCHEMES`.
    scheme: usize,
    /// The groups `:highlight` changed or made, as they are named.
    changed: Vec<(String, Def)>,
}

/// Every group kiri draws, resolved for the terminal (see `Highlights::palette`).
pub struct Palette([Style; COUNT]);

impl Palette {
    /// The group's own style, to draw over what is there.
    pub fn get(&self, h: Hl) -> Style {
        self.0[h as usize]
    }

    /// The group's style on `Normal`, for a cell drawn afresh.
    pub fn full(&self, h: Hl) -> Style {
        self.0[Hl::Normal as usize].over(self.0[h as usize])
    }
}

impl Highlights {
    fn find(&self, name: &str) -> Option<Found<'_>> {
        if let Some((n, d)) = self.changed.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Some(Found { name: n, attr: d.attr, link: d.link.as_deref() });
        }
        let in_table = |t: &'static [Entry]| t.iter().find(|e| e.0.eq_ignore_ascii_case(name)).map(|e| Found { name: e.0, attr: e.1, link: (!e.2.is_empty()).then_some(e.2) });
        in_table(SCHEMES[self.scheme].1).or_else(|| in_table(DEFAULT))
    }

    /// The attributes a group draws with: its own, or those of the group it
    /// links to.
    fn resolve<'a>(&'a self, mut name: &'a str) -> Attr {
        for _ in 0..100 {
            match self.find(name) {
                Some(Found { attr, link: Some(l), .. }) if attr.is_empty() => name = l,
                Some(f) => return f.attr,
                None => break,
            }
        }
        Attr::default()
    }

    /// The styles of all groups kiri draws, for 'termguicolors' `tgc`.
    pub fn palette(&self, tgc: bool) -> Palette {
        let mut p = [Style::default(); COUNT];
        for (st, e) in p.iter_mut().zip(DEFAULT) {
            *st = style(self.resolve(e.0), tgc);
        }
        Palette(p)
    }

    fn set(&mut self, name: &str, def: Def) {
        match self.changed.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some(e) => e.1 = def,
            None => {
                // A group of the scheme keeps the name it has there.
                let name = self.find(name).map_or(name, |f| f.name).to_string();
                self.changed.push((name, def));
            }
        }
    }

    /// The name of the colour scheme in use.
    pub fn scheme_name(&self) -> &'static str {
        SCHEMES[self.scheme].0
    }

    /// `:highlight` with arguments: one group's line, all of them, or
    /// changes. Returns the text to show.
    pub fn command(&mut self, bang: bool, arg: &str) -> Result<Option<String>, String> {
        let mut args: Vec<&str> = arg.split_whitespace().collect();
        if args.is_empty() {
            let mut names: Vec<&str> = DEFAULT.iter().map(|e| e.0).collect();
            names.extend(self.changed.iter().map(|(n, _)| n.as_str()).filter(|n| !DEFAULT.iter().any(|e| e.0.eq_ignore_ascii_case(n))));
            return Ok(Some(names.iter().filter_map(|n| self.find(n)).map(|f| line(&f)).collect::<Vec<_>>().join("\n")));
        }
        if args[0] == "clear" {
            match args.get(1) {
                None => *self = Highlights::default(),
                Some(g) if self.find(g).is_some() => self.set(g, Def::default()),
                Some(_) => {}
            }
            return Ok(None);
        }
        let default = args[0] == "default";
        if default {
            args.remove(0);
        }
        let has_own = |h: &Highlights, g: &str| h.find(g).is_some_and(|f| !f.attr.is_empty());
        let linked = |h: &Highlights, g: &str| h.find(g).is_some_and(|f| f.link.is_some());
        if args.first() == Some(&"link") {
            let rest = &args[1..];
            if rest.len() != 2 {
                let n = if rest.len() < 2 { "E412: Not enough arguments" } else { "E413: Too many arguments" };
                return Err(format!("{n}: \":highlight link {}\"", rest.join(" ")));
            }
            let (from, to) = (rest[0], rest[1]);
            // A group with colours of its own keeps them, unless `:hi!`.
            if (default && (has_own(self, from) || linked(self, from))) || (has_own(self, from) && !bang) {
                return Ok(None);
            }
            let link = (!to.eq_ignore_ascii_case("NONE")).then(|| to.to_string());
            self.set(from, Def { attr: Attr::default(), link });
            return Ok(None);
        }
        let Some((&group, keys)) = args.split_first() else {
            return Ok(None);
        };
        if keys.is_empty() {
            return self.find(group).map(|f| Some(line(&f))).ok_or_else(|| format!("E411: Highlight group not found: {group}"));
        }
        let mut attr = self.find(group).map(|f| f.attr).unwrap_or_default();
        for k in keys {
            let (key, v) = k.split_once('=').ok_or_else(|| format!("E416: Missing equal sign: {k}"))?;
            let cterm = || cterm_colour(v).ok_or_else(|| format!("E421: Color name or number not recognized: {k}"));
            match key.to_ascii_lowercase().as_str() {
                "ctermfg" => attr.ctermfg = cterm()?,
                "ctermbg" => attr.ctermbg = cterm()?,
                "guifg" => attr.guifg = gui_colour(v),
                "guibg" => attr.guibg = gui_colour(v),
                "cterm" => attr.cterm = flags(v)?,
                "gui" => attr.gui = flags(v)?,
                // Known to Neovim, not drawn here.
                "term" | "start" | "stop" | "guisp" | "font" | "blend" | "ctermul" | "ctermfont" => {}
                _ => return Err(format!("E423: Illegal argument: {k}")),
            }
        }
        if default && (has_own(self, group) || linked(self, group)) {
            return Ok(None);
        }
        // Colours of its own replace a link.
        self.set(group, Def { attr, link: None });
        Ok(None)
    }

    /// `:colorscheme {name}`: one of the built-in schemes, in place of
    /// the colours there are now.
    pub fn colorscheme(&mut self, name: &str) -> Result<(), String> {
        let i = SCHEMES.iter().position(|s| s.0 == name).ok_or_else(|| format!("E185: Cannot find color scheme '{name}'"))?;
        *self = Highlights { scheme: i, changed: Vec::new() };
        Ok(())
    }
}

/// `:highlight` and `:colorscheme`; None for other commands.
pub fn ex(ed: &mut Editor, name: &str, bang: bool, arg: &str) -> Option<Result<(), String>> {
    let is = |full: &str, min: usize| name.len() >= min && full.starts_with(name);
    if is("highlight", 2) {
        let arg = arg.split('"').next().unwrap_or_default();
        Some(ed.hl.command(bang, arg).map(|out| {
            if let Some(s) = out {
                let s = if s.contains('\n') { s + "\nPress ENTER to continue" } else { s };
                ed.info(s);
            }
        }))
    } else if is("colorscheme", 4) {
        let arg = arg.trim();
        if arg.is_empty() {
            let s = ed.hl.scheme_name();
            ed.info(s);
            return Some(Ok(()));
        }
        Some(ed.hl.colorscheme(arg))
    } else {
        None
    }
}

/// The line `:highlight` shows for a group.
fn line(f: &Found) -> String {
    let a = f.attr;
    let mut v = Vec::new();
    let names = |bits: u8| FLAGS.iter().filter(|(_, b)| bits & b != 0).map(|(n, _)| *n).collect::<Vec<_>>().join(",");
    if a.cterm != 0 {
        v.push(format!("cterm={}", names(a.cterm)));
    }
    v.extend(a.ctermfg.map(|n| format!("ctermfg={n}")));
    v.extend(a.ctermbg.map(|n| format!("ctermbg={n}")));
    if a.gui != 0 {
        v.push(format!("gui={}", names(a.gui)));
    }
    v.extend(a.guifg.map(|n| format!("guifg=#{n:06x}")));
    v.extend(a.guibg.map(|n| format!("guibg=#{n:06x}")));
    let desc = match (v.is_empty(), f.link) {
        (true, Some(l)) => format!("links to {l}"),
        (true, None) => "cleared".to_string(),
        (false, _) => v.join(" "),
    };
    format!("{:<14} xxx {desc}", f.name)
}

/// `ctermfg=` / `ctermbg=`: a number, a colour name or NONE (`Some(None)`).
fn cterm_colour(v: &str) -> Option<Option<u8>> {
    if v.eq_ignore_ascii_case("none") {
        return Some(None);
    }
    if let Ok(n) = v.parse::<u8>() {
        return Some(Some(n));
    }
    NAMES.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(v)).map(|&(_, n, _)| Some(n))
}

/// `guifg=` / `guibg=`: `#rrggbb` or a colour name. Like Neovim, anything
/// else (and NONE) leaves no colour, without an error.
fn gui_colour(v: &str) -> Option<u32> {
    if let Some(hex) = v.strip_prefix('#') {
        return (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok()).flatten();
    }
    NAMES.iter().map(|&(n, _, rgb)| (n, rgb)).chain(GUI_NAMES).find(|(n, _)| n.eq_ignore_ascii_case(v)).map(|(_, rgb)| rgb)
}

/// `cterm=` / `gui=`: attributes separated by commas, or NONE.
fn flags(v: &str) -> Result<u8, String> {
    let mut bits = 0;
    for w in v.split(',').filter(|w| !w.is_empty()) {
        bits |= match w.to_ascii_lowercase().as_str() {
            "none" => 0,
            "inverse" => REVERSE,
            "nocombine" => 0,
            lw => FLAGS.iter().find(|(n, _)| *n == lw).map(|(_, b)| *b).ok_or_else(|| format!("E418: Illegal value: {w}"))?,
        };
    }
    Ok(bits)
}

/// A 256-colour number as crossterm names it (the first 16 by name).
fn ansi(n: u8) -> Color {
    const BASIC: [Color; 16] = [
        Color::Black,
        Color::DarkRed,
        Color::DarkGreen,
        Color::DarkYellow,
        Color::DarkBlue,
        Color::DarkMagenta,
        Color::DarkCyan,
        Color::Grey,
        Color::DarkGrey,
        Color::Red,
        Color::Green,
        Color::Yellow,
        Color::Blue,
        Color::Magenta,
        Color::Cyan,
        Color::White,
    ];
    BASIC.get(n as usize).copied().unwrap_or(Color::AnsiValue(n))
}

fn rgb(c: u32) -> Color {
    Color::Rgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 }
}

/// The nearest of the 240 fixed colours of a 256-colour terminal (the
/// 6x6x6 cube and the greys; not the first 16, which each terminal sets).
pub fn nearest(c: u32) -> u8 {
    let (r, g, b) = ((c >> 16) as i32 & 255, (c >> 8) as i32 & 255, c as i32 & 255);
    let dist = |x: (i32, i32, i32)| (x.0 - r).pow(2) + (x.1 - g).pow(2) + (x.2 - b).pow(2);
    let level = |v: i32| if v < 48 { 0 } else if v < 115 { 1 } else { ((v - 35) / 40) as u8 };
    let value = |i: u8| if i == 0 { 0 } else { 55 + 40 * i as i32 };
    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube = (16 + 36 * ri + 6 * gi + bi, dist((value(ri), value(gi), value(bi))));
    let k = ((r + g + b) / 3 - 3).clamp(0, 239) / 10;
    let grey = (232 + k as u8, dist((8 + 10 * k, 8 + 10 * k, 8 + 10 * k)));
    if grey.1 < cube.1 { grey.0 } else { cube.0 }
}

/// A group's attributes as a terminal style, from the side 'termguicolors'
/// says (or the other side, when that one sets nothing). With
/// 'termguicolors', a gui side with attributes but no colours gives way to
/// a cterm side with colours: the `default` scheme has cterm colours only,
/// and `bold` on both sides (as Neovim lists them), so `ErrorMsg` lost its
/// red in Ghostty (COLORTERM=truecolor) and stayed only bold.
fn style(a: Attr, tgc: bool) -> Style {
    let gui = if tgc { (a.gui_set() && (a.colors(true) || !a.colors(false))) || !a.cterm_set() } else { !a.cterm_set() && a.gui_set() };
    let (bits, fg, bg) = if gui {
        let col = |c: Option<u32>| c.map(|c| if tgc { rgb(c) } else { ansi(nearest(c)) });
        (a.gui, col(a.guifg), col(a.guibg))
    } else {
        (a.cterm, a.ctermfg.map(ansi), a.ctermbg.map(ansi))
    };
    Style {
        fg,
        bg,
        bold: bits & BOLD != 0,
        reverse: bits & (REVERSE | 2) != 0,
        italic: bits & 16 != 0,
        underline: bits & (4 | 8) != 0,
        strike: bits & 64 != 0,
    }
}

/// The default of 'termguicolors', from the environment only (the terminal
/// is never asked): on when `COLORTERM` says 24-bit colour, off in
/// Terminal.app, which has 256 colours.
pub fn truecolor_default() -> bool {
    if std::env::var("TERM_PROGRAM").is_ok_and(|v| v == "Apple_Terminal") {
        return false;
    }
    std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(h: &mut Highlights, g: &str) -> String {
        h.command(false, g).unwrap().unwrap()
    }

    #[test]
    fn table() {
        // The enum and the table agree, and every link leads somewhere.
        assert_eq!(DEFAULT[Hl::KiriSignInfo as usize].0, "KiriSignInfo");
        let h = Highlights::default();
        for e in DEFAULT.iter().chain(DESERT) {
            assert!(e.2.is_empty() || h.find(e.2).is_some(), "{}", e.0);
        }
        for e in DESERT {
            assert!(DEFAULT.iter().any(|d| d.0 == e.0), "{}", e.0);
        }
        // Today's look: syntax in the 16 colours, the cursor line in 236.
        let p = h.palette(false);
        assert_eq!(p.get(Hl::Function).fg, Some(Color::Blue));
        assert_eq!(p.get(Hl::CursorLine).bg, Some(Color::AnsiValue(236)));
        assert_eq!(p.get(Hl::Normal), Style::default());
        // 'termguicolors' does not change a scheme of cterm colours, nor
        // groups with attributes on both sides (`ErrorMsg` stayed bold
        // without its red in Ghostty).
        assert_eq!(h.palette(true).get(Hl::Comment), p.get(Hl::Comment));
        for e in DEFAULT {
            let a = h.resolve(e.0);
            assert_eq!(style(a, true), style(a, false), "{}", e.0);
        }
        assert_eq!(h.palette(true).get(Hl::ErrorMsg).fg, Some(Color::Red));
    }

    #[test]
    fn highlight() {
        let mut h = Highlights::default();
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx ctermfg=8");
        assert_eq!(show(&mut h, "number"), "Number         xxx links to Constant");
        assert_eq!(show(&mut h, "KiriIdeographicSpace"), "KiriIdeographicSpace xxx ctermbg=2");
        h.command(false, "Comment ctermfg=Red ctermbg=darkblue cterm=bold,italic guifg=Red guibg=#102030 gui=underline").unwrap();
        assert_eq!(show(&mut h, "COMMENT"), "Comment        xxx cterm=bold,italic ctermfg=9 ctermbg=4 gui=underline guifg=#ff0000 guibg=#102030");
        // Merged with what is there; NONE takes it away.
        h.command(false, "Comment ctermfg=NONE guifg=NONE cterm=NONE gui=NONE ctermbg=NONE guibg=NONE").unwrap();
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx cleared");
        h.command(false, "Comment cterm=inverse,standout, ctermfg=1 ctermfg=2").unwrap();
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx cterm=standout,reverse ctermfg=2");
        // Errors, as Neovim's; a bad argument changes nothing.
        let err = |h: &mut Highlights, a: &str| h.command(false, a).unwrap_err();
        assert_eq!(err(&mut h, "NoSuch"), "E411: Highlight group not found: NoSuch");
        assert_eq!(err(&mut h, "Comment ctermfg=bogus"), "E421: Color name or number not recognized: ctermfg=bogus");
        assert_eq!(err(&mut h, "Comment ctermfg=-1"), "E421: Color name or number not recognized: ctermfg=-1");
        assert_eq!(err(&mut h, "Comment foo=bar"), "E423: Illegal argument: foo=bar");
        assert_eq!(err(&mut h, "Comment cterm=bogus"), "E418: Illegal value: bogus");
        assert_eq!(err(&mut h, "Comment ctermfg=1 foo"), "E416: Missing equal sign: foo");
        assert_eq!(err(&mut h, "link Foo"), "E412: Not enough arguments: \":highlight link Foo\"");
        assert_eq!(err(&mut h, "link"), "E412: Not enough arguments: \":highlight link \"");
        assert_eq!(err(&mut h, "link Foo Type Bar"), "E413: Too many arguments: \":highlight link Foo Type Bar\"");
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx cterm=standout,reverse ctermfg=2");
        // An invalid gui colour is no colour (Neovim gives no error).
        h.command(false, "Comment guifg=#12345 term=bold font=x").unwrap();
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx cterm=standout,reverse ctermfg=2");
        h.command(false, "clear Comment").unwrap();
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx cleared");
        h.command(false, "clear NoSuch").unwrap();
    }

    #[test]
    fn links() {
        let mut h = Highlights::default();
        // A group with colours of its own is not linked, unless `:hi!`.
        h.command(false, "Foo ctermfg=1").unwrap();
        h.command(false, "link Foo Comment").unwrap();
        assert_eq!(show(&mut h, "Foo"), "Foo            xxx ctermfg=1");
        h.command(true, "link Foo Type").unwrap();
        assert_eq!(show(&mut h, "Foo"), "Foo            xxx links to Type");
        // `default` changes only a group with nothing set.
        h.command(false, "default Foo ctermfg=5").unwrap();
        h.command(false, "default link Foo Comment").unwrap();
        assert_eq!(show(&mut h, "Foo"), "Foo            xxx links to Type");
        h.command(false, "default link Qux Type").unwrap();
        assert_eq!(show(&mut h, "Qux"), "Qux            xxx links to Type");
        h.command(false, "link Qux NONE").unwrap();
        assert_eq!(show(&mut h, "Qux"), "Qux            xxx cleared");
        // Colours of its own replace a link.
        h.command(false, "Foo ctermfg=3").unwrap();
        assert_eq!(show(&mut h, "Foo"), "Foo            xxx ctermfg=3");
        // A link to a group of kiri's is drawn with it.
        h.command(false, "link Comment Foo").unwrap();
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx ctermfg=8");
        h.command(true, "link Comment Foo").unwrap();
        assert_eq!(h.palette(false).get(Hl::Comment).fg, Some(Color::DarkYellow));
        // A loop of links ends.
        h.command(true, "link Foo Comment").unwrap();
        assert_eq!(h.palette(false).get(Hl::Comment), Style::default());
        // `:hi` lists them all, kiri's groups first.
        let all = h.command(false, "").unwrap().unwrap();
        assert!(all.starts_with("Normal         xxx cleared\nComment        xxx links to Foo\n"));
        assert!(all.ends_with("Foo            xxx links to Comment\nQux            xxx cleared"));
        h.command(false, "clear").unwrap();
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx ctermfg=8");
        assert!(h.command(false, "Foo").is_err());
    }

    #[test]
    fn schemes() {
        let mut h = Highlights::default();
        h.command(false, "Comment ctermfg=1").unwrap();
        assert_eq!(h.colorscheme("nosuch").unwrap_err(), "E185: Cannot find color scheme 'nosuch'");
        h.colorscheme("desert").unwrap();
        assert_eq!(h.scheme_name(), "desert");
        assert_eq!(show(&mut h, "Comment"), "Comment        xxx ctermfg=81 guifg=#6dceeb");
        assert_eq!(show(&mut h, "Statement"), "Statement      xxx cterm=bold ctermfg=186 gui=bold guifg=#f0e68c");
        // What desert does not set is default's.
        assert_eq!(show(&mut h, "KiriFog"), "KiriFog        xxx ctermfg=244 ctermbg=237");
        let (off, on) = (h.palette(false), h.palette(true));
        assert_eq!((off.get(Hl::Normal).fg, off.get(Hl::Normal).bg), (Some(Color::AnsiValue(231)), Some(Color::AnsiValue(236))));
        assert_eq!(on.get(Hl::Normal).bg, Some(Color::Rgb { r: 0x33, g: 0x33, b: 0x33 }));
        assert_eq!(on.get(Hl::String).fg, Some(Color::Rgb { r: 0xff, g: 0xa0, b: 0xa0 }));
        // Bold from the side in use.
        assert!(on.get(Hl::Type).bold && off.get(Hl::Type).bold);
        // `:hi clear` goes back to default.
        h.command(false, "clear").unwrap();
        assert_eq!(h.scheme_name(), "default");
    }

    #[test]
    fn gui_only() {
        // Only a gui colour: as it is with 'termguicolors', else the
        // nearest of the 256 colours.
        let mut h = Highlights::default();
        h.command(false, "Foo guifg=#ff8700 guibg=Navy gui=italic").unwrap();
        h.command(true, "link Comment Foo").unwrap();
        let off = h.palette(false).get(Hl::Comment);
        assert_eq!((off.fg, off.bg, off.italic), (Some(Color::AnsiValue(208)), Some(Color::AnsiValue(18)), true));
        assert_eq!(h.palette(true).get(Hl::Comment).fg, Some(Color::Rgb { r: 0xff, g: 0x87, b: 0 }));
        assert_eq!([nearest(0x000000), nearest(0xffffff), nearest(0x808080), nearest(0x5f875f), nearest(0x333333)], [16, 231, 244, 65, 236]);
    }
}
