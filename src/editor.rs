//! The editor state machine: modes, operators, insert mode, visual mode,
//! dot-repeat and undo grouping. Completely independent of the terminal, so it
//! can be driven by tests, the headless runner or RPC clients.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;

/// Wakes the screen's loop from another thread (`Editor::waker`).
pub type Waker = Arc<dyn Fn() + Send + Sync>;
/// Listens on a socket (`Editor::listener`).
pub type Listener = Box<dyn FnMut(&Path) -> Result<(), String> + Send>;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::autocmd::{AutoCmds, Event};
use crate::buffer::{first_diff_line, Buffer, Pos, Snapshot};
use crate::key::{Builtin, Key};
use crate::map::{Item, Lookup, MapMode, Maps};
use crate::motion::{self, class, is_keyword_char, Class};
use crate::parser::{parse_normal, parse_visual, waits_for, Wait, Act, Cmd, InsertAt, Motion, Op, Parsed, Scroll, Target, TextObj, VAct, VForce, VMode};
use crate::vblock::BlockInsert;
use crate::register::{Reg, Registers};
use crate::search;
use crate::settings::Settings;
use crate::undo::{self, Step};
use crate::window::{self, Layout, View, Window};
use crate::wrap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Replace,
    Visual,
    VisualLine,
    VisualBlock,
    Command,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Replace => "REPLACE",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
            Mode::VisualBlock => "V-BLOCK",
            Mode::Command => "COMMAND",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmdKind {
    Ex,
    Search(bool),
    /// A question from the directory listing (its text: `Explorer::prompt`).
    Prompt,
}

/// An operator range: `[start, end)` char indices, or an inclusive line span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Chars(usize, usize),
    Lines(usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MKind {
    Exclusive,
    Inclusive,
    Linewise,
}

/// What a `/` or `?` prompt was opened for, besides plain cursor movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchPending {
    Op { op: Op, reg: Option<char>, count: Option<usize> },
    Visual(Mode),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Want {
    Update,
    Keep,
    End,
}

pub struct Editor {
    pub bufs: Vec<Buffer>,
    pub cur: usize,
    pub mode: Mode,
    pub pending: Vec<Key>,
    pub regs: Registers,
    pub cmdline: String,
    pub cmd_kind: CmdKind,
    pub(crate) cmd_hist: Vec<String>,
    pub(crate) search_hist: Vec<String>,
    hist_pos: Option<usize>,
    cmd_ctrl_r: bool,
    /// (text, is_error). Multi-line messages wait for a key press.
    pub msg: Option<(String, bool)>,
    pub set: Settings,
    pub last_search: Option<String>,
    pub last_search_fwd: bool,
    pub hl_off: bool,
    re_cache: RefCell<Option<(String, Regex)>>,
    last_find: Option<(char, bool, bool)>,
    pub(crate) last_sub: Option<(String, String, String)>,
    dot: Vec<Key>,
    dot_rec: Option<Vec<Key>>,
    pub(crate) replaying: bool,
    insert_count: usize,
    insert_keys: Vec<Key>,
    insert_prefix: Option<Key>,
    pub(crate) insert_ctrl_r: bool,
    /// A space was typed in this Insert mode: `<BS>` then takes spaces one
    /// by one, even with 'softtabstop' (Vim's `inserted_space`).
    typed_space: bool,
    /// The line where this Insert mode put indent of its own (`o`, `O`,
    /// `cc`, `<CR>`): `<Esc>` drops it if nothing else was typed there.
    /// Blanks that were already on the line stay (Vim's `did_ai`).
    ai_line: Option<usize>,
    replace_backup: Vec<Option<char>>,
    undo_snap: Option<(usize, Snapshot)>,
    pub(crate) undo_suspend: usize,
    pub(crate) undo_managed: bool,
    pub vanchor: Pos,
    /// Mode, anchor, cursor, and whether it ran to the line ends (`$`).
    last_visual: Option<(Mode, Pos, Pos, bool)>,
    /// Text typed after `I`, `A` or `c` on a block, to repeat on its lines.
    pub(crate) block_insert: Option<BlockInsert>,
    search_origin: Option<(Pos, usize, usize)>,
    search_pending: Option<SearchPending>,
    pub inc_match: Option<(Pos, Pos)>,
    pub quit: bool,
    /// Text area of the active window (rows, and columns including the gutter).
    pub text_height: usize,
    pub width: usize,
    /// Terminal size (columns, rows).
    pub screen: (usize, usize),
    pub wins: Vec<Window>,
    /// Id of the active window. Its view lives in `bufs[cur]` (see `window`).
    pub win: usize,
    pub(crate) prev_win: Option<usize>,
    pub layout: Layout,
    pub(crate) next_win: usize,
    /// The tab pages. The entry of the current one (`tab`) is empty: its
    /// windows are `wins`, `win` and `layout` above (see `tabpage`).
    pub tabs: Vec<crate::tabpage::Tab>,
    pub tab: usize,
    /// There is a screen (the terminal UI): what the deep fog shows when
    /// it clears goes there. False for `--embed` and `--headless`.
    pub has_screen: bool,
    /// A request from the RPC is running (#231): what it does asks nobody
    /// at the screen (a write over a file changed outside fails instead).
    pub in_rpc: bool,
    /// What the running request of the RPC found of files changed on disk
    /// (#234): the answer carries it, as `outside`.
    #[cfg(feature = "gaslight")]
    pub outside: Vec<String>,
    /// The socket this kiri listens on (`--listen`, `:Listen`, #108),
    /// which the programs it starts get in `KIRI_SOCKET`.
    pub socket: Option<PathBuf>,
    /// Starts listening on a socket (`server::Editor::listen`): given by
    /// the screen's loop, which takes what comes through it. None without
    /// a screen.
    pub listener: Option<Listener>,
    /// The agents connected to this session now (`server::Hub`, #81).
    pub agents: usize,
    /// Of the Claude Code sessions, those waiting for the person: to allow
    /// a tool, or for the next prompt (#104).
    pub waiting: usize,
    /// Who is in the deep fog, for sessions working as equals (#88).
    pub fog_peers: crate::deepfog::Peers,
    /// The file marks `A`-`Z` (`jumps.rs`).
    pub file_marks: std::collections::HashMap<char, crate::jumps::FileMark>,
    /// Jumps are not recorded (inside `:g`, which records one for all).
    pub(crate) jumps_off: usize,
    /// `:vertical` modifier is in effect for the Ex command being run.
    pub(crate) ex_vertical: bool,
    /// The last operator range was an exclusive motion made linewise
    /// (`:h exclusive-linewise`); deleting it ignores 'startofline'.
    excl_linewise: Cell<bool>,
    /// The last operator range was an exclusive motion that did not move
    /// (Vim's `oap->empty`): a delete of it still makes an undo step.
    op_empty: Cell<bool>,
    /// Where the last operator's motion began (the earlier of the cursor
    /// and where the motion went): `gc` leaves the cursor there.
    pub(crate) op_start: Cell<Option<Pos>>,
    pub(crate) want: Want,
    /// Register being recorded into with `q`, and the keys so far.
    pub recording: Option<(char, Vec<Key>)>,
    last_macro: Option<char>,
    macro_depth: usize,
    pub maps: Maps,
    /// The built-in mappings alone, as without a kirirc: what keys from an
    /// agent go through (`feed_clean`), whatever the user has mapped.
    clean_maps: Maps,
    use_clean_maps: bool,
    pub(crate) autocmds: AutoCmds,
    /// Autocommands being run, one inside the other.
    autocmd_depth: usize,
    /// Counts the `FileType` events, to see whether an autocommand set one.
    filetype_events: u64,
    /// Keys not run yet: typed ones that may still become a mapping, and
    /// what mappings and macros put in front of them.
    typeahead: VecDeque<Ahead>,
    /// The last key failed (Vim's beep): what is left of a mapping or a
    /// macro is dropped.
    pub(crate) beeped: bool,
    /// The directory listings (#14, `builtin::explorer`).
    #[cfg(feature = "explorer")]
    pub explorer: crate::builtin::explorer::Explorer,
    /// The highlight groups and the colour scheme (#62, `builtin::highlight`).
    pub hl: crate::builtin::highlight::Highlights,
    /// The quickfix list (#16, `builtin::quickfix`).
    #[cfg(feature = "quickfix")]
    pub(crate) qf: crate::builtin::quickfix::Quickfix,
    /// Wakes the screen's loop when work on another thread is done (lint,
    /// the file finder); it then calls `take_background`. None without a
    /// screen.
    pub waker: Option<Waker>,
    /// The popup over the windows (#33, `popup.rs`): it takes the keys.
    pub popup: Option<crate::popup::Popup>,
    /// The file list being made for the finder (#33).
    #[cfg(feature = "finder")]
    pub(crate) finder: crate::builtin::finder::Finder,
    /// The active window, its buffer (`Buffer::id`) and top line when the
    /// last command ended: what 'scrollbind' compares with.
    pub(crate) scb_last: Option<(usize, usize, usize)>,
    /// The windows of `:Git blame` (#15, `builtin::git`).
    #[cfg(feature = "git")]
    pub(crate) blame: Vec<crate::builtin::git::Blame>,
    /// Diff mode (#15, `builtin::diffview`).
    #[cfg(feature = "diff")]
    pub(crate) diff: crate::builtin::diffview::Diff,
    /// `:BrainFog` and the place each file was left (#40, `builtin::brainfog`).
    #[cfg(feature = "brainfog")]
    pub brainfog: crate::builtin::brainfog::BrainFog,
    /// `:Fog` and `:FogOfWar` (#41, `builtin::fogofwar`).
    #[cfg(feature = "fogofwar")]
    pub fogs: crate::builtin::fogofwar::Fogs,
    /// The question before writing over a file changed outside (#39,
    /// `builtin::gaslight`).
    #[cfg(feature = "gaslight")]
    pub gaslight: crate::builtin::gaslight::Gaslight,
    /// The Markdown previews open (#35, `builtin::preview`).
    #[cfg(feature = "preview")]
    pub(crate) preview: crate::builtin::preview::Previews,
    /// The Mermaid diagrams drawn, and the thread drawing them (#36,
    /// `builtin::diagram`).
    #[cfg(feature = "diagram")]
    pub diagrams: crate::builtin::diagram::Diagrams,
    /// `:Hub` run in the background (#182, `builtin::hub`).
    #[cfg(feature = "hub")]
    pub hub: crate::builtin::hub::Hub,
    /// The pictures the terminal has (#34, `builtin::picture`).
    #[cfg(feature = "image")]
    pub pictures: crate::builtin::picture::Pictures,
    /// The Ghostty split things are sent to (#91, `builtin::ghostty`).
    #[cfg(feature = "ghostty")]
    pub ghostty: crate::builtin::ghostty::Ghostty,
    /// The input line and its pass-through mode (#91, `builtin::inputline`).
    #[cfg(feature = "ghostty")]
    pub input_line: crate::builtin::inputline::InputLine,
    /// The help's buffers (#94, `builtin::help`).
    #[cfg(feature = "help")]
    pub help: crate::builtin::help::Help,
    /// Claude Code's IDE integration (#17, `builtin::claude`): nothing
    /// until `:ClaudeCode`.
    #[cfg(feature = "claude")]
    pub claude: crate::builtin::claude::Claude,
    /// The language servers (#143, `builtin::lsp`): nothing until a buffer
    /// needs one.
    #[cfg(feature = "lsp")]
    pub lsp: crate::builtin::lsp::Lsp,
}

/// A key (or `<Cmd>`) waiting in the typeahead.
struct Ahead {
    item: Item,
    /// From a `:noremap`: mappings do not apply to it.
    noremap: bool,
    /// Not typed (from a mapping, a macro or `:normal`): dropped when a
    /// command fails.
    mapped: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

fn opens_block(s: &str, python: bool) -> bool {
    let t = s.trim_end();
    t.ends_with(['{', '[', '(']) || (python && t.ends_with(':'))
}

pub(crate) fn case_map(c: char, op: Op) -> String {
    match op {
        Op::Lower => c.to_lowercase().collect(),
        Op::Upper => c.to_uppercase().collect(),
        _ => {
            if c.is_lowercase() {
                c.to_uppercase().collect()
            } else if c.is_uppercase() {
                c.to_lowercase().collect()
            } else {
                c.to_string()
            }
        }
    }
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

impl Editor {
    pub fn new() -> Editor {
        Editor {
            bufs: vec![Buffer::empty()],
            cur: 0,
            mode: Mode::Normal,
            pending: Vec::new(),
            regs: Registers::default(),
            cmdline: String::new(),
            cmd_kind: CmdKind::Ex,
            cmd_hist: Vec::new(),
            search_hist: Vec::new(),
            hist_pos: None,
            cmd_ctrl_r: false,
            msg: None,
            set: Settings::default(),
            last_search: None,
            last_search_fwd: true,
            hl_off: false,
            re_cache: RefCell::new(None),
            last_find: None,
            last_sub: None,
            dot: Vec::new(),
            dot_rec: None,
            replaying: false,
            insert_count: 1,
            insert_keys: Vec::new(),
            insert_prefix: None,
            insert_ctrl_r: false,
            typed_space: false,
            ai_line: None,
            replace_backup: Vec::new(),
            undo_snap: None,
            undo_suspend: 0,
            undo_managed: false,
            vanchor: Pos::default(),
            last_visual: None,
            block_insert: None,
            search_origin: None,
            search_pending: None,
            inc_match: None,
            quit: false,
            text_height: 22,
            width: 80,
            screen: (80, 24),
            wins: vec![Window { id: 1, buf: 0, view: View::default(), jumps: Default::default(), alt: None, opt: Default::default(), scb_pos: 0, folds: Default::default() }],
            win: 1,
            prev_win: None,
            layout: Layout::new(1, 80, 23),
            next_win: 2,
            tabs: vec![crate::tabpage::Tab::current()],
            tab: 0,
            has_screen: false,
            in_rpc: false,
            #[cfg(feature = "gaslight")]
            outside: Vec::new(),
            socket: None,
            listener: None,
            file_marks: std::collections::HashMap::new(),
            agents: 0,
            waiting: 0,
            fog_peers: Default::default(),
            jumps_off: 0,
            ex_vertical: false,
            excl_linewise: Cell::new(false),
            op_empty: Cell::new(false),
            op_start: Cell::new(None),
            want: Want::Update,
            recording: None,
            last_macro: None,
            macro_depth: 0,
            maps: Maps::default(),
            clean_maps: Maps::default(),
            use_clean_maps: false,
            autocmds: AutoCmds::default(),
            autocmd_depth: 0,
            filetype_events: 0,
            typeahead: VecDeque::new(),
            beeped: false,
            #[cfg(feature = "explorer")]
            explorer: Default::default(),
            hl: Default::default(),
            #[cfg(feature = "quickfix")]
            qf: Default::default(),
            waker: None,
            popup: None,
            #[cfg(feature = "finder")]
            finder: Default::default(),
            scb_last: None,
            #[cfg(feature = "git")]
            blame: Vec::new(),
            #[cfg(feature = "diff")]
            diff: Default::default(),
            #[cfg(feature = "brainfog")]
            brainfog: Default::default(),
            #[cfg(feature = "fogofwar")]
            fogs: Default::default(),
            #[cfg(feature = "gaslight")]
            gaslight: Default::default(),
            #[cfg(feature = "preview")]
            preview: Default::default(),
            #[cfg(feature = "diagram")]
            diagrams: Default::default(),
            #[cfg(feature = "hub")]
            hub: Default::default(),
            #[cfg(feature = "image")]
            pictures: Default::default(),
            #[cfg(feature = "ghostty")]
            ghostty: Default::default(),
            #[cfg(feature = "ghostty")]
            input_line: Default::default(),
            #[cfg(feature = "help")]
            help: Default::default(),
            #[cfg(feature = "claude")]
            claude: Default::default(),
            #[cfg(feature = "lsp")]
            lsp: Default::default(),
        }
    }

    // ---- accessors ------------------------------------------------------

    pub fn buf(&self) -> &Buffer {
        &self.bufs[self.cur]
    }

    pub fn bufm(&mut self) -> &mut Buffer {
        &mut self.bufs[self.cur]
    }

    pub fn info(&mut self, s: impl Into<String>) {
        self.msg = Some((s.into(), false));
    }

    pub fn error(&mut self, s: impl Into<String>) {
        self.msg = Some((s.into(), true));
        self.beeped = true;
    }

    pub fn gutter_width(&self) -> usize {
        window::gutter_width(self.buf(), &self.set, self.wins[self.win_idx(self.win)].fold_width())
    }

    /// The keys of a command typed so far, and the ones still waiting to
    /// see whether they become a mapping.
    pub fn pending_display(&self) -> String {
        let ahead = self.typeahead.iter().filter_map(|a| if let Item::Key(k) = a.item { Some(k) } else { None });
        self.pending.iter().copied().chain(ahead).map(|k| k.to_string()).collect()
    }

    pub(crate) fn indent_unit(&self) -> String {
        if self.buf().opt.expandtab {
            " ".repeat(self.buf().opt.shiftwidth.max(1))
        } else {
            "\t".to_string()
        }
    }

    /// Compiled regex for `pat` under the current case settings (cached).
    pub fn regex_for(&self, pat: &str) -> Result<Regex, String> {
        let key = format!("{}{}{}", u8::from(self.set.ignorecase), u8::from(self.set.smartcase), pat);
        if let Some((k, re)) = &*self.re_cache.borrow() {
            if *k == key {
                return Ok(re.clone());
            }
        }
        let re = search::build_regex(pat, self.set.ignorecase, self.set.smartcase)?;
        *self.re_cache.borrow_mut() = Some((key, re.clone()));
        Ok(re)
    }

    /// Regex to highlight (hlsearch), if any.
    pub fn highlight_regex(&self) -> Option<Regex> {
        if !self.set.hlsearch || self.hl_off {
            return None;
        }
        self.regex_for(self.last_search.as_deref()?).ok()
    }

    // ---- files / buffers --------------------------------------------------

    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        if path.is_dir() {
            #[cfg(feature = "explorer")]
            return self.explore(path, None);
            #[cfg(not(feature = "explorer"))]
            return Err(format!("\"{}\" is a directory", path.display()));
        }
        if let Some(i) = self
            .bufs
            .iter()
            .position(|b| b.path.as_deref().is_some_and(|p| same_file(p, path)))
        {
            self.switch_buffer(i);
            return Ok(());
        }
        let existed = path.exists();
        let (b, msg) = Buffer::open(path).map_err(|e| format!("\"{}\": {e}", path.display()))?;
        let mut b = self.adopt(b);
        self.read_undo(&mut b);
        self.set_pcmark();
        let c = self.buf();
        if c.path.is_none() && !c.modified() && c.text.len_chars() == 0 && !self.shown_elsewhere(self.cur) {
            self.bufs[self.cur] = b;
        } else {
            self.bufs.push(b);
            let w = self.win_idx(self.win);
            self.wins[w].alt = Some(self.buf().id);
            self.cur = self.bufs.len() - 1;
        }
        self.info(msg);
        self.buf_read_events(existed);
        #[cfg(feature = "brainfog")]
        crate::builtin::brainfog::opened(self);
        Ok(())
    }

    /// Open `path` without showing it: the buffer joins the list, the
    /// windows stay as they are (for agents working beside the person at
    /// the screen). Returns its index; a file that is open already is used
    /// as it is.
    pub fn open_background(&mut self, path: &Path) -> Result<usize, String> {
        if let Some(i) = self.bufs.iter().position(|b| b.path.as_deref().is_some_and(|p| same_file(p, path))) {
            return Ok(i);
        }
        let existed = path.exists();
        let (b, _) = Buffer::open(path).map_err(|e| format!("\"{}\": {e}", path.display()))?;
        let mut b = self.adopt(b);
        self.read_undo(&mut b);
        self.bufs.push(b);
        let i = self.bufs.len() - 1;
        // The autocommands of the file act on "the current buffer": let it
        // be that for a moment, without the window following.
        self.save_view();
        let (shown, msg) = (self.cur, self.msg.take());
        self.cur = i;
        self.buf_read_events(existed);
        let w = self.wins.iter().position(|w| w.id == self.win).expect("the active window exists");
        self.wins[w].buf = shown;
        self.cur = shown;
        self.msg = msg;
        Ok(i)
    }

    /// A buffer that is about to be shown starts from the global values of
    /// the buffer-local options. Its file type is its own.
    pub(crate) fn adopt(&self, mut b: Buffer) -> Buffer {
        let ft = std::mem::take(&mut b.opt.filetype);
        b.opt = self.set.buf.clone();
        b.set_filetype(&ft);
        // Under the deep fog, a buffer opened now is compared with what it
        // held when it was opened.
        if self.set.deepfog {
            b.fog_base = Some((b.text.clone(), b.empty));
        }
        #[cfg(feature = "quickfix")]
        {
            b.signs = self.qf_signs(b.path.as_deref());
        }
        b
    }

    pub(crate) fn empty_buffer(&self) -> Buffer {
        self.adopt(Buffer::empty())
    }

    /// Run the autocommands of `event` for `name` (a path, or a file type).
    /// As in Vim they do not nest, except `FileType`, so that a `BufRead`
    /// one can set the file type.
    pub(crate) fn fire(&mut self, event: Event, name: &str) {
        self.filetype_events += u64::from(event == Event::FileType);
        if self.autocmds.is_empty() || self.autocmd_depth > if event == Event::FileType { 3 } else { 0 } {
            return;
        }
        let cmds = self.autocmds.matching(event, name);
        self.autocmd_depth += 1;
        for c in cmds {
            if let Err(e) = self.exec_ex(&c) {
                self.error(e);
            }
        }
        self.autocmd_depth -= 1;
    }

    /// The current buffer's file was read (or is new): `BufRead` or
    /// `BufNewFile`, then `FileType` for the type found from the name,
    /// unless an autocommand set one (the order Neovim has when the
    /// autocommands come from the user's init file).
    pub(crate) fn buf_read_events(&mut self, existed: bool) {
        let Some(path) = self.buf().path.clone() else { return };
        let full = std::path::absolute(&path).unwrap_or(path);
        let before = self.filetype_events;
        self.fire(if existed { Event::BufRead } else { Event::BufNewFile }, &full.to_string_lossy());
        let ft = self.buf().opt.filetype.clone();
        if self.filetype_events == before && !ft.is_empty() {
            self.fire(Event::FileType, &ft);
        }
    }

    /// The buffer a name picks (`:b {name}`, `:checktime {name}`), as
    /// Neovim's `buflist_findpat`: the name may be any part of the buffer's
    /// name as shown or of its full path, `*` and `?` as wildcards (any
    /// other character as itself: `[` too, for kiri's `[ghostty input]`).
    /// Tried in this order, the first that matches one buffer only wins:
    /// anywhere, at the start, at the end, the whole name. Case is ignored
    /// on macOS and Windows, as Neovim's 'fileignorecase'.
    pub(crate) fn buffer_named(&self, name: &str) -> Result<usize, String> {
        let pat: String = name
            .chars()
            .map(|c| match c {
                '*' => ".*".to_string(),
                '?' => ".".to_string(),
                c => regex::escape(c.encode_utf8(&mut [0; 4])),
            })
            .collect();
        let fold = if cfg!(any(target_os = "macos", windows)) { "(?i)" } else { "" };
        let names: Vec<Vec<String>> = self
            .bufs
            .iter()
            .map(|b| {
                let mut n = vec![b.display_name()];
                if let Some(full) = b.path.as_deref().and_then(|p| std::path::absolute(p).ok()) {
                    n.push(full.display().to_string());
                }
                n
            })
            .collect();
        let mut many = false;
        for (start, end) in [("", ""), ("^", ""), ("", "$"), ("^", "$")] {
            let re = Regex::new(&format!("{fold}{start}(?:{pat}){end}")).map_err(|e| e.to_string())?;
            let hits: Vec<usize> = (0..names.len()).filter(|&i| names[i].iter().any(|n| re.is_match(n))).collect();
            match hits[..] {
                [i] => return Ok(i),
                [] => {}
                _ => many = true,
            }
        }
        Err(if many { format!("E93: More than one match for {name}") } else { format!("E94: No matching buffer for {name}") })
    }

    /// Show buffer `i` in the active window: a jump (`:b`, `:e #`, ...).
    pub fn switch_buffer(&mut self, i: usize) {
        if i < self.bufs.len() && i != self.cur {
            self.set_pcmark();
        }
        self.show_buffer(i);
    }

    /// Show buffer `i` in the active window, as `CTRL-O` does: no jump.
    pub(crate) fn show_buffer(&mut self, i: usize) {
        if i < self.bufs.len() {
            let switched = i != self.cur;
            if switched {
                // The buffer left is the window's alternate file (`#`).
                let id = self.buf().id;
                let w = self.win_idx(self.win);
                self.wins[w].alt = Some(id);
            }
            self.cur = i;
            // From Visual mode the cursor can be on the line break (a
            // macro's keys run while a popup stays open, then `<CR>` in it).
            self.mode = Mode::Normal;
            self.clamp_cursor();
            self.pending.clear();
            #[cfg(feature = "gaslight")]
            if switched {
                crate::builtin::gaslight::entered(self);
            }
        }
    }

    // ---- key dispatch -----------------------------------------------------

    /// Type `keys`, and do not wait for more: keys that could still become
    /// a longer mapping run as they are (as after 'timeoutlen').
    pub fn feed(&mut self, keys: &[Key]) {
        for &k in keys {
            self.handle_key(k);
            if self.quit {
                break;
            }
        }
        self.flush_keys();
    }

    pub fn feed_str(&mut self, notation: &str) {
        self.feed(&Key::parse_seq(notation));
    }

    /// Type `keys` as in an editor without a kirirc: the user's mappings do
    /// not apply, the built-in ones (`Y`, `gc`) do. For agents: `J` must
    /// mean `J` whoever's session it is (#52).
    pub fn feed_clean(&mut self, keys: &[Key]) {
        self.use_clean_maps = true;
        self.feed(keys);
        self.use_clean_maps = false;
    }

    /// The mappings in force for the keys being run: the global ones, and
    /// the current buffer's (`:map <buffer>`, none for `feed_clean`).
    fn maps_in_use(&self) -> (&Maps, Option<&crate::map::Table>) {
        if self.use_clean_maps {
            (&self.clean_maps, None)
        } else {
            (&self.maps, self.buf().maps.as_deref())
        }
    }

    /// A typed key. Mappings apply, so it may wait for the keys after it
    /// (`keys_waiting`).
    pub fn handle_key(&mut self, key: Key) {
        // Without a screen nothing wakes the editor: what Claude Code sent
        // (#17) is taken before a key.
        #[cfg(feature = "claude")]
        if self.waker.is_none() {
            crate::builtin::claude::take(self);
        }
        if self.popup.is_some() {
            return self.popup_key(key);
        }
        // The pass-through mode of the input line (#91): keys go on as typed.
        #[cfg(feature = "ghostty")]
        if crate::builtin::inputline::typed(self, key) {
            return;
        }
        if !self.replaying {
            if let Some((_, keys)) = &mut self.recording {
                keys.push(key);
            }
        }
        self.typeahead.push_back(Ahead { item: Item::Key(key), noremap: false, mapped: false });
        self.run_typeahead(false);
    }

    /// Typed keys are waiting for more keys that would complete a mapping.
    pub fn keys_waiting(&self) -> bool {
        !self.typeahead.is_empty()
    }

    /// Stop waiting ('timeoutlen' passed, or no more keys can come).
    pub fn flush_keys(&mut self) {
        self.run_typeahead(true);
    }

    /// Run `keys` to the end as if typed, apart from the keys already
    /// waiting (`:normal`, a macro). False if a command failed, which drops
    /// the keys after it.
    pub(crate) fn run_keys(&mut self, keys: &[Key], remap: bool) -> bool {
        let outer = std::mem::take(&mut self.typeahead);
        self.typeahead.extend(keys.iter().map(|&k| Ahead { item: Item::Key(k), noremap: !remap, mapped: true }));
        self.beeped = false;
        self.run_typeahead(true);
        self.typeahead = outer;
        !self.beeped
    }

    /// The mappings that apply to the next key (`None`: it is an argument,
    /// such as the character of `f`).
    fn map_mode(&self) -> Option<MapMode> {
        if self.msg.as_ref().is_some_and(|(m, _)| m.contains('\n')) {
            return None; // any key dismisses the message
        }
        match self.mode {
            Mode::Normal => match waits_for(&self.pending, false) {
                Wait::Command => Some(MapMode::Normal),
                Wait::Operator => Some(MapMode::OpPending),
                Wait::Char => None,
            },
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => (waits_for(&self.pending, true) == Wait::Command).then_some(MapMode::Visual),
            Mode::Insert | Mode::Replace => (!self.insert_ctrl_r).then_some(MapMode::Insert),
            Mode::Command => (!self.cmd_ctrl_r).then_some(MapMode::Cmdline),
        }
    }

    /// Run the typeahead: replace what a mapping matches by its right-hand
    /// side, run everything else. Unless `timedout`, stop while the keys
    /// left could still become a longer mapping.
    fn run_typeahead(&mut self, timedout: bool) {
        // Mappings expanded since a key last ran ('maxmapdepth'), and in
        // all: a mapping that calls itself must not hang the editor.
        let (mut depth, mut total) = (0, 0);
        while let Some(front) = self.typeahead.front() {
            if self.quit {
                self.typeahead.clear();
                break;
            }
            let key = match front.item {
                Item::Key(k) => k,
                Item::Cmd(_) => {
                    let Some(Ahead { item: Item::Cmd(cmd), .. }) = self.typeahead.pop_front() else { unreachable!() };
                    self.beeped = false;
                    self.run_ex(&cmd);
                    self.finish_key();
                    self.drop_mapped_if_beeped();
                    continue;
                }
            };
            // `<Plug>` is mapped wherever it comes from.
            let plug = key == Key::Plug;
            let mode = self.map_mode().filter(|_| plug || !front.noremap);
            let (maps, local) = self.maps_in_use();
            if let Some(mode) = mode.filter(|m| !maps.is_empty(local, *m)) {
                let longest = maps.longest(local, mode);
                let run: Vec<Key> = self.typeahead.iter().take(longest).map_while(|a| match a.item {
                    Item::Key(k) if plug || !a.noremap => Some(k),
                    _ => None,
                }).collect();
                let more = !timedout && run.len() == self.typeahead.len();
                match maps.lookup(local, mode, &run, more) {
                    Lookup::Partial => return,
                    Lookup::Full(m) => {
                        let (n, remap, rhs) = (m.lhs.len(), m.remap, m.rhs.clone());
                        // A right-hand side that starts with its left-hand
                        // side: that part is not mapped again (`:h recursive_mapping`).
                        let keep = if remap && rhs.len() >= n && rhs[..n].iter().zip(&m.lhs).all(|(i, k)| *i == Item::Key(*k)) { n } else { 0 };
                        depth += 1;
                        total += 1;
                        if depth > 1000 || total > 100_000 {
                            self.typeahead.clear();
                            self.error("E223: Recursive mapping");
                            return;
                        }
                        self.typeahead.drain(..n);
                        for (i, item) in rhs.into_iter().enumerate().rev() {
                            self.typeahead.push_front(Ahead { item, noremap: !remap || i < keep, mapped: true });
                        }
                        continue;
                    }
                    Lookup::None => {}
                }
            }
            self.typeahead.pop_front();
            depth = 0;
            self.beeped = false;
            if plug {
                // No mapping has this `<Plug>` name: a built-in feature, or
                // nothing (then skip it rather than run its letters).
                let mut name = String::new();
                while let Some(a) = self.typeahead.pop_front() {
                    match a.item {
                        Item::Key(Key::Char(')')) => break,
                        Item::Key(Key::Char(c)) if c != '(' => name.push(c),
                        _ => {}
                    }
                }
                match Builtin::from_name(&name) {
                    Some(b) => self.exec_key(Key::Builtin(b)),
                    None => self.beeped = true,
                }
            } else {
                self.exec_key(key);
            }
            self.drop_mapped_if_beeped();
        }
    }

    /// After a failed command, the rest of the mapping or macro it came
    /// from is not run (typed keys stay), as in Vim.
    fn drop_mapped_if_beeped(&mut self) {
        if self.beeped {
            while self.typeahead.front().is_some_and(|a| a.mapped) {
                self.typeahead.pop_front();
            }
        }
    }

    /// Run one key, after mappings.
    pub(crate) fn exec_key(&mut self, key: Key) {
        if self.msg.as_ref().is_some_and(|(m, _)| m.contains('\n')) {
            self.msg = None;
            if matches!(key, Key::Enter | Key::Char(' ') | Key::Esc) {
                return;
            }
        } else if self.pending.is_empty() && self.mode == Mode::Normal && !self.replaying {
            self.msg = None;
        }
        self.want = Want::Update;
        #[cfg(feature = "brainfog")]
        self.bufm().changelist.next_key();
        // `<CR>`, `<C-p>`, `<C-n>` in the input line (#91).
        #[cfg(feature = "ghostty")]
        if crate::builtin::inputline::key(self, key) {
            self.finish_key();
            return;
        }
        match self.mode {
            Mode::Normal => self.normal_key(key),
            Mode::Insert | Mode::Replace => self.insert_key(key),
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => self.visual_key(key),
            Mode::Command => self.cmdline_key(key),
        }
        self.finish_key();
    }

    pub(crate) fn finish_key(&mut self) {
        self.clamp_cursor();
        #[cfg(feature = "explorer")]
        self.explorer_cursor();
        if self.undo_suspend > 0 {
            // Batch execution (`:normal`, `:g`): viewport is fixed up once at the end.
            match self.want {
                Want::Update if self.mode != Mode::Command => self.bufm().want_dirty = true,
                Want::End => {
                    let b = self.bufm();
                    b.want_col = usize::MAX;
                    b.want_dirty = false;
                }
                _ => {}
            }
            return;
        }
        if self.mode != Mode::Command {
            let ts = self.buf().opt.tabstop;
            let want = self.want;
            // In a closed fold the cursor is in the first column (#61).
            let folded = want == Want::Update && self.closed_fold(self.buf().cursor.line).is_some();
            let b = self.bufm();
            match want {
                Want::Update if folded => b.want_col = 0,
                Want::Update => b.want_col = b.display_col(b.cursor.line, b.cursor.col, ts),
                Want::End => b.want_col = usize::MAX,
                Want::Keep => {}
            }
            b.want_dirty = false;
        }
        #[cfg(feature = "image")]
        crate::builtin::image::guard(self);
        #[cfg(feature = "help")]
        crate::builtin::help::guard(self);
        #[cfg(feature = "ghostty")]
        crate::builtin::inputline::unmodified(self);
        // The Ghostty splits hidden away from their tab page (#119).
        #[cfg(feature = "tabzoom")]
        crate::builtin::tabzoom::follow_tab(self);
        self.sync_other_views();
        #[cfg(feature = "quickfix")]
        self.lint_echo();
        #[cfg(feature = "lsp")]
        crate::builtin::lsp::echo(self);
        self.scroll_to_cursor();
        self.check_scrollbind();
        self.check_cursorbind();
    }

    pub fn clamp_cursor(&mut self) {
        // Like Vim, Visual mode may put the cursor on the line break (`v$`).
        let insertish = matches!(self.mode, Mode::Insert | Mode::Replace | Mode::Visual | Mode::VisualLine | Mode::VisualBlock);
        let b = self.bufm();
        let last = b.last_line();
        if b.cursor.line > last {
            b.cursor.line = last;
        }
        let len = b.line_len(b.cursor.line);
        let max = if insertish { len } else { len.saturating_sub(1) };
        if b.cursor.col > max {
            b.cursor.col = max;
        }
    }

    pub fn scroll_to_cursor(&mut self) {
        let tw = self.width.saturating_sub(self.gutter_width());
        let (h, so, ts) = (self.text_height, self.set.scrolloff, self.buf().opt.tabstop);
        let closed = self.closed_folds();
        let b = &mut self.bufs[self.cur];
        let mut v = View::of(b);
        v.scroll_into_view(b, h, tw, so, ts, self.set.wrap, &closed);
        v.apply(b);
        #[cfg(feature = "diff")]
        crate::builtin::diffview::scrolled(self);
    }

    /// The directory of 'undodir'.
    fn undo_dir(&self) -> PathBuf {
        PathBuf::from(crate::ex::expand_tilde(&self.set.undodir))
    }

    /// Buffer `i` was written to its own file: it is no longer modified,
    /// the state is marked for `:earlier 1f`, and with 'undofile' the undo
    /// tree goes to disk. Failing to write the undo file is reported, but
    /// the file itself is written (`:wq` still quits).
    pub(crate) fn written(&mut self, i: usize) {
        #[cfg(feature = "quickfix")]
        self.lint_written(i);
        #[cfg(feature = "gaslight")]
        crate::builtin::gaslight::written(&mut self.bufs[i]);
        #[cfg(feature = "diagram")]
        self.diagram_written(i);
        #[cfg(feature = "lsp")]
        crate::builtin::lsp::written(self, i);
        let dir = self.undo_dir();
        let undofile = self.set.undofile;
        let b = &mut self.bufs[i];
        b.mark_saved();
        let now = b.snapshot();
        b.undo.sync(now);
        b.undo.mark_saved();
        // Without a state there is nothing to keep (and inside `:g`, before
        // the first change is recorded, nothing that could be written).
        if !undofile || b.undo.is_empty() {
            return;
        }
        let Some(f) = b.undo_file(&dir) else { return };
        if let Err(e) = b.save_undo(&f) {
            self.error(format!("E828: Cannot open undo file for writing: {}: {e}", f.display()));
        }
    }

    /// With 'undofile', take the undo tree a new buffer had when its file
    /// was last written (if the text is still the same).
    fn read_undo(&self, b: &mut Buffer) {
        if self.set.undofile {
            if let Some(f) = b.undo_file(&self.undo_dir()) {
                b.load_undo(&f);
            }
        }
    }

    /// After a change that changed nothing, still make an undo step, as Vim
    /// does: `u` right after `x` on an empty line undoes nothing.
    fn touch_undo(&mut self, version: u64) {
        if self.buf().version == version {
            self.bufm().touch();
        }
    }

    fn commit_undo(&mut self, bid: usize, snap: Snapshot) {
        if self.undo_suspend > 0 {
            return;
        }
        if let Some(b) = self.bufs.iter_mut().find(|b| b.id == bid) {
            if b.version != snap.version {
                b.push_undo(snap);
            }
        }
    }

    // ---- normal mode ------------------------------------------------------

    fn normal_key(&mut self, key: Key) {
        // Keys that do not run a command leave the desired column alone
        // (`$` then `2j` or `dd` must still aim at the line end).
        self.want = Want::Keep;
        if key == Key::Esc {
            self.pending.clear();
            return;
        }
        if key == Key::Char('q') && self.pending.is_empty() && self.recording.is_some() {
            self.stop_recording();
            return;
        }
        #[cfg(feature = "explorer")]
        if self.explorer_key(key) {
            return;
        }
        #[cfg(feature = "finder")]
        if let Key::Builtin(b @ (crate::key::Builtin::FindFiles | crate::key::Builtin::FindBuffers)) = key {
            self.pending.clear();
            match b {
                crate::key::Builtin::FindFiles => match std::env::current_dir() {
                    Ok(d) => self.find_files(&d),
                    Err(e) => self.error(e.to_string()),
                },
                _ => self.find_buffers(),
            }
            return;
        }
        #[cfg(feature = "toggles")]
        if key == Key::Builtin(crate::key::Builtin::Toggles) {
            self.pending.clear();
            crate::builtin::toggles::open(self);
            return;
        }
        #[cfg(feature = "brainfog")]
        if key == Key::Enter && self.pending.is_empty() && crate::builtin::brainfog::enter(self) {
            return;
        }
        // `<CR>` in the window of the quickfix list goes to the entry.
        #[cfg(feature = "quickfix")]
        if key == Key::Enter && self.pending.is_empty() && self.qf_here() {
            self.qf_enter();
            return;
        }
        // `<CR>` in a blame window shows the commit of the line.
        #[cfg(feature = "git")]
        if key == Key::Enter && self.pending.is_empty() && crate::builtin::git::blame_enter(self) {
            return;
        }
        // The Markdown preview: opened or closed; `<CR>` on an image in it.
        #[cfg(feature = "preview")]
        if key == Key::Builtin(crate::key::Builtin::Preview) {
            self.pending.clear();
            if let Err(e) = crate::builtin::preview::toggle(self) {
                self.error(e);
            }
            return;
        }
        #[cfg(feature = "preview")]
        if key == Key::Enter && self.pending.is_empty() && crate::builtin::preview::enter(self) {
            return;
        }
        // `CTRL-]` in the help: to the topic under the cursor.
        #[cfg(feature = "help")]
        if key == Key::Builtin(crate::key::Builtin::HelpFollow) {
            self.pending.clear();
            crate::builtin::help::follow(self);
            return;
        }
        // `gx`, `gX`, and `<CR>` in an image buffer.
        #[cfg(feature = "image")]
        if crate::builtin::image::normal_key(self, key) {
            return;
        }
        #[cfg(feature = "ghostty")]
        if crate::builtin::ghostty::key(self, key) {
            return;
        }
        #[cfg(feature = "claude")]
        if crate::builtin::claude::key(self, key) {
            return;
        }
        #[cfg(feature = "lsp")]
        if crate::builtin::lsp::key(self, key) {
            return;
        }
        self.pending.push(key);
        let cmd = match parse_normal(&self.pending) {
            // `zf` where 'foldmethod' makes the folds fails at once (Vim's
            // `foldManualAllowed`): the keys after it are commands again.
            Parsed::Incomplete if self.pending.ends_with(&[Key::Char('z'), Key::Char('f')]) && waits_for(&self.pending, false) == Wait::Operator && !self.folds_by_hand() => {
                self.pending.clear();
                self.error("E350: Cannot create fold with current 'foldmethod'");
                return;
            }
            Parsed::Incomplete => return,
            Parsed::Invalid => {
                self.pending.clear();
                self.beeped = true;
                return;
            }
            Parsed::Done(c) => c,
        };
        self.want = Want::Update;
        let keys = std::mem::take(&mut self.pending);
        self.run_normal(cmd, keys);
    }

    fn run_normal(&mut self, cmd: Cmd, keys: Vec<Key>) {
        let manages_undo = matches!(cmd.act, Act::Undo | Act::Redo | Act::Repeat | Act::Earlier | Act::Later);
        let snap = self.buf().snapshot();
        let bid = self.buf().id;
        if cmd.is_change() && !self.replaying {
            self.dot_rec = Some(keys);
        }
        self.exec_normal(cmd);
        if manages_undo {
            return;
        }
        let awaiting_search = self.mode == Mode::Command && self.search_pending.is_some();
        if matches!(self.mode, Mode::Insert | Mode::Replace) || awaiting_search {
            if self.undo_snap.is_none() {
                self.undo_snap = Some((bid, snap));
            }
        } else {
            self.commit_undo(bid, snap);
            if let Some(rec) = self.dot_rec.take() {
                self.dot = rec;
            }
        }
    }

    /// Finish a change that spanned several key-handling steps (operator +
    /// search prompt): commit its undo step and dot record unless it went on
    /// into Insert mode.
    fn finish_pending_change(&mut self) {
        if matches!(self.mode, Mode::Insert | Mode::Replace) {
            return;
        }
        if let Some((bid, snap)) = self.undo_snap.take() {
            self.commit_undo(bid, snap);
        }
        if let Some(rec) = self.dot_rec.take() {
            self.dot = rec;
        }
    }

    fn exec_normal(&mut self, cmd: Cmd) {
        let n = cmd.count.unwrap_or(1).max(1);
        match cmd.act {
            Act::Move(m) => self.do_move(m, cmd.count),
            Act::Op { op, count2, target } => {
                let count = match (cmd.count, count2) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(1) * b.unwrap_or(1)),
                };
                if let Target::Motion(Motion::SearchPrompt(fwd)) = target {
                    self.search_pending = Some(SearchPending::Op { op, reg: cmd.reg, count });
                    self.enter_cmdline(CmdKind::Search(fwd), String::new());
                    return;
                }
                let v = self.buf().version;
                match self.op_range(op, target, count) {
                    Some(r) => self.apply_op(op, r, cmd.reg, 1),
                    // Like Vim, `x` on an empty line, `X` in the first
                    // column and `diw` on an empty line do nothing, but
                    // they are not failures: a macro goes on. Neither is
                    // `%` (Neovim maps it to matchit, which never fails).
                    None => self.beeped = !matches!(target, Target::Motion(Motion::Left | Motion::Right | Motion::MatchPair) | Target::Object(TextObj::Word(_) | TextObj::Comment, _)),
                }
                // An operator that changed nothing still makes an undo step
                // (`x` on an empty line, `>>` on one), except a delete of an
                // inclusive range on an empty line (`D`, `diw`; Neovim).
                let empty = self.op_empty.get() || matches!(target, Target::Motion(Motion::Left | Motion::Right));
                let skipped = matches!(target, Target::Motion(Motion::MatchPair) | Target::Object(TextObj::Comment, _));
                if !self.beeped && !skipped && op.changes() && (op != Op::Delete || empty) {
                    self.touch_undo(v);
                }
            }
            Act::Insert(at) => self.start_insert(at, n),
            Act::ReplaceChar(c) => self.replace_char(c, n),
            Act::ReplaceMode => {
                self.start_insert(InsertAt::Before, n);
                self.mode = Mode::Replace;
            }
            Act::ToggleCaseChar => self.toggle_case_char(n),
            Act::Put { after } => self.put(cmd.reg, after, n),
            Act::Join { spaces } => {
                let l = self.buf().cursor.line;
                self.join_lines(l, n.max(2), spaces);
            }
            Act::Undo => {
                self.undo_run(&vec![Step::Undo; n], true);
                self.fold_open_cursor();
            }
            Act::Redo => {
                self.undo_run(&vec![Step::Redo(None); n], false);
                self.fold_open_cursor();
            }
            Act::Earlier | Act::Later => {
                let older = cmd.act == Act::Earlier;
                let seq = self.buf().undo.seq_by_count(if older { -(n as i64) } else { n as i64 });
                self.undo_goto(seq, older);
            }
            // In the input line of a Ghostty grid's cell, the editing kiri's (#103).
            #[cfg(feature = "ghostty")]
            Act::TabNext | Act::TabPrev if self.ghostty.grid.peer.is_some() => {
                let name = if cmd.act == Act::TabNext { "tabnext" } else { "tabprevious" };
                let ex = cmd.count.map_or(name.to_string(), |c| format!("{name} {c}"));
                if let Some(Err(e)) = crate::builtin::grid::elsewhere(self, &ex) {
                    self.error(e);
                }
            }
            Act::TabNext => self.tab_next(cmd.count),
            Act::TabPrev => self.tab_prev(cmd.count),
            #[cfg(feature = "brainfog")]
            Act::ChangeOlder => crate::builtin::brainfog::step(self, -(n as isize)),
            #[cfg(feature = "brainfog")]
            Act::ChangeNewer => crate::builtin::brainfog::step(self, n as isize),
            Act::Repeat => self.repeat(cmd.count),
            Act::Visual => self.enter_visual(Mode::Visual),
            Act::VisualLine => self.enter_visual(Mode::VisualLine),
            Act::VisualBlock => self.enter_visual(Mode::VisualBlock),
            Act::Reselect => {
                if let Some((m, a, c, dollar)) = self.last_visual {
                    // Lines may have gone since: keep both ends in the buffer.
                    let b = self.bufm();
                    let fit = |p: Pos| {
                        let l = p.line.min(b.last_line());
                        Pos::new(l, p.col.min(b.line_len(l)))
                    };
                    let (a, c) = (fit(a), fit(c));
                    b.cursor = c;
                    if dollar {
                        b.want_col = usize::MAX;
                        b.want_dirty = false;
                        self.want = Want::Keep;
                    }
                    self.mode = m;
                    self.vanchor = a;
                } else {
                    self.beeped = true;
                }
            }
            Act::CmdLine => self.enter_cmdline(CmdKind::Ex, String::new()),
            Act::Search { fwd } => self.enter_cmdline(CmdKind::Search(fwd), String::new()),
            Act::Scroll(s) => self.scroll(s, cmd.count),
            Act::Fold(c) => {
                // Neovim's fold commands leave the desired column alone.
                self.want = Want::Keep;
                let l = self.buf().cursor.line;
                match c {
                    'd' | 'D' => self.fold_delete(l, l, c == 'D'),
                    'E' => self.fold_erase(),
                    _ => self.fold_cmd(c, cmd.count),
                }
            }
            Act::WriteQuit => self.run_ex("x"),
            Act::QuitForce => {
                if let Err(e) = self.quit_window(true) {
                    self.error(e);
                }
            }
            Act::SetMark(c) => match c {
                // `m'` is a jump from here (Vim's `setpcmark`).
                '`' | '\'' => self.set_pcmark(),
                'A'..='Z' => self.set_file_mark(c),
                _ => {
                    let b = self.bufm();
                    b.changes.get_or_insert_with(Vec::new);
                    b.marks.insert(c, b.cursor);
                }
            },
            Act::AltFile => match self.alt_buffer() {
                Ok(i) => self.switch_buffer(i),
                Err(e) => self.error(e),
            },
            Act::JumpOlder | Act::JumpNewer => {
                let n = n as isize;
                let ok = !matches!(self.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock)
                    && self.jump_along(if cmd.act == Act::JumpOlder { -n } else { n });
                if ok {
                    self.want = Want::Update;
                } else {
                    self.beeped = true;
                }
            }
            Act::Increment(d) => {
                // Vim makes the undo step before it looks for a number.
                let v = self.buf().version;
                self.increment(d * n as i64);
                self.touch_undo(v);
            }
            Act::FileInfo => self.file_info(),
            #[cfg(feature = "diff")]
            Act::DiffGetPut(put) => {
                // The desired column stays (Vim).
                self.want = Want::Keep;
                if let Err(e) = crate::builtin::diffview::get_put(self, put, None) {
                    self.error(e);
                }
            }
            // Not parsed without diff mode.
            #[cfg(not(feature = "diff"))]
            Act::DiffGetPut(_) => unreachable!(),
            Act::Interrupt => self.info("Type  :qa!  and press <Enter> to abandon all changes and exit"),
            Act::Record(r) => self.recording = Some((r, Vec::new())),
            Act::StopRecord => self.stop_recording(),
            Act::PlayMacro(r) => self.play_macro(r, n),
            Act::Window(c) => {
                if let Err(e) = self.wincmd(c, cmd.count) {
                    self.error(e);
                }
            }
        }
    }

    /// Undo (or redo) one step. Like Vim, the cursor goes to the first line
    /// that changed: to where it was before the change if that was on this
    /// line, otherwise as `begin_line_sol` puts it.
    pub(crate) fn undo_do(&mut self, step: Step) -> bool {
        let want = self.buf().want(self.buf().opt.tabstop);
        let before = self.buf().text.clone();
        let b = self.bufm();
        if !b.undo_step(step) {
            return false;
        }
        // `Buffer::undo_step` restored the cursor saved with the change.
        let saved = b.cursor;
        if let Some(l) = first_diff_line(&before, &b.text) {
            if l != saved.line {
                self.begin_line_sol(l, want);
            }
        }
        true
    }

    /// Take `steps` in the undo tree and report like Vim ("1 line less;
    /// before #3  5 seconds ago"); `older` says which end was reached when
    /// nothing could be done. Returns whether anything changed.
    pub(crate) fn undo_run(&mut self, steps: &[Step], older: bool) -> bool {
        let lines = self.buf().line_count() as i64;
        let mut last = None;
        let mut done = 0;
        for &s in steps {
            if !self.undo_do(s) {
                break;
            }
            last = Some(s);
            done += 1;
        }
        let Some(last) = last else {
            self.beeped = true;
            self.info(if older { "Already at oldest change" } else { "Already at newest change" });
            return false;
        };
        let b = self.buf();
        let what = match b.line_count() as i64 - lines {
            -1 => "1 line less".to_string(),
            d if d < 0 => format!("{} fewer lines", -d),
            1 => "1 more line".to_string(),
            d if d > 0 => format!("{d} more lines"),
            _ if done == 1 => "1 change".to_string(),
            _ => format!("{done} changes"),
        };
        // The change last undone ("before") or redone ("after").
        let (word, node) = match last {
            Step::Undo => ("before", b.undo.next_redo()),
            Step::Redo(_) => ("after", b.undo.current()),
        };
        if let Some(n) = node {
            let ago = match undo::now().saturating_sub(n.time) {
                1 => "1 second ago".to_string(),
                s if s < 100 => format!("{s} seconds ago"),
                s if s < 6000 => format!("{} minutes ago", s / 60),
                s if s < 360_000 => format!("{} hours ago", s / 3600),
                s => format!("{} days ago", s / 86_400),
            };
            let msg = format!("{what}; {word} #{}  {ago}", n.seq);
            self.info(msg);
        }
        true
    }

    /// Go to the text state numbered `seq` (`g-`, `:undo N`, `:earlier`).
    pub(crate) fn undo_goto(&mut self, seq: u64, older: bool) -> bool {
        match self.buf().undo.path_to(seq) {
            Some(steps) => self.undo_run(&steps, older),
            None => {
                self.beeped = true;
                self.info(if older { "Already at oldest change" } else { "Already at newest change" });
                false
            }
        }
    }

    fn stop_recording(&mut self) {
        if let Some((r, mut keys)) = self.recording.take() {
            keys.pop(); // the `q` that stopped recording
            self.regs.record(r, Key::to_register(&keys));
        }
    }

    fn play_macro(&mut self, r: char, n: usize) {
        let r = if r == '@' {
            match self.last_macro {
                Some(r) => r,
                None => {
                    self.error("E748: No previously used register");
                    return;
                }
            }
        } else {
            r
        };
        if r == ':' {
            if let Some(c) = self.cmd_hist.last().cloned() {
                for _ in 0..n {
                    self.run_ex(&c);
                }
            }
            self.last_macro = Some(r);
            return;
        }
        let Some(reg) = self.regs.get(r).filter(|reg| !reg.text.is_empty()) else {
            self.beeped = true;
            return;
        };
        if self.macro_depth > 100 {
            self.error("E169: Command too recursive");
            return;
        }
        self.last_macro = Some(r);
        let keys = Key::parse_register(&reg.text);
        self.macro_depth += 1;
        for _ in 0..n {
            // Like Vim, a command that fails aborts the rest of the macro
            // (and, through `beeped`, of the macro or mapping that ran it).
            if !self.run_keys(&keys, true) || self.quit {
                break;
            }
        }
        self.macro_depth -= 1;
    }

    fn do_move(&mut self, m: Motion, count: Option<usize>) {
        if let Motion::SearchPrompt(fwd) = m {
            if matches!(self.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock) {
                self.search_pending = Some(SearchPending::Visual(self.mode));
            }
            self.enter_cmdline(CmdKind::Search(fwd), String::new());
            return;
        }
        // A file mark in another file: into that file.
        if let Motion::Mark(c @ 'A'..='Z', lw) = m {
            if self.file_mark_elsewhere(c) {
                if let Err(e) = self.goto_file_mark(c, lw) {
                    self.error(e);
                }
                self.want = Want::Update;
                return;
            }
        }
        let before = self.buf().cursor;
        let Some((p, _)) = self.eval_motion(m, count, false) else {
            self.beeped = m != Motion::MatchPair;
            return;
        };
        let keeps_col = !self.set.startofline && m.honours_sol();
        if keeps_col {
            // The column came from the desired column; keep it (and fix it
            // now if it is tracked lazily, before the cursor moves).
            self.materialize_want();
        }
        if m.is_jump() {
            self.set_pcmark_at(before);
        }
        let b = self.bufm();
        b.cursor = p;
        self.want = match m {
            _ if keeps_col => Want::Keep,
            Motion::Up | Motion::Down | Motion::ScreenUp | Motion::ScreenDown => Want::Keep,
            Motion::LineEnd => Want::End,
            _ => Want::Update,
        };
        // Neovim's default 'foldopen': the motions that open the fold they
        // land in ("hor", "block", "percent", "mark", "search").
        use Motion::*;
        if matches!(
            m,
            Left | Right | LineStart | FirstNonBlank | LineEnd | WordFwd(_) | WordBack(_) | WordEnd(_) | WordEndBack(_) | Find { .. } | RepeatFind(_) | ScreenLineStart | ScreenLineEnd | ParaFwd | ParaBack | MatchPair | Mark(..) | SearchNext(_) | SearchWord(_)
        ) {
            self.fold_open_cursor();
        }
    }

    fn get_mark(&self, c: char) -> Option<Pos> {
        let b = self.buf();
        let c = if c == '`' { '\'' } else { c };
        let p = match b.marks.get(&c) {
            Some(p) => *p,
            // A file mark, when it is in this file (`file_mark_elsewhere`
            // handles the others; an operator cannot use them: E20).
            None if c.is_ascii_uppercase() => self.file_mark_here(c)?,
            // With one end of the selection deleted (`:delmarks <`), both
            // marks are the other end (Neovim).
            None if c == '<' => *b.marks.get(&'>')?,
            None if c == '>' => *b.marks.get(&'<')?,
            None => return None,
        };
        let l = p.line.min(b.last_line());
        Some(Pos::new(l, p.col.min(b.line_len(l))))
    }

    pub(crate) fn mark(&self, c: char) -> Option<Pos> {
        self.get_mark(c)
    }

    fn search_step(&mut self, pat: &str, from: Pos, fwd: bool) -> Option<(Pos, Pos)> {
        let re = match self.regex_for(pat) {
            Ok(r) => r,
            Err(e) => {
                self.error(e);
                return None;
            }
        };
        match search::find(self.buf(), &re, from, fwd, self.set.wrapscan) {
            Some((s, e, wrapped)) => {
                if wrapped {
                    // A warning, not an error: it must not abort macros.
                    self.info(if fwd { "search hit BOTTOM, continuing at TOP" } else { "search hit TOP, continuing at BOTTOM" });
                }
                Some((s, e))
            }
            None => {
                self.error(format!("E486: Pattern not found: {pat}"));
                None
            }
        }
    }

    /// Fix the desired column from the cursor *before* a vertical move, so a
    /// lazily-tracked column (batch mode) is not recomputed mid-sequence.
    fn materialize_want(&mut self) {
        let ts = self.buf().opt.tabstop;
        let b = self.bufm();
        if b.want_dirty {
            b.want_col = b.want(ts);
            b.want_dirty = false;
        }
    }

    /// Put the cursor on line `l` like Vim's `beginline(BL_SOL | BL_FIX)`:
    /// with 'startofline' on the first non-blank, otherwise (Neovim's
    /// default) in the desired column `want`, which is kept. `want` must be
    /// taken before the command changes the text or moves the cursor.
    pub(crate) fn begin_line_sol(&mut self, l: usize, want: usize) {
        let (sol, ts) = (self.set.startofline, self.buf().opt.tabstop);
        let b = self.bufm();
        let l = l.min(b.last_line());
        if sol {
            b.cursor = Pos::new(l, b.first_non_blank(l));
        } else {
            b.cursor = Pos::new(l, b.col_for_display(l, want, ts));
            b.want_col = want;
            b.want_dirty = false;
            self.want = Want::Keep;
        }
    }

    fn eval_motion(&mut self, m: Motion, count: Option<usize>, for_op: bool) -> Option<(Pos, MKind)> {
        use MKind::*;
        let n = count.unwrap_or(1).max(1);
        // Without 'wrap' a screen row is a line.
        let m = match m {
            Motion::ScreenDown if !self.set.wrap => Motion::Down,
            Motion::ScreenUp if !self.set.wrap => Motion::Up,
            m => m,
        };
        if matches!(m, Motion::Up | Motion::Down | Motion::ScreenUp | Motion::ScreenDown) {
            self.materialize_want();
        }
        match m {
            Motion::Find { c, fwd, till } => {
                self.last_find = Some((c, fwd, till));
                let b = self.buf();
                let col = motion::find_in_line(b, b.cursor, c, fwd, till, n, false)?;
                return Some((Pos::new(b.cursor.line, col), if fwd { Inclusive } else { Exclusive }));
            }
            Motion::RepeatFind(rev) => {
                let (c, fwd, till) = self.last_find?;
                let fwd = fwd != rev;
                let b = self.buf();
                let col = motion::find_in_line(b, b.cursor, c, fwd, till, n, true)?;
                return Some((Pos::new(b.cursor.line, col), if fwd { Inclusive } else { Exclusive }));
            }
            #[cfg(feature = "diff")]
            Motion::DiffChange(fwd) => {
                let l = crate::builtin::diffview::next_change(self, fwd, n)?;
                return Some((Pos::new(l, 0), Exclusive));
            }
            Motion::Fold { updown, fwd } => return Some((self.fold_motion(updown, fwd, n)?, Exclusive)),
            Motion::SearchNext(rev) => {
                let Some(pat) = self.last_search.clone() else {
                    self.error("E35: No previous regular expression");
                    return None;
                };
                let fwd = self.last_search_fwd != rev;
                self.hl_off = false;
                let mut p = self.buf().cursor;
                for _ in 0..n {
                    p = self.search_step(&pat, p, fwd)?.0;
                }
                return Some((p, Exclusive));
            }
            Motion::SearchWord(fwd) => {
                let b = self.buf();
                let cur = b.cursor;
                let chars: Vec<char> = b.line_slice(cur.line).chars().collect();
                let mut s = cur.col;
                while s < chars.len() && !is_keyword_char(chars[s]) {
                    s += 1;
                }
                if s >= chars.len() {
                    self.error("E348: No string under cursor");
                    return None;
                }
                while s > 0 && is_keyword_char(chars[s - 1]) {
                    s -= 1;
                }
                let mut e = s;
                while e < chars.len() && is_keyword_char(chars[e]) {
                    e += 1;
                }
                let word: String = chars[s..e].iter().collect();
                let pat = format!("\\<{}\\>", regex::escape(&word));
                self.last_search = Some(pat.clone());
                self.last_search_fwd = fwd;
                self.hl_off = false;
                self.search_hist.retain(|h| *h != pat);
                self.search_hist.push(pat.clone());
                let mut p = Pos::new(cur.line, s);
                for _ in 0..n {
                    p = self.search_step(&pat, p, fwd)?.0;
                }
                return Some((p, Exclusive));
            }
            _ => {}
        }
        let h = self.text_height.max(1);
        let so = self.set.scrolloff.min((h - 1) / 2);
        let ts = self.buf().opt.tabstop;
        // Text width of the window, for screen-row motions.
        let tw = self.width.saturating_sub(self.gutter_width()).max(2);
        let wrap = self.set.wrap;
        // Only `M` and `L` need the lines on screen (counting them walks
        // the wrapped lines).
        // The closed folds (#61): each is one line for moving up and down.
        let closed = self.closed_folds();
        let fold_at = |l: usize| crate::fold::lookup(&closed, l);
        let shown = if matches!(m, Motion::ScreenMid | Motion::ScreenBottom) { self.shown_lines() } else { (0, 0) };
        let mut screen_want = None;
        let b = self.buf();
        let r = &b.text;
        let cur = b.cursor;
        let last = b.last_line();
        // Words start from the end of a closed fold (`w`, `e`), or its
        // start (`b`), as in Vim.
        let idx = match (m, fold_at(cur.line)) {
            (Motion::WordFwd(_) | Motion::WordEnd(_), Some((_, e))) => b.pos_to_idx(Pos::new(e, b.line_len(e).saturating_sub(1))),
            (Motion::WordBack(_), Some((s, _))) => b.pos_to_idx(Pos::new(s, 0)),
            _ => b.pos_to_idx(cur),
        };
        let fnb = |l: usize| Pos::new(l, b.first_non_blank(l));
        // `G`, `gg`, `H`, `M`, `L`: see `begin_line_sol`.
        let want = if self.set.startofline || !m.honours_sol() { 0 } else { b.want(ts) };
        let sol = |l: usize| if self.set.startofline { fnb(l) } else { Pos::new(l, b.col_for_display(l, want, ts)) };
        let res = match m {
            Motion::Left => {
                // Vim: after an operator, `h` / `l` on an empty line are not
                // an error but an empty range (`cl` there starts inserting).
                if cur.col == 0 {
                    return (for_op && b.line_len(cur.line) == 0).then_some((cur, Exclusive));
                }
                (Pos::new(cur.line, cur.col.saturating_sub(n)), Exclusive)
            }
            Motion::Right => {
                let len = b.line_len(cur.line);
                let visual = matches!(self.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock);
                let max = if for_op || visual { len } else { len.saturating_sub(1) };
                if cur.col >= max {
                    return (for_op && len == 0).then_some((cur, Exclusive));
                }
                (Pos::new(cur.line, (cur.col + n).min(max)), Exclusive)
            }
            Motion::Up => {
                // Vim's `cursor_up`: from the start of a closed fold, to the
                // start of each one entered.
                let start = fold_at(cur.line).map_or(cur.line, |f| f.0);
                if start == 0 {
                    return None;
                }
                let mut l = start.saturating_sub(n);
                if !closed.is_empty() {
                    l = start;
                    for _ in 0..n {
                        if l == 0 {
                            break;
                        }
                        l = fold_at(l - 1).map_or(l - 1, |f| f.0);
                    }
                }
                (Pos::new(l, b.col_for_display(l, b.want_col, ts)), Linewise)
            }
            Motion::Down => {
                if fold_at(cur.line).map_or(cur.line, |f| f.1) >= last {
                    return None;
                }
                let mut l = (cur.line + n).min(last);
                if !closed.is_empty() {
                    l = cur.line;
                    for _ in 0..n {
                        l = fold_at(l).map_or(l, |f| f.1) + 1;
                        if l >= last {
                            break;
                        }
                    }
                    l = l.min(last);
                }
                (Pos::new(l, b.col_for_display(l, b.want_col, ts)), Linewise)
            }
            Motion::LineStart => (Pos::new(cur.line, 0), Exclusive),
            Motion::FirstNonBlank => {
                // Vim: on a line of blanks, `^` stops at the last blank.
                let len = b.line_len(cur.line);
                (Pos::new(cur.line, b.first_non_blank(cur.line).min(len.saturating_sub(1))), Exclusive)
            }
            Motion::LineEnd => {
                let l = (cur.line + n - 1).min(last);
                let end = if matches!(self.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock) { b.line_len(l) } else { b.line_len(l).saturating_sub(1) };
                (Pos::new(l, end), Inclusive)
            }
            Motion::WordFwd(big) => {
                let mut i = idx;
                for _ in 0..n {
                    let j = motion::next_word_start(r, i, big);
                    if j == i {
                        break;
                    }
                    i = j;
                }
                (b.idx_to_pos(i), Exclusive)
            }
            Motion::WordBack(big) => {
                let mut i = idx;
                for _ in 0..n {
                    i = motion::prev_word_start(r, i, big);
                }
                (b.idx_to_pos(i), Exclusive)
            }
            Motion::WordEnd(big) => {
                let mut i = idx;
                for _ in 0..n {
                    i = motion::word_end(r, i, big);
                }
                (b.idx_to_pos(i), Inclusive)
            }
            Motion::WordEndBack(big) => {
                // Fails on the first character of the buffer; a count stops there.
                if idx == 0 {
                    return None;
                }
                let mut i = idx;
                for _ in 0..n {
                    i = motion::prev_word_end(r, i, big);
                }
                (b.idx_to_pos(i), Inclusive)
            }
            Motion::GotoLine => (sol(count.map_or(last, |c| c.saturating_sub(1).min(last))), Linewise),
            Motion::GotoFirst => (sol(count.map_or(0, |c| c.saturating_sub(1).min(last))), Linewise),
            Motion::MatchPair => (motion::match_pair(b, cur)?, Inclusive),
            Motion::ParaFwd => (motion::para_fwd(b, cur.line, n), Exclusive),
            Motion::ParaBack => (motion::para_back(b, cur.line, n), Exclusive),
            Motion::ScreenTop => {
                let off = if b.top == 0 { 0 } else { so };
                let mut l = (b.top + (n - 1).max(off)).min(last);
                if !closed.is_empty() {
                    l = fold_at(b.top.min(last)).map_or(b.top.min(last), |f| f.0);
                    for _ in 0..(n - 1).max(off) {
                        let next = fold_at(l).map_or(l, |f| f.1) + 1;
                        if next > last {
                            break;
                        }
                        l = next;
                    }
                }
                (sol(l), Linewise)
            }
            Motion::ScreenMid => (sol(shown.1), Linewise),
            Motion::ScreenBottom => {
                let bottom = shown.0;
                let off = if bottom == last { 0 } else { so };
                (sol(bottom.saturating_sub((n - 1).max(off)).max(b.top).min(last)), Linewise)
            }
            Motion::ScreenDown | Motion::ScreenUp => {
                // Like Vim's `nv_screengo`: keep the column within the row.
                let want = b.want(ts);
                let scol = if want == usize::MAX { tw - 1 } else { want % tw };
                // A closed fold is one row.
                let rows = |l: usize| crate::fold::rows(&closed, l, |l| wrap::rows(b, l, tw, ts));
                let (mut line, mut row) = match fold_at(cur.line) {
                    Some((s, _)) => (s, 0),
                    None => (cur.line, wrap::place(b, cur.line, cur.col, tw, ts).0),
                };
                let mut moved = false;
                for _ in 0..n {
                    let end = fold_at(line).map_or(line, |f| f.1);
                    if m == Motion::ScreenDown {
                        if row + 1 < rows(line) {
                            row += 1;
                        } else if end < last {
                            line = end + 1;
                            row = 0;
                        } else {
                            break;
                        }
                    } else if row > 0 {
                        row -= 1;
                    } else if line > 0 {
                        line = fold_at(line - 1).map_or(line - 1, |f| f.0);
                        row = rows(line) - 1;
                    } else {
                        break;
                    }
                    moved = true;
                }
                if !moved {
                    return None;
                }
                screen_want = Some(if want == usize::MAX { want } else { row * tw + scol });
                (Pos::new(line, wrap::char_at(b, line, row, scol, tw, ts).unwrap_or(0)), Exclusive)
            }
            Motion::ScreenLineStart | Motion::ScreenLineEnd => {
                let start = m == Motion::ScreenLineStart;
                let col = if wrap {
                    let row = wrap::place(b, cur.line, cur.col, tw, ts).0;
                    wrap::char_at(b, cur.line, row, if start { 0 } else { tw - 1 }, tw, ts).unwrap_or(0)
                } else {
                    // The first / last char in view.
                    let c = b.col_for_display(cur.line, if start { b.left } else { b.left + tw - 1 }, ts);
                    c.min(b.line_len(cur.line).saturating_sub(1))
                };
                (Pos::new(cur.line, col), if start { Exclusive } else { Inclusive })
            }
            Motion::NextLine => {
                if cur.line >= last {
                    return None;
                }
                (fnb((cur.line + n).min(last)), Linewise)
            }
            Motion::PrevLine => {
                if cur.line == 0 {
                    return None;
                }
                (fnb(cur.line.saturating_sub(n)), Linewise)
            }
            Motion::CurLine => (fnb((cur.line + n - 1).min(last)), Linewise),
            Motion::Mark(c, lw) => {
                let p = self.get_mark(c)?;
                if lw {
                    (fnb(p.line), Linewise)
                } else {
                    (p, Exclusive)
                }
            }
            Motion::SearchPrompt(_) => return None,
            Motion::Find { .. } | Motion::RepeatFind(_) | Motion::SearchNext(_) | Motion::SearchWord(_) | Motion::DiffChange(_) | Motion::Fold { .. } => unreachable!(),
        };
        if let Some(w) = screen_want {
            let b = self.bufm();
            b.want_col = w;
            b.want_dirty = false;
        }
        Some(res)
    }

    /// The last line shown whole in the window, and the line in the middle
    /// of the rows those lines use (for `L` and `M`; with 'wrap' counted in
    /// screen rows, like Vim).
    fn shown_lines(&self) -> (usize, usize) {
        let b = self.buf();
        let h = self.text_height.max(1);
        let last = b.last_line();
        // Inside `:normal` and `:g` the window is not scrolled until the
        // end: lines may have gone, leaving `top` past the last one.
        let (top, skip) = if b.top > last { (last, 0) } else { (b.top, b.skip) };
        // Closed folds (#61) are one row.
        let w = &self.wins[self.win_idx(self.win)];
        let closed = if w.folds.list.is_empty() { Vec::new() } else { w.folds.closed_list(&w.opt) };
        if !self.set.wrap && closed.is_empty() {
            let bottom = (top + h - 1).min(last);
            return (bottom, (top + bottom) / 2);
        }
        let tw = self.width.saturating_sub(self.gutter_width()).max(2);
        let wrap = self.set.wrap;
        let rows = |l: usize| crate::fold::rows(&closed, l, |l| if wrap { wrap::rows(b, l, tw, self.buf().opt.tabstop) } else { 1 });
        let start = |l: usize| crate::fold::lookup(&closed, l).map_or(l, |f| f.0);
        let (mut bottom, mut used) = (top, rows(top).saturating_sub(skip));
        while bottom < last && used + rows(bottom + 1) <= h {
            bottom += 1;
            used += rows(bottom);
        }
        // The line holding the middle row.
        let (mut mid, mut acc) = (top, rows(top).saturating_sub(skip));
        while acc < used.div_ceil(2) && mid < bottom {
            mid += 1;
            acc += rows(mid);
        }
        (start(bottom), start(mid))
    }

    fn op_range(&mut self, op: Op, target: Target, count: Option<usize>) -> Option<Range> {
        self.excl_linewise.set(false);
        self.op_empty.set(false);
        self.op_start.set(None);
        let n = count.unwrap_or(1).max(1);
        match target {
            Target::Line => {
                let closed = self.closed_folds();
                let fold_at = |l: usize| crate::fold::lookup(&closed, l);
                let b = self.buf();
                self.op_start.set(Some(b.cursor));
                let l = b.cursor.line;
                let last = b.last_line();
                // Like Vim, a count runs up to the last line, but `3dd` on
                // the last line itself fails.
                if n > 1 && fold_at(l).map_or(l, |f| f.1) == last {
                    return None;
                }
                if closed.is_empty() {
                    return Some(Range::Lines(l, (l + n - 1).min(last)));
                }
                // A closed fold is one line, and taken whole.
                let mut e = l;
                for _ in 1..n {
                    e = fold_at(e).map_or(e, |f| f.1) + 1;
                    if e >= last {
                        break;
                    }
                }
                let e = e.min(last);
                Some(Range::Lines(fold_at(l).map_or(l, |f| f.0), fold_at(e).map_or(e, |f| f.1)))
            }
            Target::Object(TextObj::Comment, _) => self.comment_object().map(|(a, z)| Range::Lines(a, z)),
            Target::Object(o, around) => {
                let r = self.textobj(o, around, n, op == Op::Change)?;
                // `daw` from an empty line can cover whole lines.
                Some(if op == Op::Delete && matches!(o, TextObj::Word(_)) { self.delete_linewise(r) } else { r })
            }
            Target::Motion(m) => {
                let b = self.buf();
                let cur = b.cursor;
                if op == Op::Change {
                    if let Motion::WordFwd(big) = m {
                        if b.char_at(cur).is_some_and(|c| !c.is_whitespace()) {
                            // `cw` behaves like `ce`.
                            let r = &b.text;
                            let idx = b.pos_to_idx(cur);
                            let mut i = idx;
                            for k in 0..n {
                                if k == 0 && motion::at_word_end(r, i, big) {
                                    continue;
                                }
                                i = motion::word_end(r, i, big);
                            }
                            return Some(Range::Chars(idx, i + 1));
                        }
                    }
                }
                let (p, kind) = self.eval_motion(m, count, true)?;
                let closed = self.closed_folds();
                let b = self.buf();
                let (mut s, mut e) = if p < cur { (p, cur) } else { (cur, p) };
                // Closed folds are taken whole (Vim's `do_pending_operator`),
                // except by an `l` that ran into the end of the line (`x` on
                // the last character: Neovim deletes only that).
                let closed = if m == Motion::Right && cur.col + n >= b.line_len(cur.line) { Vec::new() } else { closed };
                if let Some((fs, _)) = crate::fold::lookup(&closed, s.line) {
                    s = Pos::new(fs, 0);
                }
                let mut to_fold_end = false;
                // `w` from a closed fold stops at its end (the end of a line).
                if let (Motion::WordFwd(_), Some((_, fe))) = (m, crate::fold::lookup(&closed, cur.line)) {
                    e = Pos::new(fe, b.line_len(fe));
                    to_fold_end = true;
                }
                if e.col > 0 || kind != MKind::Exclusive {
                    if let Some((_, fe)) = crate::fold::lookup(&closed, e.line) {
                        e = Pos::new(fe, b.line_len(fe));
                        to_fold_end = true;
                    }
                }
                self.op_start.set(Some(s));
                let r = match kind {
                    MKind::Linewise => Range::Lines(s.line, e.line),
                    MKind::Exclusive if to_fold_end => Range::Chars(b.pos_to_idx(s), b.pos_to_idx(e)),
                    MKind::Inclusive => {
                        let ei = b.pos_to_idx(e) + usize::from(e.col < b.line_len(e.line));
                        Range::Chars(b.pos_to_idx(s), ei)
                    }
                    MKind::Exclusive => {
                        // `dw` on the last word of a line stops at the line end.
                        if let Motion::WordFwd(big) = m {
                            e = b.idx_to_pos(motion::next_word_start_op(&b.text, b.pos_to_idx(s), big, n));
                        }
                        self.op_empty.set(s == e);
                        self.exclusive_range(s, e)
                    }
                };
                Some(if op == Op::Delete { self.delete_linewise(r) } else { r })
            }
        }
    }

    /// Vim's `op_delete`: a characterwise delete over several lines that
    /// starts in the indent and leaves only blanks at the end of its last
    /// line deletes whole lines (`d}` on a paragraph, `de` from an empty line).
    fn delete_linewise(&self, r: Range) -> Range {
        let Range::Chars(si, ei) = r else { return r };
        let b = self.buf();
        let (s, e) = (b.idx_to_pos(si), b.idx_to_pos(ei));
        if e.line <= s.line || s.col > b.first_non_blank(s.line) {
            return r;
        }
        let rest = b.text.slice(ei..b.line_end(e.line));
        if rest.chars().all(|c| c == ' ' || c == '\t') {
            Range::Lines(s.line, e.line)
        } else {
            r
        }
    }

    /// Range of an exclusive motion from `s` to `e` (s <= e), applying Vim's
    /// rule that an exclusive motion ending in column 0 moves its end to the
    /// previous line and may become linewise (`:h exclusive-linewise`).
    fn exclusive_range(&self, s: Pos, mut e: Pos) -> Range {
        let b = self.buf();
        if e.col == 0 && e.line > s.line {
            if s.col <= b.first_non_blank(s.line) {
                self.excl_linewise.set(true);
                return Range::Lines(s.line, e.line - 1);
            }
            e = Pos::new(e.line - 1, b.line_len(e.line - 1));
        }
        Range::Chars(b.pos_to_idx(s), b.pos_to_idx(e))
    }

    fn textobj(&self, o: TextObj, around: bool, n: usize, change: bool) -> Option<Range> {
        let b = self.buf();
        let cur = b.cursor;
        let (s, mut e) = match o {
            TextObj::Word(big) => motion::obj_word(b, cur, big, around)?,
            TextObj::Quote(q) => motion::obj_quote(b, cur, q, around)?,
            TextObj::Comment => return None, // `op_range` asks `comment_object`
            TextObj::Bracket(op, cl) => match motion::obj_bracket(b, cur, op, cl, around, n)? {
                motion::ObjRange::Chars(s, e) => (s, e),
                motion::ObjRange::Lines(a, z) => return Some(Range::Lines(a, z)),
            },
            TextObj::Para => {
                let (a, z) = motion::obj_para(b, cur.line, around, n);
                return Some(Range::Lines(a, z));
            }
        };
        if change && !around && e > s && b.text.char(e - 1) == '\n' {
            e -= 1;
        }
        Some(Range::Chars(s, e))
    }

    pub(crate) fn range_reg(&self, r: Range) -> Reg {
        let b = self.buf();
        match r {
            Range::Lines(a, z) => {
                let mut text = b.text.slice(b.line_start(a)..b.line_end(z)).to_string();
                text.push('\n');
                Reg { text, linewise: true, block: None }
            }
            Range::Chars(s, e) => Reg { text: b.text.slice(s..e).to_string(), linewise: false, block: None },
        }
    }

    fn range_lines(&self, r: Range) -> (usize, usize) {
        let b = self.buf();
        match r {
            Range::Lines(a, z) => (a, z),
            Range::Chars(s, e) => (b.text.char_to_line(s), b.text.char_to_line(e.saturating_sub(1).max(s))),
        }
    }

    pub(crate) fn delete_range(&mut self, r: Range) {
        let b = self.bufm();
        match r {
            Range::Lines(a, z) => {
                let n = b.line_count();
                let (s, e) = if z + 1 < n {
                    (b.line_start(a), b.line_start(z + 1))
                } else if a > 0 {
                    (b.line_start(a) - 1, b.text.len_chars())
                } else {
                    (0, b.text.len_chars())
                };
                b.remove(s..e);
                if a == 0 && z + 1 >= n {
                    b.empty = true;
                }
                let l = a.min(b.last_line());
                b.cursor = Pos::new(l, b.first_non_blank(l));
            }
            Range::Chars(s, e) => {
                b.remove(s..e);
                b.cursor = b.idx_to_pos(s);
            }
        }
    }

    pub(crate) fn apply_op(&mut self, op: Op, r: Range, reg: Option<char>, times: usize) {
        // Desired column before anything changes, for `begin_line_sol`.
        let want = if matches!(op, Op::Delete | Op::Indent | Op::Dedent) { self.buf().want(self.buf().opt.tabstop) } else { 0 };
        let excl_linewise = self.excl_linewise.replace(false);
        match op {
            Op::Yank => {
                let rg = self.range_reg(r);
                self.regs.yank(reg, rg);
                let b = self.bufm();
                match r {
                    Range::Lines(a, z) => {
                        if b.cursor.line > a {
                            b.cursor.line = a;
                        }
                        if z - a + 1 > 2 {
                            self.info(format!("{} lines yanked", z - a + 1));
                        }
                    }
                    Range::Chars(s, _) => b.cursor = b.idx_to_pos(s),
                }
            }
            // Vim: in an empty buffer, or over an empty range (`dl` on an
            // empty line), there is nothing to delete or yank.
            Op::Delete if self.buf().empty || matches!(r, Range::Chars(s, e) if s == e) => {}
            Op::Delete => {
                let rg = self.range_reg(r);
                self.regs.delete(reg, rg);
                let before = self.buf().line_count();
                self.delete_range(r);
                // Neovim: a linewise delete keeps the column unless the range
                // came from an exclusive motion (`d}` from column 0), which
                // goes to the first non-blank like `delete_range` does.
                if matches!(r, Range::Lines(..)) && !excl_linewise {
                    let l = self.buf().cursor.line;
                    self.begin_line_sol(l, want);
                }
                let gone = before - self.buf().line_count();
                if gone > 2 {
                    self.info(format!("{gone} fewer lines"));
                }
            }
            Op::Change => {
                if !self.buf().empty && !matches!(r, Range::Chars(s, e) if s == e) {
                    let rg = self.range_reg(r);
                    self.regs.delete(reg, rg);
                }
                match r {
                    Range::Lines(a, z) => {
                        let indent = if self.buf().opt.autoindent { self.buf().leading_ws(a) } else { String::new() };
                        let b = self.bufm();
                        let (s, e) = (b.line_start(a), b.line_end(z));
                        b.replace(s..e, &indent);
                        b.cursor = Pos::new(a, indent.chars().count());
                    }
                    Range::Chars(s, e) => {
                        let b = self.bufm();
                        b.remove(s..e);
                        b.cursor = b.idx_to_pos(s);
                    }
                }
                self.begin_insert_mode(1, None);
                if let Range::Lines(a, _) = r {
                    self.ai_line = Some(a);
                }
            }
            Op::Indent | Op::Dedent => {
                let (a, z) = self.range_lines(r);
                self.shift_lines(a, z, op == Op::Indent, times);
                self.begin_line_sol(a, want);
            }
            Op::Format | Op::FormatKeep => {
                let (a, z) = self.range_lines(r);
                self.format_lines(a, z, op == Op::FormatKeep);
            }
            Op::Comment => {
                let (a, z) = self.range_lines(r);
                self.comment_lines(a, z);
            }
            Op::Fold | Op::FoldDelete(_) => {
                let (a, z) = self.range_lines(r);
                // The cursor goes to where the lines start (Vim's `oap->start`).
                let col = self.op_start.take().filter(|p| p.line == a).map_or(0, |p| p.col);
                if let Op::FoldDelete(rec) = op {
                    self.fold_delete(a, z, rec);
                } else {
                    if self.folds_by_hand() {
                        let i = self.win_idx(self.win);
                        self.wins[i].opt.foldenable = true;
                    }
                    self.fold_create(a, z);
                }
                self.bufm().cursor = Pos::new(a, col);
            }
            Op::Lower | Op::Upper | Op::Toggle => {
                let b = self.bufm();
                let (s, e) = match r {
                    Range::Chars(s, e) => (s, e),
                    Range::Lines(a, z) => (b.line_start(a), b.line_end(z)),
                };
                let text = b.text.slice(s..e).to_string();
                let new: String = text.chars().map(|c| case_map(c, op)).collect();
                if new != text {
                    b.replace(s..e, &new);
                }
                match r {
                    Range::Chars(..) => b.cursor = b.idx_to_pos(s),
                    Range::Lines(a, _) => b.cursor.line = a,
                }
            }
        }
    }

    pub(crate) fn shift_lines(&mut self, a: usize, z: usize, right: bool, times: usize) {
        let sw = self.buf().opt.shiftwidth.max(1);
        let ts = self.buf().opt.tabstop.max(1);
        let et = self.buf().opt.expandtab;
        let b = self.bufm();
        for l in a..=z.min(b.last_line()) {
            if b.line_len(l) == 0 {
                continue;
            }
            let ws = b.leading_ws(l);
            let width = b.display_col(l, ws.chars().count(), ts);
            let new_w = if right { width + sw * times } else { width.saturating_sub(sw * times) };
            let new_ws = if et { " ".repeat(new_w) } else { "\t".repeat(new_w / ts) + &" ".repeat(new_w % ts) };
            if new_ws != ws {
                let s = b.line_start(l);
                b.replace(s..s + ws.chars().count(), &new_ws);
            }
        }
        b.cursor = Pos::new(a, b.first_non_blank(a));
    }

    fn put(&mut self, reg: Option<char>, after: bool, n: usize) {
        let name = reg.unwrap_or('"');
        let Some(r) = self.regs.get_text(name) else {
            // Vim makes the undo step before it looks in the register.
            self.bufm().touch();
            self.error(format!("E353: Nothing in register {name}"));
            return;
        };
        self.put_reg(r, after, n);
    }

    pub(crate) fn put_reg(&mut self, r: Reg, after: bool, n: usize) {
        if r.block.is_some() {
            return self.put_block(&r, after, n);
        }
        // Below or above a closed fold (#61).
        let fold = if r.linewise { self.closed_fold(self.buf().cursor.line) } else { None };
        let b = self.bufm();
        let cur = b.cursor;
        if r.linewise {
            let mut text = String::new();
            for _ in 0..n {
                text.push_str(&r.text);
                if !r.text.ends_with('\n') {
                    text.push('\n');
                }
            }
            let line = match fold {
                Some((s, e)) => if after { e + 1 } else { s },
                None => if after { cur.line + 1 } else { cur.line },
            };
            if line < b.line_count() {
                let i = b.line_start(line);
                b.insert(i, &text);
            } else {
                let i = b.text.len_chars();
                b.insert(i, &format!("\n{}", &text[..text.len() - 1]));
            }
            b.cursor = Pos::new(line, b.first_non_blank(line));
        } else {
            let text = r.text.repeat(n);
            let len = b.line_len(cur.line);
            let idx = b.pos_to_idx(cur) + usize::from(after && len > 0);
            b.insert(idx, &text);
            let nc = text.chars().count();
            b.cursor = if text.contains('\n') { b.idx_to_pos(idx) } else { b.idx_to_pos(idx + nc.saturating_sub(1)) };
        }
    }

    pub(crate) fn join_lines(&mut self, line: usize, count: usize, spaces: bool) {
        let b = self.bufm();
        let end = (line + count.max(2) - 1).min(b.last_line());
        if end == line {
            return;
        }
        for _ in line..end {
            let len = b.line_len(line);
            let nl = b.line_end(line);
            let total = b.text.len_chars();
            let mut k = nl + 1;
            if spaces {
                while k < total && matches!(b.text.char(k), ' ' | '\t') {
                    k += 1;
                }
            }
            let next_empty = k >= total || b.text.char(k) == '\n';
            let ends_space = len > 0 && matches!(b.text.char(nl - 1), ' ' | '\t');
            let sep = if !spaces || len == 0 || next_empty || ends_space || b.text.char(k) == ')' { "" } else { " " };
            b.replace(nl..k, sep);
            b.cursor = Pos::new(line, len);
        }
    }

    fn replace_char(&mut self, c: char, n: usize) {
        let b = self.bufm();
        let cur = b.cursor;
        if cur.col + n > b.line_len(cur.line) {
            self.beeped = true;
            return;
        }
        let idx = b.pos_to_idx(cur);
        if c == '\n' {
            b.replace(idx..idx + n, "\n");
            b.cursor = Pos::new(cur.line + 1, 0);
        } else {
            let s: String = std::iter::repeat_n(c, n).collect();
            b.replace(idx..idx + n, &s);
            b.cursor.col = cur.col + n - 1;
        }
    }

    fn toggle_case_char(&mut self, n: usize) {
        let b = self.bufm();
        let cur = b.cursor;
        let len = b.line_len(cur.line);
        if len == 0 {
            self.beeped = true;
            return;
        }
        let end = (cur.col + n).min(len);
        let s = b.pos_to_idx(cur);
        let e = s + (end - cur.col);
        let text = b.text.slice(s..e).to_string();
        let new: String = text.chars().map(|c| case_map(c, Op::Toggle)).collect();
        if new != text {
            b.replace(s..e, &new);
        } else {
            b.touch();
        }
        b.cursor.col = end;
    }

    fn increment(&mut self, delta: i64) {
        let b = self.bufm();
        let cur = b.cursor;
        let chars: Vec<char> = b.line_slice(cur.line).chars().collect();
        let len = chars.len();
        let mut i = cur.col;
        if i < len && chars[i].is_ascii_digit() {
            while i > 0 && chars[i - 1].is_ascii_digit() {
                i -= 1;
            }
        } else {
            while i < len && !chars[i].is_ascii_digit() {
                i += 1;
            }
        }
        if i >= len {
            // No number on the line fails; an empty line does not (Vim).
            self.beeped = len > 0;
            return;
        }
        let mut s = i;
        let mut e = i;
        while e < len && chars[e].is_ascii_digit() {
            e += 1;
        }
        if s > 0 && chars[s - 1] == '-' {
            s -= 1;
        }
        let Ok(num) = chars[s..e].iter().collect::<String>().parse::<i64>() else { return };
        let new = num.saturating_add(delta).to_string();
        let ls = b.line_start(cur.line);
        b.replace(ls + s..ls + e, &new);
        b.cursor.col = s + new.chars().count() - 1;
    }

    pub(crate) fn file_info(&mut self) {
        let b = self.buf();
        let n = b.line_count();
        let pct = (b.cursor.line + 1) * 100 / n;
        let m = if b.modified() { " [Modified]" } else { "" };
        let s = format!("\"{}\"{m} {n} line{} --{pct}%--", b.display_name(), if n == 1 { "" } else { "s" });
        self.info(s);
    }

    fn repeat(&mut self, count: Option<usize>) {
        let mut keys = self.dot.clone();
        // `.` inside what `.` replays (e.g. typed text that a failed command
        // left to Normal mode) would replay itself for ever.
        if keys.is_empty() || self.replaying {
            self.beeped = keys.is_empty();
            return;
        }
        if let Some(c) = count {
            let i = if keys.first() == Some(&Key::Char('"')) { 2 } else { 0 };
            let mut j = i;
            while matches!(keys.get(j), Some(Key::Char('0'..='9'))) {
                j += 1;
            }
            keys.splice(i..j, c.to_string().chars().map(Key::Char));
        }
        // What `.` repeats is the command after mappings: run it as it is.
        self.replaying = true;
        for k in keys {
            self.exec_key(k);
        }
        if matches!(self.mode, Mode::Insert | Mode::Replace) {
            self.exec_key(Key::Esc);
        }
        self.replaying = false;
    }

    // ---- scrolling --------------------------------------------------------

    fn scroll(&mut self, s: Scroll, count: Option<usize>) {
        self.materialize_want();
        let h = self.text_height.max(1);
        let so = self.set.scrolloff.min((h - 1) / 2);
        let ts = self.buf().opt.tabstop;
        self.want = Want::Keep;
        let closed = self.closed_folds();
        if !closed.is_empty() {
            return self.scroll_folded(s, count, &closed);
        }
        if self.set.wrap && s == Scroll::LineUp {
            // As below, but the last line in view comes from the screen rows.
            {
                let b = self.bufm();
                b.top = b.top.saturating_sub(count.unwrap_or(1));
                b.skip = 0;
            }
            let bottom = self.shown_lines().0;
            let b = self.bufm();
            let lim = if bottom == b.last_line() { bottom } else { bottom.saturating_sub(so) };
            if b.cursor.line > lim {
                b.cursor.line = lim.max(b.top);
            }
            let l = b.cursor.line;
            b.cursor.col = b.col_for_display(l, b.want_col, ts);
            return;
        }
        if self.set.wrap && matches!(s, Scroll::Center | Scroll::Top | Scroll::Bottom) {
            let tw = self.width.saturating_sub(self.gutter_width()).max(2);
            self.bufm().top = self.wrapped_top(s, h, tw, so);
            self.bufm().skip = 0;
            return;
        }
        let b = self.bufm();
        b.skip = 0;
        let last = b.last_line();
        let max_top = last.saturating_sub(h - 1);
        match s {
            Scroll::HalfDown => {
                if b.cursor.line == last {
                    return;
                }
                let d = count.unwrap_or(h / 2).max(1);
                b.top = (b.top + d).min(max_top.max(b.top));
                b.cursor.line = (b.cursor.line + d).min(last);
            }
            Scroll::HalfUp => {
                if b.cursor.line == 0 {
                    return;
                }
                let d = count.unwrap_or(h / 2).max(1);
                b.top = b.top.saturating_sub(d);
                b.cursor.line = b.cursor.line.saturating_sub(d);
            }
            Scroll::PageDown => {
                let d = h.saturating_sub(2).max(1) * count.unwrap_or(1);
                let old = b.top;
                b.top = (b.top + d).min(max_top.max(b.top));
                b.cursor.line = if b.top == old { last } else { b.cursor.line.max(b.top + so).min(last) };
            }
            Scroll::PageUp => {
                let d = h.saturating_sub(2).max(1) * count.unwrap_or(1);
                let old = b.top;
                b.top = b.top.saturating_sub(d);
                let bottom = b.top + h - 1;
                b.cursor.line = if b.top == old { 0 } else { b.cursor.line.min(bottom.saturating_sub(so)) };
            }
            Scroll::LineDown => {
                b.top = (b.top + count.unwrap_or(1)).min(last);
                if b.cursor.line < b.top + so {
                    b.cursor.line = (b.top + so).min(last);
                }
            }
            Scroll::LineUp => {
                b.top = b.top.saturating_sub(count.unwrap_or(1));
                let bottom = b.top + h - 1;
                if b.cursor.line + so > bottom {
                    b.cursor.line = bottom.saturating_sub(so);
                }
            }
            Scroll::Center => b.top = b.cursor.line.saturating_sub(h / 2),
            Scroll::Top => b.top = b.cursor.line.saturating_sub(so),
            Scroll::Bottom => b.top = (b.cursor.line + so + 1).saturating_sub(h),
        }
        let l = b.cursor.line;
        b.cursor.col = b.col_for_display(l, b.want_col, ts);
    }

    /// With 'wrap', the top line for `zz` / `zt` / `zb`: whole lines above
    /// the cursor line filling half the window, `scrolloff` rows, or the
    /// window less the cursor line and `scrolloff` rows.
    fn wrapped_top(&self, s: Scroll, h: usize, tw: usize, so: usize) -> usize {
        let b = self.buf();
        let rows = |l: usize| wrap::rows(b, l, tw, self.buf().opt.tabstop);
        let cl = b.cursor.line;
        let room = match s {
            Scroll::Center => h.saturating_sub(rows(cl)) / 2,
            Scroll::Top => so,
            _ => {
                let below: usize = (cl + 1..=b.last_line()).take(so).map(rows).sum::<usize>().min(so);
                h.saturating_sub(rows(cl) + below)
            }
        };
        let (mut top, mut above) = (cl, 0);
        while top > 0 && above + rows(top - 1) <= room {
            top -= 1;
            above += rows(top);
        }
        top
    }

    // ---- insert mode ------------------------------------------------------

    fn start_insert(&mut self, at: InsertAt, n: usize) {
        // `o` below a closed fold, `O` above it (#61).
        if matches!(at, InsertAt::Below | InsertAt::Above) {
            if let Some((s, e)) = self.closed_fold(self.buf().cursor.line) {
                self.bufm().cursor.line = if at == InsertAt::Below { e } else { s };
            }
        }
        let unit = self.indent_unit();
        let smart = self.buf().opt.smartindent;
        let ai = self.buf().opt.autoindent;
        let b = self.bufm();
        let py = b.lang.is_some_and(|l| l.name == "python");
        let line = b.cursor.line;
        let len = b.line_len(line);
        let mut prefix = None;
        match at {
            InsertAt::Before => {}
            InsertAt::After => {
                if len > 0 {
                    b.cursor.col = (b.cursor.col + 1).min(len);
                }
            }
            InsertAt::LineStart => b.cursor.col = b.first_non_blank(line),
            InsertAt::LineEnd => b.cursor.col = len,
            InsertAt::Col0 => b.cursor.col = 0,
            InsertAt::Below | InsertAt::Above => {
                prefix = Some(Key::Enter);
                let base = if ai { b.leading_ws(line) } else { String::new() };
                if at == InsertAt::Below {
                    let mut ind = base;
                    if smart && opens_block(&b.line_string(line), py) {
                        ind.push_str(&unit);
                    }
                    let i = b.line_end(line);
                    b.insert(i, &format!("\n{ind}"));
                    b.cursor = Pos::new(line + 1, ind.chars().count());
                } else {
                    let i = b.line_start(line);
                    b.insert(i, &format!("{base}\n"));
                    b.cursor = Pos::new(line, base.chars().count());
                }
            }
        }
        self.begin_insert_mode(n, prefix);
    }

    /// Insert mode at the cursor (`I` / `A` / `c` on a block).
    pub(crate) fn start_insert_here(&mut self) {
        self.begin_insert_mode(1, None);
    }

    fn begin_insert_mode(&mut self, n: usize, prefix: Option<Key>) {
        self.mode = Mode::Insert;
        self.insert_count = n;
        self.insert_keys.clear();
        self.insert_prefix = prefix;
        self.replace_backup.clear();
        self.typed_space = false;
        self.ai_line = if prefix.is_some() { Some(self.buf().cursor.line) } else { None };
        // Insert mode opens the fold it is in (Vim's `edit`).
        self.fold_open_cursor();
    }

    fn insert_key(&mut self, key: Key) {
        if matches!(key, Key::Esc | Key::Ctrl('c')) {
            if self.insert_ctrl_r {
                self.insert_ctrl_r = false;
                return;
            }
            self.finish_insert();
            return;
        }
        self.record(key);
        self.insert_key_raw(key);
        // And again after every key (a marker typed makes a fold there).
        if matches!(self.mode, Mode::Insert | Mode::Replace) {
            self.fold_open_cursor();
        }
    }

    fn record(&mut self, key: Key) {
        if let Some(r) = &mut self.dot_rec {
            r.push(key);
        }
        self.insert_keys.push(key);
    }

    fn insert_key_raw(&mut self, key: Key) {
        if self.insert_ctrl_r {
            self.insert_ctrl_r = false;
            if let Key::Char(c) = key {
                if let Some(r) = self.regs.get_text(c) {
                    self.insert_text(&r.text);
                }
            }
            return;
        }
        let ts = self.buf().opt.tabstop;
        match key {
            Key::Char(c) => self.type_char(c),
            Key::Enter | Key::Ctrl('j') | Key::Ctrl('m') => self.insert_newline(),
            Key::Tab | Key::Ctrl('i') => self.insert_tab(),
            Key::Backspace | Key::Ctrl('h') => self.insert_backspace(),
            Key::Delete => {
                let b = self.bufm();
                let idx = b.pos_to_idx(b.cursor);
                if idx < b.text.len_chars() {
                    b.remove(idx..idx + 1);
                }
            }
            Key::Ctrl('w') => {
                let b = self.bufm();
                if b.cursor.col == 0 {
                    self.insert_backspace();
                    return;
                }
                let idx = b.pos_to_idx(b.cursor);
                let ls = b.line_start(b.cursor.line);
                let mut i = idx;
                while i > ls && matches!(b.text.char(i - 1), ' ' | '\t') {
                    i -= 1;
                }
                if i > ls {
                    let cl = class(b.text.char(i - 1), false);
                    while i > ls && class(b.text.char(i - 1), false) == cl && cl != Class::Space {
                        i -= 1;
                    }
                }
                b.remove(i..idx);
                b.cursor = b.idx_to_pos(i);
            }
            Key::Ctrl('u') => {
                let b = self.bufm();
                let l = b.cursor.line;
                let fnb = b.first_non_blank(l);
                let to = if b.cursor.col > fnb { fnb } else { 0 };
                let ls = b.line_start(l);
                b.remove(ls + to..ls + b.cursor.col);
                b.cursor.col = to;
            }
            Key::Ctrl('t') | Key::Ctrl('d') => {
                let l = self.buf().cursor.line;
                let before = self.buf().line_len(l);
                let col = self.buf().cursor.col;
                self.shift_lines(l, l, key == Key::Ctrl('t'), 1);
                let b = self.bufm();
                let after = b.line_len(l);
                b.cursor.col = (col + after).saturating_sub(before);
            }
            Key::Ctrl('r') => self.insert_ctrl_r = true,
            Key::Left => {
                let b = self.bufm();
                b.cursor.col = b.cursor.col.saturating_sub(1);
            }
            Key::Right => {
                let b = self.bufm();
                if b.cursor.col < b.line_len(b.cursor.line) {
                    b.cursor.col += 1;
                }
            }
            Key::Up | Key::Down => {
                let b = self.bufm();
                let l = b.cursor.line;
                let nl = if key == Key::Up { l.saturating_sub(1) } else { (l + 1).min(b.last_line()) };
                let d = b.display_col(l, b.cursor.col, ts);
                b.cursor = Pos::new(nl, b.col_for_display(nl, d, ts));
            }
            Key::Home => self.bufm().cursor.col = 0,
            Key::End => {
                let b = self.bufm();
                b.cursor.col = b.line_len(b.cursor.line);
            }
            _ => {}
        }
    }

    fn insert_text(&mut self, s: &str) {
        let b = self.bufm();
        let idx = b.pos_to_idx(b.cursor);
        b.insert(idx, s);
        b.cursor = b.idx_to_pos(idx + s.chars().count());
    }

    fn type_char(&mut self, c: char) {
        self.typed_space |= c == ' ';
        if c == '\n' {
            self.insert_text("\n");
            return;
        }
        if self.mode == Mode::Replace {
            let b = self.bufm();
            let idx = b.pos_to_idx(b.cursor);
            if b.cursor.col < b.line_len(b.cursor.line) {
                let old = b.text.char(idx);
                b.replace(idx..idx + 1, c.encode_utf8(&mut [0; 4]));
                self.replace_backup.push(Some(old));
            } else {
                b.insert(idx, c.encode_utf8(&mut [0; 4]));
                self.replace_backup.push(None);
            }
            self.bufm().cursor.col += 1;
            return;
        }
        if self.buf().opt.smartindent && matches!(c, '}' | ']' | ')') {
            // Dedent a closing bracket typed on an indentation-only line.
            let unit = self.indent_unit();
            let b = self.bufm();
            let l = b.cursor.line;
            let before: String = b.line_slice(l).chars().take(b.cursor.col).collect();
            if !before.is_empty() && before.chars().all(|x| x == ' ' || x == '\t') {
                let cut = if before.ends_with(&unit) { unit.chars().count() } else { 1 };
                let ls = b.line_start(l);
                let col = b.cursor.col;
                b.remove(ls + col - cut..ls + col);
                b.cursor.col -= cut;
            }
        }
        self.insert_text(c.encode_utf8(&mut [0; 4]));
    }

    fn insert_newline(&mut self) {
        let unit = self.indent_unit();
        let ai = self.buf().opt.autoindent;
        let smart = self.buf().opt.smartindent;
        let b = self.bufm();
        let py = b.lang.is_some_and(|l| l.name == "python");
        let cur = b.cursor;
        let chars: Vec<char> = b.line_slice(cur.line).chars().collect();
        let before: String = chars[..cur.col.min(chars.len())].iter().collect();
        let mut indent: String = if ai { before.chars().take_while(|c| *c == ' ' || *c == '\t').collect() } else { String::new() };
        if smart && opens_block(&before, py) {
            indent.push_str(&unit);
        }
        let ls = b.line_start(cur.line);
        let idx = if ai && !chars.is_empty() && chars.iter().all(|c| *c == ' ' || *c == '\t') {
            b.remove(ls..ls + chars.len());
            ls
        } else {
            b.pos_to_idx(cur)
        };
        b.breaking = true;
        b.insert(idx, &format!("\n{indent}"));
        b.breaking = false;
        b.cursor = Pos::new(cur.line + 1, indent.chars().count());
        self.ai_line = Some(cur.line + 1);
    }

    /// The cursor is in the indent: only blanks before it.
    fn in_indent(&self) -> bool {
        let b = self.buf();
        b.line_slice(b.cursor.line).chars().take(b.cursor.col).all(|c| c == ' ' || c == '\t')
    }

    /// `<Tab>` in Insert mode, as Vim's `ins_tab`: to the next stop of
    /// 'shiftwidth' in the indent ('smarttab'), else of 'softtabstop', else
    /// of 'tabstop'; spaces with 'expandtab', else as many tabs as fit.
    fn insert_tab(&mut self) {
        let (ts, sw, sts, et) = (self.buf().opt.tabstop.max(1), self.buf().opt.shiftwidth.max(1), self.buf().opt.softtabstop, self.buf().opt.expandtab);
        let ind = self.set.smarttab && self.in_indent();
        if !et && !(ind && ts != sw) && sts == 0 {
            self.insert_text("\t");
            return;
        }
        let unit = if ind { sw } else if sts != 0 { sts } else { ts };
        let b = self.buf();
        let d = b.display_col(b.cursor.line, b.cursor.col, ts);
        self.insert_text(&" ".repeat(unit - d % unit));
        if et {
            return;
        }
        // The blanks before the cursor become tabs as far as they go.
        let b = self.bufm();
        let cur = b.cursor;
        let line: Vec<char> = b.line_slice(cur.line).chars().take(cur.col).collect();
        let start = line.iter().rposition(|c| *c != ' ' && *c != '\t').map_or(0, |i| i + 1);
        let (mut v, want) = (b.display_col(cur.line, start, ts), b.display_col(cur.line, cur.col, ts));
        let mut blanks = String::new();
        while (v / ts + 1) * ts <= want {
            blanks.push('\t');
            v = (v / ts + 1) * ts;
        }
        blanks.push_str(&" ".repeat(want - v));
        if !line[start..].iter().copied().eq(blanks.chars()) {
            let ls = b.line_start(cur.line);
            b.replace(ls + start..ls + cur.col, &blanks);
            b.cursor.col = start + blanks.chars().count();
        }
    }

    fn insert_backspace(&mut self) {
        let (ts, sw, sts) = (self.buf().opt.tabstop.max(1), self.buf().opt.shiftwidth.max(1), self.buf().opt.softtabstop);
        let ind = self.set.smarttab && self.in_indent();
        let typed_space = self.typed_space;
        let replace = self.mode == Mode::Replace;
        let b = &mut self.bufs[self.cur];
        let cur = b.cursor;
        if replace {
            if cur.col > 0 {
                b.cursor.col -= 1;
                let idx = b.pos_to_idx(b.cursor);
                match self.replace_backup.pop() {
                    Some(Some(c)) => b.replace(idx..idx + 1, c.encode_utf8(&mut [0; 4])),
                    Some(None) => b.remove(idx..idx + 1),
                    None => {}
                }
            }
            return;
        }
        if cur.col > 0 {
            let idx = b.pos_to_idx(cur);
            let prev = b.text.char(idx - 1);
            // As Vim's `ins_bs`: over blanks, back to the stop before, in
            // units of 'shiftwidth' in the indent ('smarttab') and of
            // 'softtabstop' elsewhere, but not over a space just typed.
            if ind || (sts != 0 && (prev == '\t' || (prev == ' ' && !typed_space))) {
                self.typed_space = false;
                let unit = if ind { sw } else { sts };
                let mut vcol = b.display_col(cur.line, cur.col, ts);
                let want = (vcol - 1) / unit * unit;
                while vcol > want && b.cursor.col > 0 {
                    let i = b.pos_to_idx(b.cursor);
                    if !matches!(b.text.char(i - 1), ' ' | '\t') {
                        break;
                    }
                    b.remove(i - 1..i);
                    b.cursor.col -= 1;
                    vcol = b.display_col(b.cursor.line, b.cursor.col, ts);
                }
                // A tab reached back too far: fill up to the stop.
                if vcol < want {
                    let i = b.pos_to_idx(b.cursor);
                    b.insert(i, &" ".repeat(want - vcol));
                    b.cursor.col += want - vcol;
                }
            } else {
                b.remove(idx - 1..idx);
                b.cursor.col -= 1;
            }
        } else if cur.line > 0 {
            let plen = b.line_len(cur.line - 1);
            let idx = b.pos_to_idx(cur);
            b.remove(idx - 1..idx);
            b.cursor = Pos::new(cur.line - 1, plen);
        }
    }

    pub(crate) fn finish_insert(&mut self) {
        self.insert_ctrl_r = false;
        let block_home = self.finish_block_insert();
        if self.insert_count > 1 {
            let keys = std::mem::take(&mut self.insert_keys);
            for _ in 1..self.insert_count {
                if let Some(p) = self.insert_prefix {
                    self.insert_key_raw(p);
                }
                for &k in &keys {
                    self.insert_key_raw(k);
                }
            }
        }
        self.insert_count = 1;
        let ai = self.buf().opt.autoindent;
        let ai_line = self.ai_line.take();
        let b = self.bufm();
        let l = b.cursor.line;
        // Drop indentation left behind on a line where nothing was typed.
        if ai && ai_line == Some(l) && b.line_len(l) > 0 && b.line_slice(l).chars().all(|c| c == ' ' || c == '\t') && b.cursor.col == b.line_len(l) {
            let (s, e) = (b.line_start(l), b.line_end(l));
            b.remove(s..e);
            b.cursor.col = 0;
        }
        if b.cursor.col > 0 {
            b.cursor.col -= 1;
        }
        if let Some(p) = block_home {
            // After `I`, `A` or `c` on a block: its top left (Vim).
            b.cursor = p;
        }
        self.mode = Mode::Normal;
        if let Some((bid, snap)) = self.undo_snap.take() {
            self.commit_undo(bid, snap);
        }
        if let Some(mut rec) = self.dot_rec.take() {
            rec.push(Key::Esc);
            self.dot = rec;
        }
    }

    /// Apply a change coming from outside the key pipeline (RPC) as one undo
    /// step. While the user is mid-insert it joins their insert's undo group.
    pub fn external_edit(&mut self, f: impl FnOnce(&mut Buffer)) {
        self.external_edit_in(self.cur, f);
    }

    /// An edit from outside to buffer `i`, which need not be the current
    /// one: one undo step of that buffer. Windows that show it keep their
    /// place in the text (`Buffer::changes`).
    pub fn external_edit_in(&mut self, i: usize, f: impl FnOnce(&mut Buffer)) {
        self.outside(i, |ed| {
            let bid = ed.bufs[i].id;
            let snap = ed.bufs[i].snapshot();
            f(&mut ed.bufs[i]);
            ed.commit_undo(bid, snap);
        });
    }

    /// Undo (or redo) one step of buffer `i` from outside (RPC, #157), as
    /// `u` (`Ctrl-R`) would: the newest change goes first, whoever made it.
    /// Whether there was a step to take.
    pub fn undo_in(&mut self, i: usize, step: Step) -> bool {
        self.outside(i, |ed| if i == ed.cur { ed.undo_do(step) } else { ed.bufs[i].undo_step(step) })
    }

    /// What `f` does to buffer `i` from outside the key pipeline. Someone
    /// typing into this buffer has an undo step open: close it first, so
    /// that what comes from outside is a step of its own (else one `u`
    /// would take back both what they typed and this edit). What they type
    /// after it is a new step.
    fn outside<R>(&mut self, i: usize, f: impl FnOnce(&mut Editor) -> R) -> R {
        let current = i == self.cur;
        let bid = self.bufs[i].id;
        let typing = matches!(self.mode, Mode::Insert | Mode::Replace) && self.undo_snap.as_ref().is_some_and(|(b, _)| *b == bid);
        if typing {
            if let Some((b, s)) = self.undo_snap.take() {
                self.commit_undo(b, s);
            }
        }
        let r = f(self);
        if typing {
            self.undo_snap = Some((bid, self.bufs[i].snapshot()));
        }
        if current {
            self.clamp_cursor();
        } else {
            // Where its cursor is when it is next shown.
            let b = &mut self.bufs[i];
            let line = b.cursor.line.min(b.last_line());
            b.cursor = Pos::new(line, b.cursor.col.min(b.line_len(line).saturating_sub(1)));
        }
        self.sync_other_views();
        if current {
            self.scroll_to_cursor();
        }
        r
    }

    /// Bracketed paste from the terminal (or RPC): inserted literally.
    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        match self.mode {
            Mode::Insert | Mode::Replace => {
                for c in text.chars() {
                    self.record(Key::Char(c));
                }
                self.insert_text(&text);
            }
            Mode::Command => {
                self.cmdline.push_str(&text.replace('\n', " "));
                self.update_incsearch();
            }
            _ => {
                if matches!(self.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock) {
                    self.exit_visual();
                }
                let snap = self.buf().snapshot();
                let bid = self.buf().id;
                self.insert_text(&text);
                self.commit_undo(bid, snap);
            }
        }
        self.finish_key();
    }

    // ---- visual mode ------------------------------------------------------

    fn enter_visual(&mut self, m: Mode) {
        self.mode = m;
        self.vanchor = self.buf().cursor;
        // Like Vim, starting Visual mode keeps the desired column (`$` then
        // `CTRL-V` still runs to the line ends).
        self.want = Want::Keep;
    }

    /// The Visual anchor, kept in the buffer: lines may have gone while in
    /// Visual mode (a failed `.`, an RPC edit).
    pub(crate) fn vanchor_in_buffer(&self) -> Pos {
        let b = self.buf();
        let l = self.vanchor.line.min(b.last_line());
        Pos::new(l, self.vanchor.col.min(b.line_len(l)))
    }

    pub fn visual_bounds(&self) -> (Pos, Pos) {
        let c = self.buf().cursor;
        let a = self.vanchor_in_buffer();
        if a <= c {
            (a, c)
        } else {
            (c, a)
        }
    }

    pub(crate) fn exit_visual(&mut self) {
        let (s, e) = self.visual_bounds();
        let mode = self.mode;
        let cur = self.buf().cursor;
        let dollar = self.buf().want(self.buf().opt.tabstop) == usize::MAX;
        let b = self.bufm();
        b.marks.insert('<', s);
        b.marks.insert('>', e);
        self.last_visual = Some((mode, self.vanchor, cur, dollar));
        self.mode = Mode::Normal;
    }

    pub(crate) fn visual_range(&self, force_line: bool) -> Range {
        let (s, e) = self.visual_bounds();
        let b = self.buf();
        if self.mode == Mode::VisualLine || force_line {
            // Closed folds are taken whole (#61).
            let w = &self.wins[self.win_idx(self.win)];
            let fold = |l: usize| if w.folds.list.is_empty() { None } else { w.folds.closed_at(&w.opt, l) };
            return Range::Lines(fold(s.line).map_or(s.line, |f| f.0), fold(e.line).map_or(e.line, |f| f.1));
        }
        let si = b.pos_to_idx(s);
        // An end on the line break (`v$`) includes it.
        let ei = b.pos_to_idx(e);
        let ei = if e.col < b.line_len(e.line) || e.line < b.last_line() { ei + 1 } else { ei };
        Range::Chars(si, ei.min(b.text.len_chars()))
    }

    fn visual_key(&mut self, key: Key) {
        #[cfg(feature = "image")]
        if crate::builtin::image::visual_key(self, key) {
            return;
        }
        #[cfg(feature = "ghostty")]
        if crate::builtin::ghostty::key(self, key) {
            return;
        }
        #[cfg(feature = "claude")]
        if crate::builtin::claude::key(self, key) {
            return;
        }
        #[cfg(feature = "lsp")]
        if crate::builtin::lsp::key(self, key) {
            return;
        }
        self.pending.push(key);
        // As in `normal_key`: no command, no change to the desired column.
        let cmd = match parse_visual(&self.pending) {
            Parsed::Incomplete => {
                self.want = Want::Keep;
                return;
            }
            Parsed::Invalid => {
                self.want = Want::Keep;
                self.pending.clear();
                self.beeped = true;
                return;
            }
            Parsed::Done(c) => c,
        };
        let keys = std::mem::take(&mut self.pending);
        let n = cmd.count.unwrap_or(1).max(1);
        let mut snap = self.buf().snapshot();
        let v = snap.version;
        // Vim saves the undo state with the cursor at the start of the
        // operated text, where `u` brings it back. With `V` that keeps the
        // cursor's column when the cursor is on the first line and the
        // anchor below it, and is column 0 otherwise (Neovim).
        if matches!(cmd.act, VAct::Op(op, _) if op.changes()) || matches!(cmd.act, VAct::ReplaceChar(_) | VAct::Join(_) | VAct::Put(_)) {
            let (s, _) = self.visual_bounds();
            match self.mode {
                Mode::Visual => snap.cursor = s,
                Mode::VisualLine if self.buf().cursor.line >= self.vanchor.line => snap.cursor = Pos::new(s.line, 0),
                _ => {}
            }
        }
        let bid = self.buf().id;
        // Changes are repeated by `.` on as much text as now (`:h visual-repeat`).
        let repeatable = match cmd.act {
            VAct::Op(op, _) => op.changes(),
            VAct::ReplaceChar(_) | VAct::Join(_) => true,
            VAct::BlockInsert(_) => self.mode == Mode::VisualBlock,
            _ => false,
        };
        if repeatable && !self.replaying {
            let mut rec = self.visual_dot_keys();
            rec.extend(keys);
            self.dot_rec = Some(rec);
        }
        match cmd.act {
            VAct::Move(m) => self.do_move(m, cmd.count),
            VAct::Object(o, around) => {
                if let Some(r) = self.textobj(o, around, n, false) {
                    match r {
                        Range::Chars(s, e) => {
                            let b = self.buf();
                            // `aw` from an empty line can end on a later empty line.
                            let on_empty = matches!(o, TextObj::Word(_)) && e > s && b.text.char(e - 1) == '\n'
                                && b.text.get_char(e).is_none_or(|c| c == '\n');
                            let (a, c) = (b.idx_to_pos(s), b.idx_to_pos(if on_empty { e } else { e.saturating_sub(1).max(s) }));
                            self.vanchor = a;
                            self.bufm().cursor = c;
                        }
                        // `i{` over whole lines stays characterwise (Neovim),
                        // from the start of line `a` to the line break of `z`.
                        Range::Lines(a, z) if matches!(o, TextObj::Bracket(..)) => {
                            self.mode = Mode::Visual;
                            self.vanchor = Pos::new(a, 0);
                            let b = self.bufm();
                            b.cursor = Pos::new(z, b.line_len(z));
                        }
                        Range::Lines(a, z) => {
                            self.mode = Mode::VisualLine;
                            self.vanchor = Pos::new(a, 0);
                            self.bufm().cursor = Pos::new(z, 0);
                        }
                    }
                } else {
                    // Not for `iw` on an empty line (see the operators).
                    self.beeped = !matches!(o, TextObj::Word(_));
                }
            }
            VAct::Reselect => {
                // Swap the current area with the previous one (Vim).
                if let Some((m, a, c, dollar)) = self.last_visual {
                    let cur = self.buf().cursor;
                    let dollar_now = self.buf().want(self.buf().opt.tabstop) == usize::MAX;
                    self.last_visual = Some((self.mode, self.vanchor, cur, dollar_now));
                    let b = self.bufm();
                    let fit = |p: Pos| {
                        let l = p.line.min(b.last_line());
                        Pos::new(l, p.col.min(b.line_len(l)))
                    };
                    let (a, c) = (fit(a), fit(c));
                    b.cursor = c;
                    if dollar {
                        b.want_col = usize::MAX;
                        b.want_dirty = false;
                    }
                    self.want = if dollar { Want::Keep } else { Want::Update };
                    self.mode = m;
                    self.vanchor = a;
                }
            }
            VAct::SwapCorner if self.mode == Mode::VisualBlock => self.block_swap_corner(),
            VAct::Swap | VAct::SwapCorner => {
                let c = self.buf().cursor;
                self.bufm().cursor = self.vanchor_in_buffer();
                self.vanchor = c;
            }
            VAct::BlockInsert(append) => {
                if self.mode == Mode::VisualBlock {
                    self.block_insert(append);
                }
            }
            VAct::Mode(m) => {
                let target = match m {
                    VMode::Char => Mode::Visual,
                    VMode::Line => Mode::VisualLine,
                    VMode::Block => Mode::VisualBlock,
                };
                if self.mode == target {
                    self.exit_visual();
                } else {
                    self.mode = target;
                }
            }
            VAct::Exit => self.exit_visual(),
            // `gq` / `gw` format the block's lines (Vim); `gc` is by lines too.
            // Where 'foldmethod' makes the folds, Visual mode stays.
            VAct::Op(op @ (Op::Fold | Op::FoldDelete(_)), _) if !self.folds_by_hand() => {
                self.error(if op == Op::Fold { "E350: Cannot create fold with current 'foldmethod'" } else { "E351: Cannot delete fold with current 'foldmethod'" });
            }
            VAct::Op(op, force) if self.mode == Mode::VisualBlock && force != VForce::Line && !matches!(op, Op::Format | Op::FormatKeep | Op::Comment | Op::Fold | Op::FoldDelete(_)) => {
                self.block_op(op, force, cmd.reg, n)
            }
            VAct::Op(op, force) => {
                let r = self.visual_range(force != VForce::No);
                let (s, _) = self.visual_bounds();
                // (For `gc`: the start of a characterwise selection, the
                // start of the line otherwise, as Neovim's `g@` has it.)
                self.op_start.set((self.mode == Mode::Visual).then_some(s));
                self.exit_visual();
                self.bufm().cursor = s;
                self.apply_op(op, r, cmd.reg, n);
            }
            VAct::ReplaceChar(c) if self.mode == Mode::VisualBlock => self.block_replace(c),
            VAct::ReplaceChar(c) => {
                let r = self.visual_range(false);
                self.exit_visual();
                let b = self.bufm();
                let (s, e) = match r {
                    Range::Chars(s, e) => (s, e),
                    Range::Lines(a, z) => (b.line_start(a), b.line_end(z)),
                };
                let new: String = b.text.slice(s..e).chars().map(|x| if x == '\n' { x } else { c }).collect();
                b.replace(s..e, &new);
                b.cursor = b.idx_to_pos(s);
            }
            VAct::Join(sp) => {
                let (s, e) = self.visual_bounds();
                self.exit_visual();
                self.join_lines(s.line, (e.line - s.line + 1).max(2), sp);
            }
            VAct::Put(keep_regs) => {
                let name = cmd.reg.unwrap_or('"');
                match self.regs.get_text(name) {
                    None => {
                        // Neovim still deletes the selection, into the registers
                        // like `d` (`P` into none), before it finds nothing to put.
                        // `.` then repeats that delete.
                        let reg = keep_regs.then_some('_');
                        if !self.replaying {
                            let mut rec = self.visual_dot_keys();
                            rec.extend(Key::parse_seq(if keep_regs { "\"_d" } else { "d" }));
                            self.dot = rec;
                        }
                        if self.mode == Mode::VisualBlock {
                            self.block_op(Op::Delete, VForce::No, reg, 1);
                        } else {
                            let r = self.visual_range(false);
                            let (s, _) = self.visual_bounds();
                            self.exit_visual();
                            self.bufm().cursor = s;
                            self.apply_op(Op::Delete, r, reg, 1);
                        }
                        self.error(format!("E353: Nothing in register {name}"));
                    }
                    Some(rg) if self.mode == Mode::VisualBlock => {
                        // Delete the block, then put the register where it was.
                        let blk = self.block();
                        let old = self.block_reg(&blk);
                        self.block_op(Op::Delete, VForce::No, Some('_'), 1);
                        self.put_reg(rg, false, n);
                        if !keep_regs {
                            self.regs.delete(None, old);
                        }
                    }
                    Some(rg) => {
                        let r = self.visual_range(false);
                        let old = self.range_reg(r);
                        self.exit_visual();
                        let b = self.bufm();
                        match r {
                            Range::Lines(a, z) => {
                                let text = rg.text.strip_suffix('\n').unwrap_or(&rg.text);
                                let (s, e) = (b.line_start(a), b.line_end(z));
                                b.replace(s..e, text);
                                b.cursor = Pos::new(a, b.first_non_blank(a));
                            }
                            Range::Chars(s, e) => {
                                let text = if rg.linewise { format!("\n{}\n", rg.text.trim_end_matches('\n')) } else { rg.text.clone() };
                                b.replace(s..e, &text);
                                // Like `p`: on the last char of the put text, or on
                                // the first put line when it was linewise.
                                b.cursor = if rg.linewise {
                                    let l = b.idx_to_pos(s).line + 1;
                                    Pos::new(l, b.first_non_blank(l))
                                } else {
                                    b.idx_to_pos(s + text.chars().count().saturating_sub(1))
                                };
                            }
                        }
                        // Vim 9 / Neovim: `P` leaves the registers alone.
                        if !keep_regs {
                            self.regs.delete(None, old);
                        }
                    }
                }
            }
            VAct::CmdLine => {
                self.exit_visual();
                self.enter_cmdline(CmdKind::Ex, "'<,'>".to_string());
            }
            VAct::Scroll(s) => self.scroll(s, cmd.count),
            VAct::Fold(c @ ('o' | 'O' | 'c' | 'C')) => self.fold_visual(c),
            VAct::Fold(c) => self.fold_cmd(c, cmd.count),
        }
        // As in Normal mode, an operator that changed nothing is an undo step.
        if matches!(cmd.act, VAct::Op(op, _) if op.changes()) && !self.beeped {
            self.touch_undo(v);
        }
        if matches!(self.mode, Mode::Insert | Mode::Replace) {
            self.undo_snap = Some((bid, snap));
        } else {
            self.commit_undo(bid, snap);
            if repeatable {
                if let Some(rec) = self.dot_rec.take() {
                    self.dot = rec;
                }
            }
        }
    }

    /// Keys that select, from the cursor, as much text as the current Visual
    /// area: the same number of lines; within one line the same number of
    /// characters; over several lines the same column in the last line.
    fn visual_dot_keys(&self) -> Vec<Key> {
        if self.mode == Mode::VisualBlock {
            return Key::parse_seq(&Self::block_dot_keys(&self.block()));
        }
        let (s, e) = self.visual_bounds();
        let n = |k: usize, key: char| -> String { if k == 0 { String::new() } else { format!("{k}{key}") } };
        let keys = if self.mode == Mode::VisualLine {
            format!("V{}", n(e.line - s.line, 'j'))
        } else if s.line == e.line {
            format!("v{}", n(e.col - s.col, 'l'))
        } else {
            format!("v{}0{}", n(e.line - s.line, 'j'), n(e.col, 'l'))
        };
        Key::parse_seq(&keys)
    }

    // ---- command line -----------------------------------------------------

    pub fn enter_cmdline(&mut self, kind: CmdKind, init: String) {
        self.mode = Mode::Command;
        self.cmd_kind = kind;
        self.cmdline = init;
        self.hist_pos = None;
        self.msg = None;
        if let CmdKind::Search(_) = kind {
            let b = self.buf();
            self.search_origin = Some((b.cursor, b.top, b.left));
        }
    }

    fn cmdline_key(&mut self, key: Key) {
        self.want = Want::Keep;
        #[cfg(feature = "gaslight")]
        if self.cmd_kind == CmdKind::Prompt && crate::builtin::gaslight::prompt_key(self, key) {
            return;
        }
        #[cfg(feature = "explorer")]
        if self.cmd_kind == CmdKind::Prompt && self.explorer_prompt_key(key) {
            return;
        }
        if let Some(r) = &mut self.dot_rec {
            r.push(key);
        }
        if self.cmd_ctrl_r {
            self.cmd_ctrl_r = false;
            if let Key::Char(c) = key {
                if let Some(r) = self.regs.get(c) {
                    self.cmdline.push_str(r.text.lines().next().unwrap_or(""));
                }
            }
            self.update_incsearch();
            return;
        }
        match key {
            Key::Esc | Key::Ctrl('c') => {
                self.cancel_cmdline();
                return;
            }
            Key::Enter | Key::Ctrl('m') | Key::Ctrl('j') => {
                self.want = Want::Update;
                self.submit_cmdline();
                return;
            }
            Key::Backspace | Key::Ctrl('h') => {
                if self.cmdline.pop().is_none() {
                    self.cancel_cmdline();
                    return;
                }
            }
            Key::Ctrl('u') => self.cmdline.clear(),
            Key::Ctrl('w') => {
                let t = self.cmdline.trim_end().to_string();
                let keep = t.rfind(|c: char| !is_keyword_char(c)).map_or(0, |i| i + t[i..].chars().next().unwrap().len_utf8());
                let keep = if keep == t.len() { t.len() - t.chars().last().map_or(0, |c| c.len_utf8()) } else { keep };
                self.cmdline.truncate(keep);
            }
            Key::Up | Key::Down => self.history_nav(key == Key::Up),
            Key::Tab => {
                if self.cmd_kind == CmdKind::Ex {
                    self.complete_cmdline();
                }
            }
            Key::Ctrl('r') => self.cmd_ctrl_r = true,
            Key::Char(c) => self.cmdline.push(c),
            _ => {}
        }
        self.update_incsearch();
    }

    fn cancel_cmdline(&mut self) {
        if let Some((p, top, left)) = self.search_origin.take() {
            let b = self.bufm();
            b.cursor = p;
            b.top = top;
            b.left = left;
        }
        self.inc_match = None;
        self.cmdline.clear();
        self.mode = Mode::Normal;
        #[cfg(feature = "explorer")]
        self.explorer_cancel();
        #[cfg(feature = "lsp")]
        crate::builtin::lsp::cancel(self);
        match self.search_pending.take() {
            Some(SearchPending::Op { .. }) => {
                self.dot_rec = None;
                self.undo_snap = None;
            }
            Some(SearchPending::Visual(m)) => self.mode = m,
            None => {}
        }
    }

    fn submit_cmdline(&mut self) {
        let text = std::mem::take(&mut self.cmdline);
        self.mode = Mode::Normal;
        self.inc_match = None;
        let hist = match self.cmd_kind {
            CmdKind::Ex => &mut self.cmd_hist,
            CmdKind::Search(_) => &mut self.search_hist,
            CmdKind::Prompt => {
                #[cfg(feature = "lsp")]
                if crate::builtin::lsp::answered(self, &text) {
                    return;
                }
                #[cfg(feature = "explorer")]
                self.explorer_answer(&text);
                return;
            }
        };
        if !text.is_empty() {
            hist.retain(|h| *h != text);
            hist.push(text.clone());
        }
        match self.cmd_kind {
            CmdKind::Ex => {
                self.regs.set_special(':', text.clone());
                self.run_ex(&text);
            }
            CmdKind::Search(fwd) => self.do_search(&text, fwd),
            CmdKind::Prompt => {}
        }
    }

    /// Run an Ex command as one undoable step.
    pub fn run_ex(&mut self, text: &str) {
        let snap = self.buf().snapshot();
        let bid = self.buf().id;
        self.undo_managed = false;
        if let Err(e) = self.exec_ex(text) {
            // Writing over a file changed outside: asked as in Vim.
            #[cfg(feature = "gaslight")]
            let asked = e == crate::builtin::gaslight::CHANGED && crate::builtin::gaslight::ask(self, text);
            #[cfg(not(feature = "gaslight"))]
            let asked = false;
            if !asked {
                self.error(e);
            }
        }
        if !self.undo_managed && !matches!(self.mode, Mode::Insert | Mode::Replace) {
            self.commit_undo(bid, snap);
        }
        self.undo_managed = false;
        #[cfg(feature = "image")]
        crate::builtin::image::guard(self);
        #[cfg(feature = "help")]
        crate::builtin::help::guard(self);
        // An Ex command from the RPC (a cell's `:tabnew`, #103) goes to
        // another tab page with no key (#119).
        #[cfg(feature = "tabzoom")]
        if self.undo_suspend == 0 {
            crate::builtin::tabzoom::follow_tab(self);
        }
    }

    fn do_search(&mut self, text: &str, fwd: bool) {
        let b = self.buf();
        let here = (b.cursor, b.top, b.left);
        let (from, top, left) = self.search_origin.take().unwrap_or(here);
        self.bufm().cursor = from;
        let pat = if text.is_empty() {
            match &self.last_search {
                Some(p) => p.clone(),
                None => {
                    self.error("E35: No previous regular expression");
                    // As when nothing is found: the operator is given up,
                    // Visual mode goes on. (Left set, a later command line
                    // took the stale state for its own; found by
                    // `tests/fuzz.rs` as a change missing from the undo tree.)
                    match self.search_pending.take() {
                        Some(SearchPending::Op { .. }) => {
                            self.dot_rec = None;
                            self.undo_snap = None;
                        }
                        Some(SearchPending::Visual(m)) => self.mode = m,
                        None => {}
                    }
                    return;
                }
            }
        } else {
            text.to_string()
        };
        self.last_search = Some(pat.clone());
        self.last_search_fwd = fwd;
        self.hl_off = false;
        self.regs.set_special('/', pat.clone());
        let pending = self.search_pending.take();
        let n = match pending {
            Some(SearchPending::Op { count, .. }) => count.unwrap_or(1).max(1),
            _ => 1,
        };
        let mut found = Some(from);
        for _ in 0..n {
            found = found.and_then(|p| self.search_step(&pat, p, fwd).map(|r| r.0));
        }
        match (found, pending) {
            (Some(p), Some(SearchPending::Op { op, reg, .. })) => {
                let (s, e) = if p < from { (p, from) } else { (from, p) };
                let r = self.exclusive_range(s, e);
                self.bufm().cursor = s;
                self.apply_op(op, r, reg, 1);
                self.finish_pending_change();
            }
            (Some(p), Some(SearchPending::Visual(m))) => {
                self.mode = m;
                self.bufm().cursor = p;
            }
            (Some(p), None) => {
                self.set_pcmark_at(from);
                self.bufm().cursor = p;
                self.fold_open_cursor();
            }
            (None, pending) => {
                let b = self.bufm();
                b.top = top;
                b.left = left;
                match pending {
                    Some(SearchPending::Op { .. }) => {
                        self.dot_rec = None;
                        self.undo_snap = None;
                    }
                    Some(SearchPending::Visual(m)) => self.mode = m,
                    None => {}
                }
            }
        }
    }

    fn update_incsearch(&mut self) {
        let CmdKind::Search(fwd) = self.cmd_kind else { return };
        if self.mode != Mode::Command {
            return;
        }
        let Some((from, top, left)) = self.search_origin else { return };
        self.inc_match = None;
        {
            let b = self.bufm();
            b.cursor = from;
            b.top = top;
            b.left = left;
        }
        if !self.set.incsearch || self.cmdline.is_empty() {
            return;
        }
        let Ok(re) = self.regex_for(&self.cmdline.clone()) else { return };
        if let Some((s, e, _)) = search::find(self.buf(), &re, from, fwd, self.set.wrapscan) {
            self.bufm().cursor = s;
            self.inc_match = Some((s, e));
        }
    }

    fn history_nav(&mut self, up: bool) {
        let hist = match self.cmd_kind {
            CmdKind::Ex => &self.cmd_hist,
            CmdKind::Search(_) => &self.search_hist,
            CmdKind::Prompt => return,
        };
        if hist.is_empty() {
            return;
        }
        let pos = match (self.hist_pos, up) {
            (None, true) => hist.len() - 1,
            (None, false) => return,
            (Some(p), true) => p.saturating_sub(1),
            (Some(p), false) => {
                if p + 1 >= hist.len() {
                    self.hist_pos = None;
                    self.cmdline.clear();
                    return;
                }
                p + 1
            }
        };
        self.hist_pos = Some(pos);
        self.cmdline = hist[pos].clone();
    }

    fn complete_cmdline(&mut self) {
        let Some((head, word)) = self.cmdline.rsplit_once(' ') else { return };
        let (dir, prefix) = match word.rfind('/') {
            Some(i) => (&word[..=i], &word[i + 1..]),
            None => ("", word),
        };
        let real_dir = if dir.is_empty() { ".".to_string() } else { crate::ex::expand_tilde(dir) };
        let Ok(rd) = std::fs::read_dir(&real_dir) else { return };
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                if !n.starts_with(prefix) || (n.starts_with('.') && !prefix.starts_with('.')) {
                    return None;
                }
                Some(if e.file_type().is_ok_and(|t| t.is_dir()) { format!("{n}/") } else { n })
            })
            .collect();
        names.sort();
        if names.is_empty() {
            return;
        }
        let mut common = names[0].clone();
        for n in &names[1..] {
            while !n.starts_with(&common) {
                common.pop();
            }
        }
        self.cmdline = format!("{head} {dir}{common}");
        if names.len() > 1 {
            self.info(names.join("  "));
        }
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

    fn run(text: &str, keys: &str) -> (String, Pos) {
        let mut e = ed(text);
        e.feed_str(keys);
        (e.buf().contents(), e.buf().cursor)
    }

    fn t(text: &str, keys: &str) -> String {
        run(text, keys).0
    }

    #[test]
    fn delete_words_and_lines() {
        assert_eq!(t("foo bar baz", "dw"), "bar baz\n");
        assert_eq!(t("foo bar baz", "2dw"), "baz\n");
        assert_eq!(t("foo bar\nbaz", "wdw"), "foo \nbaz\n");
        assert_eq!(t("a\nb\nc\nd", "jdd"), "a\nc\nd\n");
        assert_eq!(t("a\nb\nc\nd", "j2dd"), "a\nd\n");
        assert_eq!(t("a\nb\nc", "Gdd"), "a\nb\n");
        assert_eq!(t("a\nb\nc", "dG"), "");
        assert_eq!(t("abc def", "d$"), "\n");
        assert_eq!(t("abc def", "wD"), "abc \n");
        assert_eq!(t("abcdef", "3x"), "def\n");
        assert_eq!(t("abc", "$x"), "ab\n");
        assert_eq!(t("one two", "dfo"), "\n");
        assert_eq!(t("a(b, c)d", "fbdt)"), "a()d\n");
        assert_eq!(t("p1\np1\n\np2", "d}"), "\np2\n");
        assert_eq!(t("x\na\nb", "jdk"), "b\n");
    }

    #[test]
    fn change_and_insert() {
        assert_eq!(t("foo bar", "cwxx<Esc>"), "xx bar\n");
        assert_eq!(t("foo bar", "ciwxx<Esc>"), "xx bar\n");
        assert_eq!(t("a f(x, y) b", "fxci(z<Esc>"), "a f(z) b\n");
        assert_eq!(t(r#"s = "hello""#, "fhci\"bye<Esc>"), "s = \"bye\"\n");
        assert_eq!(t("abc", "Ax<Esc>"), "abcx\n");
        assert_eq!(t("  abc", "Ix<Esc>"), "  xabc\n");
        assert_eq!(t("a", "3ix<Esc>"), "xxxa\n");
        assert_eq!(t("a", "ob<Esc>"), "a\nb\n");
        assert_eq!(t("a", "Ob<Esc>"), "b\na\n");
        assert_eq!(t("a", "2ob<Esc>"), "a\nb\nb\n");
        assert_eq!(t("    x", "ccy<Esc>"), "    y\n");
        assert_eq!(t("abc", "ix<BS>y<Esc>"), "yabc\n");
        assert_eq!(t("ab", "A<CR>c<Esc>"), "ab\nc\n");
        assert_eq!(t("abc", "Rxy<Esc>"), "xyc\n");
        assert_eq!(t("abc", "Rxyzw<BS><BS><Esc>"), "xyc\n");
        assert_eq!(t("hello world", "A<C-w><C-w>x<Esc>"), "x\n");
    }

    #[test]
    fn autoindent_and_smartindent() {
        assert_eq!(t("fn x() {", "ob;<Esc>"), "fn x() {\n    b;\n");
        assert_eq!(t("    a", "ob<Esc>"), "    a\n    b\n");
        assert_eq!(t("    a", "o<Esc>"), "    a\n\n");
        assert_eq!(t("if x {", "A<CR>y<CR>}<Esc>"), "if x {\n    y\n}\n");
    }

    #[test]
    fn yank_put() {
        assert_eq!(t("a\nb", "yyp"), "a\na\nb\n");
        assert_eq!(t("a\nb", "yyjp"), "a\nb\na\n");
        assert_eq!(t("a\nb", "jyyP"), "a\nb\nb\n");
        assert_eq!(t("abc", "ylp"), "aabc\n");
        assert_eq!(t("abc", "xp"), "bac\n");
        assert_eq!(t("one two", "yiwwviwp"), "one one\n");
        assert_eq!(t("a b", "\"qyiww\"qP"), "a ab\n");
        assert_eq!(t("a\nb\nc", "ddjp"), "b\nc\na\n");
        assert_eq!(t("x", "yy3p"), "x\nx\nx\nx\n");
    }

    #[test]
    fn undo_redo_and_dot() {
        assert_eq!(t("abc", "xu"), "abc\n");
        assert_eq!(t("abc", "xxuu<C-r>"), "bc\n");
        assert_eq!(t("a b c d", "dw.."), "d\n");
        assert_eq!(t("a\nb\nc\nd", "dd2."), "d\n");
        assert_eq!(t("x\ny", "Afoo<Esc>j."), "xfoo\nyfoo\n");
        assert_eq!(t("one two three", "cwX<Esc>w."), "X X three\n");
        assert_eq!(t("abc", "ifoo<Esc>u"), "abc\n");
        assert_eq!(t("a\nb", "ox<Esc>oy<Esc>u"), "a\nx\nb\n");
        // A whole insert session undoes in one step even with newlines.
        assert_eq!(t("", "ia<CR>b<CR>c<Esc>u"), "");
    }

    #[test]
    fn startofline() {
        let text = "aaaa bbbb cccc\n  dddd eeee ffff\nx";
        // Neovim's default 'nostartofline': keep the desired column.
        assert_eq!(run(text, "wwjG").1, Pos::new(2, 0));
        assert_eq!(run(text, "wwGk").1, Pos::new(1, 10));
        assert_eq!(run(text, "wwdd").1, Pos::new(0, 10));
        assert_eq!(run(text, "ww>>").1, Pos::new(0, 10));
        assert_eq!(run(text, "$jdd").1, Pos::new(1, 0));
        assert_eq!(run(text, "$:1<CR>j").1, Pos::new(1, 15));
        // `:d` and exclusive motions made linewise go to the first non-blank.
        assert_eq!(run(text, "ww:1d<CR>").1, Pos::new(0, 2));
        // Vim's default.
        assert_eq!(run(text, ":set sol<CR>wwGk").1, Pos::new(1, 0));
        assert_eq!(run(text, ":set sol<CR>wwdd").1, Pos::new(0, 2));
    }

    #[test]
    fn visual() {
        assert_eq!(t("abcdef", "lvlld"), "aef\n");
        assert_eq!(t("a\nb\nc", "Vjd"), "c\n");
        assert_eq!(t("abc def", "viwU"), "ABC def\n");
        assert_eq!(t("a\nb", "Vj>"), "    a\n    b\n");
        assert_eq!(t("a\nb\nc", "VjJ"), "a b\nc\n");
        assert_eq!(t("abc", "vlrx"), "xxc\n");
        assert_eq!(t("abc def", "wvecX<Esc>"), "abc X\n");
        assert_eq!(t("a\nb\nc", "Vj:s/$/!/<CR>"), "a!\nb!\nc\n");
    }

    #[test]
    fn motions() {
        let (_, p) = run("abc def\nghi", "wjgg$");
        assert_eq!(p, Pos::new(0, 6));
        let (_, p) = run("a\nb\nc", "G");
        assert_eq!(p, Pos::new(2, 0));
        let (_, p) = run("a\nb\nc", "2G");
        assert_eq!(p, Pos::new(1, 0));
        let (_, p) = run("long line\nx\nlong line", "$jj");
        assert_eq!(p, Pos::new(2, 8));
        let (_, p) = run("f(a[b]c)", "%");
        assert_eq!(p, Pos::new(0, 7));
        let (_, p) = run("a,b,c,d", "f,;;,");
        assert_eq!(p, Pos::new(0, 3));
        let (_, p) = run("a\nb\na\nb", "*");
        assert_eq!(p, Pos::new(2, 0));
        let (_, p) = run("foo\nbar\nfoo bar", "/bar<CR>n");
        assert_eq!(p, Pos::new(2, 4));
        let (_, p) = run("foo\nbar\nfoo bar", "G$?foo<CR>");
        assert_eq!(p, Pos::new(2, 0));
        let (_, p) = run("a\nb\nc", "jmaggd'a");
        assert_eq!(p, Pos::new(0, 0));
        let (_, p) = run("日本語のテキスト", "w");
        assert_eq!(p, Pos::new(0, 3));
    }

    #[test]
    fn want_col_in_batch_mode() {
        // Vertical motions inside :normal must still honour the column.
        assert_eq!(t("abcdef\nx\nabcdef", ":norm $jjx<CR>"), "abcdef\nx\nabcde\n");
        assert_eq!(t("abcdef\nx\nabcdef", ":norm 3ljjx<CR>"), "abcdef\nx\nabcef\n");
        assert_eq!(t("ab\ncd", ":norm lAz<CR>jx"), "abz\nc\n");
    }

    #[test]
    fn macros() {
        assert_eq!(t("1\n2\n3", "qaA!<Esc>jq2@a"), "1!\n2!\n3!\n");
        assert_eq!(t("a\nb\nc", "qqI- <Esc>jq@q@@"), "- a\n- b\n- c\n");
        assert_eq!(t("x 1\nx 1\nx 1", "qa<C-a>jq:2,3norm @a<CR>"), "x 2\nx 2\nx 2\n");
        // Error (search fails) stops a long repeat.
        assert_eq!(t("a\na\nb", "qa/a<CR>rXq100@a"), "X\nX\nb\n");
        let mut e = ed("x");
        e.feed_str("qwq\"wp");
        assert_eq!(e.buf().contents(), "x\n");
    }

    #[test]
    fn misc_commands() {
        assert_eq!(t("a\n  b", "J"), "a b\n");
        assert_eq!(t("a\nb", "gJ"), "ab\n");
        assert_eq!(t("x 41 y", "<C-a>"), "x 42 y\n");
        assert_eq!(t("x -1 y", "5<C-a>"), "x 4 y\n");
        assert_eq!(t("x 10", "<C-x>"), "x 9\n");
        assert_eq!(t("abc", "~~"), "ABc\n");
        assert_eq!(t("abc", "2rx"), "xxc\n");
        assert_eq!(t("Hello", "g~~"), "hELLO\n");
        assert_eq!(t("hello world", "gUiw"), "HELLO world\n");
        assert_eq!(t("a\nb", ">>j>>"), "    a\n    b\n");
        assert_eq!(t("        a", "<<"), "    a\n");
    }

    #[test]
    fn ex_commands() {
        assert_eq!(t("foo foo\nfoo", ":%s/foo/bar/g<CR>"), "bar bar\nbar\n");
        assert_eq!(t("foo foo\nfoo", ":s/foo/bar/<CR>"), "bar foo\nfoo\n");
        assert_eq!(t("a\nb\nc\nd", ":2,3d<CR>"), "a\nd\n");
        assert_eq!(t("c\na\nb", ":sort<CR>"), "a\nb\nc\n");
        assert_eq!(t("a\nb\nc", ":%norm Ax<CR>"), "ax\nbx\ncx\n");
        assert_eq!(t("a\nb\nc", ":%norm Ax<CR>u"), "a\nb\nc\n");
        assert_eq!(t("a\nb\nc", ":1t$<CR>"), "a\nb\nc\na\n");
        assert_eq!(t("a\nb\nc", ":1m$<CR>"), "b\nc\na\n");
        assert_eq!(t("a\nb\nc", ":3m0<CR>"), "c\na\nb\n");
        assert_eq!(t("b\na", ":%!sort<CR>"), "a\nb\n");
        assert_eq!(t("x", ":s/x/a\\rb/<CR>"), "a\nb\n");
        assert_eq!(t("a\nb\nc", ":2<CR>dd"), "a\nc\n");
        assert_eq!(t("a b", ":s/\\(a\\)/[\\1]/<CR>"), "[a] b\n");
        assert_eq!(t("(a) b", ":s/(a)/[&]/<CR>"), "[(a)] b\n"); // magic: bare parens are literal
        assert_eq!(t("a1 b22", ":s/\\v(\\d+)/<\\1>/g<CR>"), "a<1> b<22>\n");
        assert_eq!(t("x\ny", ":%s/$/;/<CR>u"), "x\ny\n");
    }

    #[test]
    fn global_command() {
        assert_eq!(t("a1\nb\na2\nc", ":g/a/d<CR>"), "b\nc\n");
        assert_eq!(t("a1\nb\na2\nc", ":v/a/d<CR>"), "a1\na2\n");
        assert_eq!(t("a1\nb\na2\nc", ":g!/a/d<CR>"), "a1\na2\n");
        assert_eq!(t("a1\nb\na2", ":g/a/s//X/<CR>"), "X1\nb\nX2\n");
        assert_eq!(t("a\nb\nc", ":g/^/m0<CR>"), "c\nb\na\n");
        assert_eq!(t("a\nb", ":g/./t.<CR>"), "a\na\nb\nb\n");
        assert_eq!(t("x1\ny\nx2", ":g/x/norm A;<CR>"), "x1;\ny\nx2;\n");
        assert_eq!(t("x1\ny\nx2", ":g/x/norm A;<CR>u"), "x1\ny\nx2\n");
        assert_eq!(t("a\nb\na", ":g/a/d<CR>"), "b\n");
        assert_eq!(t("a\nb\na", ":g/./d<CR>"), "");
        assert_eq!(t("a\nb\na", ":g/./d<CR>u"), "a\nb\na\n");
        assert_eq!(t("a\nb\nc", ":2,3g/./d<CR>"), "a\n");
        assert_eq!(t("a\nb\nc", ":g/b/d<CR>p"), "a\nc\nb\n");
    }

    #[test]
    fn search_as_motion() {
        assert_eq!(t("abc foo def foo x", "d/foo<CR>"), "foo def foo x\n");
        assert_eq!(t("abc foo def foo x", "d2/foo<CR>"), "foo x\n");
        assert_eq!(t("abc foo def foo x", "$d?def<CR>"), "abc foo x\n");
        assert_eq!(t("abc foo def foo x", "c/def<CR>X <Esc>"), "X def foo x\n");
        assert_eq!(t("a1 b a2 b a3", "d/b<CR>w."), "b b a3\n");
        assert_eq!(t("a1 b a2 b a3", "d/b<CR>u"), "a1 b a2 b a3\n");
        assert_eq!(t("abc foo", "d/zzz<CR>"), "abc foo\n");
        assert_eq!(t("abc foo", "d/fo<Esc>x"), "bc foo\n");
        assert_eq!(t("ab cd ef", "v/ef<CR>d"), "f\n");
    }

    #[test]
    fn write_and_quit_guard() {
        let dir = std::env::temp_dir().join(format!("kiri-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.txt");
        std::fs::write(&p, "hello\r\nworld\r\n").unwrap();
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.open(&p).unwrap();
        e.feed_str("x:q<CR>");
        assert!(!e.quit);
        assert!(e.msg.as_ref().unwrap().1);
        e.feed_str(":wq<CR>");
        assert!(e.quit);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "ello\r\nworld\r\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn search_without_a_pattern_leaves_nothing_behind() {
        // `/<CR>` with no previous pattern, in Visual mode and after an
        // operator: an error, and the state before it.
        let mut e = ed("one\ntwo");
        e.feed_str("V/<CR>");
        assert_eq!((e.mode, e.msg.clone().unwrap().0), (Mode::VisualLine, "E35: No previous regular expression".into()));
        e.feed_str("<Esc>d/<CR>");
        assert_eq!(e.mode, Mode::Normal);
        // A change in another buffer afterwards is still recorded for undo.
        e.feed_str(":enew<CR>ix<Esc>:bp<CR>x:bn<CR>u");
        assert_eq!(e.buf().text.to_string(), "");
        e.feed_str(":bp<CR>u");
        assert_eq!(e.buf().text.to_string(), "one\ntwo");
    }

    #[test]
    fn an_edit_from_outside_is_its_own_undo_step() {
        // Someone types " hello" on line 3; an agent changes line 1 in the
        // middle of it. Each `u` takes back one of them, the latest first.
        let mut e = ed("one\ntwo\nthree");
        e.feed_str("jjA hel");
        e.external_edit(|b| b.replace(0..3, "ONE"));
        e.feed_str("lo<Esc>");
        assert_eq!(e.buf().text.to_string(), "ONE\ntwo\nthree hello");
        e.feed_str("u");
        assert_eq!(e.buf().text.to_string(), "ONE\ntwo\nthree hel");
        e.feed_str("u");
        assert_eq!(e.buf().text.to_string(), "one\ntwo\nthree hel");
        e.feed_str("u");
        assert_eq!(e.buf().text.to_string(), "one\ntwo\nthree");
        // `.` still repeats the whole insert.
        e.feed_str("<C-r><C-r><C-r>k.");
        assert_eq!(e.buf().text.to_string(), "ONE\ntwo hello\nthree hello");
        // Without an edit from outside, an insert stays one step.
        let mut e = ed("a");
        e.feed_str("A bc<Esc>u");
        assert_eq!(e.buf().text.to_string(), "a");
    }

    /// `:map <buffer>` (#129): the current buffer's mappings, before the
    /// global ones, in every window of the buffer, gone with the buffer.
    #[test]
    fn buffer_mappings() {
        let mut e = ed("a\nb\nc\nd");
        let text = |e: &Editor| e.buf().text.to_string();
        e.run_ex("nnoremap x dd");
        e.run_ex("nnoremap <buffer> x J");
        assert_eq!(e.msg, None);
        e.feed_str("x");
        assert_eq!(text(&e), "a b\nc\nd");
        // `<nowait>`: no wait for the global `,d` when nothing follows.
        e.run_ex("nnoremap ,d dd");
        e.run_ex("nnoremap <buffer> <nowait> , J");
        let typed = |e: &mut Editor, s: &str| Key::parse_seq(s).into_iter().for_each(|k| e.handle_key(k));
        typed(&mut e, ",");
        assert!(!e.keys_waiting());
        assert_eq!(text(&e), "a b c\nd");
        // Another window on the buffer; `:normal` maps, `:normal!` and the
        // keys of an agent (`feed_clean`) do not.
        e.feed_str(":split<CR>x");
        assert_eq!(text(&e), "a b c d");
        e.feed_str("u0:normal! x<CR>");
        assert_eq!(text(&e), " b c\nd");
        e.feed_str("u0:normal x<CR>");
        assert_eq!(text(&e), "a b c d");
        e.feed_str("u0");
        e.feed_clean(&Key::parse_seq("x"));
        assert_eq!(text(&e), " b c\nd");
        // Another buffer has the global ones; the buffer's go with `:bd`.
        e.feed_str(":new<CR>ione<CR>two<Esc>gg");
        e.feed_str("x");
        assert_eq!(text(&e), "two");
        assert!(e.buf().maps.is_none());
        e.feed_str("<C-w>j:bd!<CR>");
        assert_eq!((e.bufs.len(), text(&e)), (1, "two".to_string()));
        assert!(e.buf().maps.is_none());
    }


    #[test]
    fn mappings_wait_for_more_keys() {
        let mut e = ed("one two\nthree\nfour");
        let text = |e: &Editor| e.buf().text.to_string();
        for c in ["nnoremap ,d dd", "nnoremap ,dd x", "inoremap jk <Esc>", "vnoremap K <Cmd>set nonu<CR>", "nmap ga gb", "nmap gb ga"] {
            e.run_ex(c);
            assert_eq!(e.msg, None, "{c}");
        }
        let typed = |e: &mut Editor, s: &str| Key::parse_seq(s).into_iter().for_each(|k| e.handle_key(k));
        // `,` may start a mapping: it does not run yet. `,d` is a mapping,
        // but `,dd` may still follow.
        typed(&mut e, ",");
        assert!(e.keys_waiting());
        assert_eq!(e.pending_display(), ",");
        typed(&mut e, "d");
        assert!(e.keys_waiting());
        assert_eq!(text(&e), "one two\nthree\nfour");
        // 'timeoutlen' passes: the shorter mapping runs.
        e.flush_keys();
        assert!(!e.keys_waiting());
        assert_eq!(text(&e), "three\nfour");
        // The third key completes the longer one at once.
        typed(&mut e, ",dd");
        assert!(!e.keys_waiting());
        assert_eq!(text(&e), "hree\nfour");
        // Not a mapping after all: the keys run as typed.
        typed(&mut e, ",x");
        assert_eq!(text(&e), "ree\nfour");
        // Insert mode: `j` waits, then is typed, or ends the insert with `k`.
        typed(&mut e, "ij");
        assert!(e.keys_waiting());
        assert_eq!(text(&e), "ree\nfour");
        typed(&mut e, "x");
        assert_eq!(text(&e), "jxree\nfour");
        typed(&mut e, "jk");
        assert_eq!(e.mode, Mode::Normal);
        // What is recorded is what was typed; `@a` maps it again.
        typed(&mut e, "qa,ddq");
        assert_eq!(e.regs.get('a').unwrap().text, ",dd");
        assert_eq!(text(&e), "jree\nfour");
        e.feed_str("@a");
        assert_eq!(text(&e), "jee\nfour");
        // `<Cmd>` runs without leaving Visual mode.
        e.feed_str("vK");
        assert_eq!(e.mode, Mode::Visual);
        assert!(!e.set.number);
        e.feed_str("<Esc>");
        // Mappings that call each other end with an error, not a hang.
        e.feed_str("ga");
        assert_eq!(e.msg, Some(("E223: Recursive mapping".into(), true)));
        assert!(!e.keys_waiting());
        e.run_ex("nmap ,");
        let list = e.msg.clone().unwrap().0;
        assert!(list.contains("n  ,d          * dd") && list.contains(",dd"), "{list}");
        e.feed_str("<CR>:nunmap ,dd<CR>,d");
        assert_eq!(text(&e), "four");
    }

    #[test]
    fn sources_a_kirirc() {
        let dir = std::env::temp_dir().join(format!("kiri-rc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rc = dir.join("kirirc");
        std::fs::write(&rc, "\" comment\n\nset ts=4 \" trailing comment\nlet mapleader = \"\\<Space>\"\nnnoremap <leader>d\n      \\ dd\nbogus command\nsilent! set nosuchoption\nset sw=2\nsecond error\n").unwrap();
        let mut e = ed("a\nb");
        let err = e.source(&rc).unwrap_err();
        // The first error is reported; the lines after it still ran.
        assert!(err.ends_with("kirirc:7: E492: Not an editor command: bogus command"), "{err}");
        assert_eq!((e.buf().opt.tabstop, e.buf().opt.shiftwidth), (4, 2));
        assert_eq!((e.set.buf.tabstop, e.set.buf.shiftwidth), (4, 2));
        e.feed_str(" d");
        assert_eq!(e.buf().text.to_string(), "b");
        assert!(e.source(&dir.join("none")).unwrap_err().starts_with("E484"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn buffer_local_options_and_autocmds() {
        let dir = std::env::temp_dir().join(format!("kiri-au-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in [("a.yaml", "a: 1\n"), ("b.rs", "fn x() {}\n"), ("c.tf", "x\n"), ("d.sql", "select 1;\n"), ("e.ts", "let x;\n")] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let rc = dir.join("kirirc");
        std::fs::write(
            &rc,
            "set ts=4 sts=4 sw=4 et\n\
             autocmd BufNewFile,BufRead *.yaml,*.yml,*.sh,*.ts,*.js setlocal ts=2 sts=2 sw=2\n\
             autocmd BufNewFile,BufRead *.tf set filetype=terraform\n\
             autocmd BufNewFile,BufRead *.sql setlocal filetype=sql commentstring=--\\ %s\n\
             augroup mine\n  autocmd!\n  autocmd FileType rust,terraform setlocal noexpandtab\n  autocmd FileType yaml setlocal tw=70\naugroup END\n",
        )
        .unwrap();
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.source(&rc).unwrap();
        let o = |e: &Editor| {
            let o = &e.buf().opt;
            (o.tabstop, o.softtabstop, o.shiftwidth, o.expandtab, o.textwidth, o.filetype.clone(), o.commentstring.clone())
        };
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        let pack = |v: (usize, usize, usize, bool, usize), (ft, cms): (String, String)| (v.0, v.1, v.2, v.3, v.4, ft, cms);
        // The file's own options: from the name (`BufRead`), then from the
        // type (`FileType`), on top of the global values.
        e.open(&dir.join("a.yaml")).unwrap();
        assert_eq!(e.msg.as_ref().map(|m| m.1), Some(false), "{:?}", e.msg);
        assert_eq!(o(&e), pack((2, 2, 2, true, 70), s("yaml", "# %s")));
        e.open(&dir.join("b.rs")).unwrap();
        assert_eq!(o(&e), pack((4, 4, 4, false, 0), s("rust", "// %s")));
        // A `BufRead` autocommand sets the type: `FileType` runs for it,
        // after the indent options that come with the type.
        e.open(&dir.join("c.tf")).unwrap();
        assert_eq!(o(&e), pack((2, 2, 2, false, 0), s("terraform", "# %s")));
        assert_eq!(e.buf().lang.map(|l| l.name), Some("hcl"));
        // `\ ` is a blank in a value; a later argument wins over the
        // default that came with the type.
        e.open(&dir.join("d.sql")).unwrap();
        assert_eq!(o(&e), pack((4, 4, 4, true, 0), s("sql", "-- %s")));
        // TypeScript has JavaScript's colours under its own name.
        e.open(&dir.join("e.ts")).unwrap();
        assert_eq!(o(&e), pack((2, 2, 2, true, 0), s("typescript", "// %s")));
        assert_eq!(e.buf().lang.map(|l| l.name), Some("javascript"));
        // A file that does not exist yet: `BufNewFile`.
        e.open(&dir.join("new.yml")).unwrap();
        assert_eq!(o(&e), pack((2, 2, 2, true, 70), s("yaml", "# %s")));

        // `:set` changes this buffer and the global value, `:setlocal` this
        // buffer, `:setglobal` what the next new buffer gets.
        e.run_ex("set ts=3 noet");
        e.run_ex("setlocal sw=5");
        e.run_ex("setglobal sts=6");
        assert_eq!(o(&e), pack((3, 2, 5, false, 70), s("yaml", "# %s")));
        e.open(&dir.join("a.yaml")).unwrap(); // already open: as it was
        assert_eq!(o(&e), pack((2, 2, 2, true, 70), s("yaml", "# %s")));
        e.run_ex("enew");
        assert_eq!(o(&e), pack((3, 6, 4, false, 0), s("", "")));
        e.run_ex("set et!");
        assert!(e.buf().opt.expandtab && e.set.buf.expandtab);
        // Setting the type fires `FileType` again, also for the same value.
        e.run_ex("setlocal et ft=rust");
        assert_eq!(o(&e), pack((3, 6, 4, false, 0), s("rust", "// %s")));
        e.run_ex("set ft? ts? cms");
        assert_eq!(e.msg.clone().unwrap().0, "  filetype=rust    tabstop=3    commentstring=// %s");
        // `autocmd!` in a group empties it.
        e.run_ex("augroup mine");
        e.run_ex("autocmd!");
        e.run_ex("augroup END");
        e.run_ex("setlocal et ft=rust");
        assert!(e.buf().opt.expandtab);
        e.run_ex("autocmd BufRead");
        assert!(e.msg.clone().unwrap().0.contains("BufRead    *.tf         set filetype=terraform"), "{:?}", e.msg);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn undo_file_keeps_the_tree() {
        let dir = std::env::temp_dir().join(format!("kiri-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let udir = dir.join("undo");
        let open = |p: &Path, undofile: bool| {
            let mut e = Editor::new();
            e.regs.no_clipboard = true;
            e.set.undofile = undofile;
            e.set.undodir = udir.to_string_lossy().into_owned();
            e.open(p).unwrap();
            e
        };
        let text = |e: &Editor| e.buf().text.to_string();

        // Off (the default): nothing is written.
        let q = dir.join("off.txt");
        std::fs::write(&q, "abc\n").unwrap();
        open(&q, false).feed_str("x:w<CR>");
        assert!(!udir.exists());

        // States 1 and 2, back to 1, then 3 (written) and 4 (written).
        let p = dir.join("t.txt");
        std::fs::write(&p, "one two three\nsecond\n").unwrap();
        let mut e = open(&p, true);
        e.feed_str("xxudw:w<CR>x:w<CR>");
        assert!(!e.msg.as_ref().unwrap().1, "{:?}", e.msg);
        let f = e.buf().undo_file(&udir).unwrap();
        assert!(f.exists());

        let mut e = open(&p, true);
        assert_eq!(e.buf().undo.seq(), (4, 4));
        assert!(!e.buf().modified());
        e.feed_str("u");
        assert_eq!(text(&e), "two three\nsecond");
        assert_eq!(e.buf().cursor, Pos { line: 0, col: 0 });
        e.feed_str("uu");
        assert_eq!(text(&e), "one two three\nsecond");
        e.feed_str(":undo 2<CR>");
        assert_eq!(text(&e), "e two three\nsecond");
        e.feed_str("g+g+:earlier 1f<CR>");
        assert_eq!(text(&e), "two three\nsecond");
        // What was read is a tree like any other: change, write, read.
        e.feed_str(":later 1f<CR>ix<Esc>:w<CR>");
        let mut e = open(&p, true);
        assert_eq!(e.buf().undo.seq(), (5, 5));
        e.feed_str("u");
        assert_eq!(text(&e), "wo three\nsecond");

        // The file changed behind our back: the undo file is not for it.
        std::fs::write(&p, "something else\n").unwrap();
        let mut e = open(&p, true);
        assert!(e.buf().undo.is_empty());
        e.feed_str("u");
        assert_eq!(text(&e), "something else");

        // A file that is not ours (Neovim's, in a shared directory) stays.
        std::fs::write(&f, b"Vim\x9fUnDo\xe5 not ours").unwrap();
        e.feed_str("x:w<CR>");
        assert!(e.msg.as_ref().is_some_and(|(m, err)| *err && m.starts_with("E828")), "{:?}", e.msg);
        assert!(!e.buf().modified());
        assert_eq!(std::fs::read(&f).unwrap(), b"Vim\x9fUnDo\xe5 not ours");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "omething else\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
