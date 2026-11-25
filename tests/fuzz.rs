//! Random input: random text and random commands, checking after every
//! command that nothing panics and the invariants in CLAUDE.md hold.
//!
//! CI runs seeds 1-25 (under 1 s in a debug build). Cases run on all cores.
//! For a longer run (100000 cases take about 45 s on 8 cores):
//!
//!     KIRI_FUZZ_CASES=20000 cargo test --release --test fuzz -- --nocapture
//!     KIRI_FUZZ_SEED=1234 cargo test --test fuzz   # one case, e.g. to reproduce
//!     KIRI_FUZZ_VERBOSE=1 ...                       # print each command as it runs
//!
//! Keys are put together from whole commands (`dw`, `ciwfoo<Esc>`, `:g/a/d<CR>`)
//! with a few lone keys in between. Nothing may write files or run a shell,
//! so lone keys never include `:`, `Z` or `!`. Macros need care: a register
//! that runs itself twice (`@a@a` recorded into `a`) never ends, in Vim too.
//! So `q` and `@` appear only in the macro command, which leaves any half
//! typed command or mode with `<Esc><Esc>` before it starts recording and
//! before the `q` that stops it, and only then runs `@a`. `@:` also starts
//! with `<Esc><Esc>`. The test runs in an empty temporary directory and fails
//! a case that writes a file there.

use std::panic::{catch_unwind, AssertUnwindSafe};

use kiri::buffer::Buffer;
use kiri::editor::{Editor, Mode};
use kiri::{render, wrap};

/// xorshift64*: enough randomness, no dependency.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const CHARS: &[&str] = &["a", "b", "x", "y", " ", " ", "\t", "(", ")", "{", "}", "\"", "'", ".", ",", "-", "_", "0", "7", "あ", "い", "\u{3000}"];

fn text(r: &mut Rng) -> String {
    let lines = r.below(12);
    let mut s = String::new();
    for i in 0..lines {
        if i > 0 {
            s.push('\n');
        }
        // Some lines longer than the window, to wrap.
        let n = if r.chance(15) { 40 + r.below(80) } else { r.below(14) };
        for _ in 0..n {
            s.push_str(r.pick(CHARS));
        }
    }
    if r.chance(50) {
        s.push('\n');
    }
    s
}

/// Text to type in Insert mode (keys in Vim notation, `<` written `<lt>`).
fn typed(r: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..r.below(6) {
        s.push_str(match r.below(10) {
            0 => "<CR>",
            1 => "<BS>",
            2 => r.pick(&["<C-w>", "<C-u>", "<C-t>", "<C-d>", "<Tab>", "<C-r>a", "<C-r>\""]),
            _ => r.pick(CHARS),
        });
    }
    s
}

const MOTIONS: &[&str] = &[
    "h", "j", "k", "l", "w", "b", "e", "W", "B", "E", "ge", "0", "^", "$", "gg", "G", "fa", "tx", "Fa", "T(", ";", ",", "%",
    "{", "}", "H", "M", "L", "n", "N", "*", "#", "'a", "`a", "+", "-", "_", "<C-d>", "<C-u>", "<C-f>", "<C-b>", "<C-e>",
    "<C-y>", "zz", "zt", "zb", "gj", "gk", "g0", "g$", "zj", "zk", "[z", "]z",
];
const OBJECTS: &[&str] = &["iw", "aw", "iW", "aW", "i\"", "a\"", "i'", "a'", "i(", "a(", "i{", "a{", "i[", "i<lt>", "ip", "ap"];
const OPS: &[&str] = &["d", "c", "y", ">", "<lt>", "gu", "gU", "g~", "gq", "gw"];

fn count(r: &mut Rng) -> String {
    if r.chance(25) {
        (r.below(4) + 1).to_string()
    } else {
        String::new()
    }
}

fn reg(r: &mut Rng) -> &'static str {
    if r.chance(15) {
        r.pick(&["\"a", "\"b", "\"A", "\"_", "\"0", "\"1", "\"-"])
    } else {
        ""
    }
}

/// One whole command, never containing `q` or `@` (see the module doc).
fn command(r: &mut Rng) -> String {
    let c = count(r);
    match r.below(16) {
        0..=2 => format!("{c}{}", r.pick(MOTIONS)),
        3..=5 => {
            let op = r.pick(OPS);
            let target = match r.below(3) {
                0 => r.pick(MOTIONS).to_string(),
                1 => r.pick(OBJECTS).to_string(),
                _ => op.chars().last().unwrap().to_string().replace('<', "<lt>"),
            };
            let tail = if op == "c" { format!("{}<Esc>", typed(r)) } else { String::new() };
            format!("{}{c}{op}{target}{tail}", reg(r))
        }
        6 | 7 => format!("{c}{}{}<Esc>", r.pick(&["i", "a", "I", "A", "o", "O", "s", "S", "C", "R", "gI"]), typed(r)),
        8 => format!(
            "{}{c}{}",
            reg(r),
            r.pick(&["x", "X", "D", "Y", "p", "P", "J", "gJ", "rx", "r<CR>", "~", "u", "<C-r>", ".", "<C-a>", "<C-x>", "ma", "gv<Esc>", "g-", "g+", "u", "g-", " d", ",x", "Q", "gz", "K", "gcc", "gcj", "gcip", "gcgc", "dgc", "gcG", "gck", "gcc.",
                // Marks and the jump list (#28).
                "mb", "'a", "`b", "mA", "'A", "`A", "m'", "''", "<C-o>", "<C-o>", "<Tab>", "<C-^>", "d'a", "y`A",
                // Folds (#61).
                "zo", "zO", "zc", "zC", "za", "zA", "zv", "zR", "zM", "zr", "zm", "zi", "zM", "zM",
                "zn", "zN", "zx", "zX", "A{{{<Esc>", "A}}}<Esc>", "A{{{2<Esc>", "A}}}1<Esc>",
                // Manual folds (#61, stage 2).
                "zfj", "zf2j", "zfk", "zfip", "zfzf", "3zF", "zd", "zD", "zE", ":2,4fold<CR>", ":%foldopen<CR>", ":%foldc!<CR>", "zfjzo"])
        ),
        9 | 10 => {
            let mode = r.pick(&["v", "V", "<C-v>", "<C-v>"]);
            let mut s = format!("{mode}{}", r.pick(MOTIONS));
            if r.chance(40) {
                s.push_str(r.pick(OBJECTS));
            }
            let act = r.pick(&[
                "d", "y", "c<Esc>", ">", "<lt>", "~", "u", "U", "rz", "J", "p", "P", "o<Esc>", "<Esc>", ":s/a/b/<CR>", "IXy<Esc>",
                "A z<Esc>", "$A!<Esc>", "Od", "D", "C-<Esc>", "X", "Y", "gv<Esc>", "yP", "y$p", "cab<Esc>", "I<CR><Esc>", "gc", "gc", "gcgv<Esc>",
                "zo", "zc", "zO", "zC", "za<Esc>", "zxd", "zf", "zd", "zD",
            ]);
            format!("{s}{act}")
        }
        11 => format!("{}{}<CR>", r.pick(&["/", "?"]), r.pick(&["a", "x", "\\<a", "a\\|b", "[0-9]", "^", "$", "zz", ""])),
        12 => format!(
            ":{}<CR>",
            r.pick(&[
                "s/a/b/g", "%s/x/yy/", "s/\\(a\\)/\\1\\1/", "&", "g/a/d", "v/b/d", "g/x/s/x/z/", "2,3m0", "t.", "sort", "sort!",
                "3", "$", ".,+1d", "%j", "j!", ">", "<lt>", "normal Ax", "%normal x", "undo", "redo", "y a", "d b", "noh",
                "set sol", "set nosol", "set rnu", "set nonu", "set nowrap", "set wrap", "set tw=12", "set tw=0", "undo 0", "undo 2", "undo 99", "earlier 3", "later 2", "earlier 1f", "later 10s", "earlier 5s", "earlier 9223372036854775807d", "later 9223372036854775807", "later 9223372036854775807f", "2;+1d", "/a/", "?b?", "registers",
                // Mappings, also ones that call themselves (they end when a command fails, or with E223).
                // The one that leaves the command line open must not start a command that takes a file name.
                "nnoremap J 2j", "nmap Q jQ", "nmap x xl", "nmap w wx", "nnoremap <Space>d dd", "inoremap jk <Esc>", "inoremap a <C-r>", "vnoremap H ^",
                "onoremap W $", "nnoremap K <Cmd>s/a/b/<CR>", "vnoremap K <Cmd>normal! o<CR>", "nmap gz <Plug>(none)x", "nmap a b", "nmap b a",
                "nnoremap dd <Nop>", "nnoremap gq :noh", "cnoremap a b", "noremap l <Cmd>normal l<CR>", "nmap u u.", "nmap . .j", "nmap @ @a",
                "nunmap J", "nmapclear", "mapclear", "imapclear", "cmapclear", "nmap", "silent! nunmap zz", "let mapleader = ','", "nnoremap <Leader>x x",
                "nnoremap <buffer> J 2k", "nnoremap <buffer> <nowait> , dd", "nmap <buffer> Q J", "inoremap <buffer> jj <Esc>", "nunmap <buffer> J",
                "nmapclear <buffer>", "nmap <buffer>", "silent! nunmap <buffer> zz",
                "normal! Jx", "normal vj", "2,3normal dd",
                // Folds by indent (#61).
                "set fdm=indent sw=2", "set fdm=indent sw=1", "setlocal fdm=indent", "set fdm=manual", "set fdl=1", "set fml=0", "set fdn=1", "set nofen",
                // Folds by markers, 'foldcolumn'.
                "set fdm=marker", "set fdm=marker fmr=a,b", "setlocal fdm=marker fmr=x,y", "set fdc=3", "set fdc=1", "set fdc=auto:2", "set fdc=0",
                // Insert-mode <Tab> / <BS>, 'list', 'fileformat'.
                "set sts=4", "set sts=0", "set sts=3 sw=2", "set noet", "set et", "set nosta", "set sta", "set ts=4", "set ts=8", "set list",
                "set nolist", "set lcs=eol:$,tab:>.,trail:_,lead:~", "set lcs=tab:<->,space:.,nbsp:+", "set ff=dos", "set ff=unix", "set ff?",
                // Options of the buffer, file types, autocommands.
                "setlocal ts=2 sw=2 sts=2", "setlocal ts=8 noet", "setglobal ts=4 et", "setlocal tw=20", "set ft=rust", "setlocal ft=yaml", "set ft=",
                "autocmd FileType * setlocal sw=3", "autocmd FileType rust ++once set ft=python", "autocmd FileType yaml set ft=yaml", "autocmd!", "set", "set noids", "set ids", "set deepfog", "set nodeepfog", "set deepfog",
                "jumps", "clearjumps", "marks", "delm a", "delm!", "delm A-Z", "e #", "b#", "silent! set showmarks", "set noshowmarks", "set noshowagents", "set showagents",
                // Comments: marks on one side, on both, none, not valid.
                "set cms=//\\ %s", "set cms=#%s", "setlocal cms=<!--\\ %s\\ -->", "set cms=/*%s*/", "set cms=", "set cms=x", "nunmap gcc", "ounmap gc",
                "nnoremap ,x <Plug>(kiri-comment-line)", "nmap gz <Plug>(kiri-comment)ip",
            ])
        ),
        13 => r
            .pick(&[
                "<C-w>s", "<C-w>v", "<C-w>w", "<C-w>W", "<C-w>h", "<C-w>j", "<C-w>k", "<C-w>l", "<C-w>p", "<C-w>c", "<C-w>o",
                "<C-w>+", "<C-w>-", "<C-w><lt>", "<C-w>>", "<C-w>=", "<C-w>_", "<C-w>|", ":sp<CR>", ":vs<CR>", ":new<CR>",
                ":close<CR>", ":only<CR>", ":bn<CR>", ":enew<CR>", ":bd!<CR>", ":resize 3<CR>", ":q<CR>",
                // Tab pages.
                ":tabnew<CR>", ":tabnew<CR>", ":-tabnew<CR>", ":0tabnew<CR>", ":tab split<CR>", "gt", "gt", "gT", "2gt", "9gt", "3gT", "<C-w>T", ":tabclose<CR>",
                ":tabonly<CR>", ":tabmove<CR>", ":tabmove 0<CR>", ":tabm -1<CR>", ":tabfirst<CR>", ":tablast<CR>", ":2tabnext<CR>", ":tabp 2<CR>", ":tabs<CR>",
                ":tabclose 1<CR>", ":$tabclose<CR>", ":tab new<CR>",
                // A popup takes the keys until <CR> or <Esc> (#33).
                ":Buffers<CR>", ":Buffers<CR>x<CR>", ":Buffers<CR><C-n><CR>",
            ])
            .to_string(),
        14 => {
            // See the module doc: the body has no `q` or `@`.
            let body: String = (0..r.below(3) + 1).map(|_| command_no_macro(r)).collect();
            format!("<Esc><Esc>qa{body}<Esc><Esc>q{}@a", count(r))
        }
        // `<Esc><Esc>` first: a half typed `z` or `"` would turn `@` into an
        // invalid key and leave `:` to open a command line for what follows.
        _ if r.chance(50) => format!("<Esc><Esc>{c}@:"),
        _ => format!("{c}."),
    }
}

fn command_no_macro(r: &mut Rng) -> String {
    loop {
        let c = command(r);
        if !c.contains('q') && !c.contains('@') {
            return c;
        }
    }
}

/// A lone key, possibly leaving a command half typed.
fn noise(r: &mut Rng) -> String {
    r.pick(&["d", "c", "y", "g", "z", "f", "r", "m", "\"", "i", "v", "V", "2", "0", "<Esc>", "<CR>", "<BS>", "x", "<C-w>", "/", "a"])
        .to_string()
}

fn check(e: &Editor, step: &str) {
    assert!(e.cur < e.bufs.len(), "{step}: current buffer out of range");
    for (i, b) in e.bufs.iter().enumerate() {
        assert!(!b.empty || b.text.len_chars() == 0, "{step}: buffer {i} is flagged empty but has text");
        assert!(!b.text.chars().any(|c| c == '\r'), "{step}: a \\r in buffer {i}");
        // The rope keeps no final line break: the file round-trips.
        let back = Buffer::from_text(&b.contents());
        assert_eq!((back.text.to_string(), back.empty), (b.text.to_string(), b.empty), "{step}: buffer {i} does not round-trip");
    }
    let b = e.buf();
    let c = b.cursor;
    assert!(c.line <= b.last_line(), "{step}: cursor line {} past {}", c.line, b.last_line());
    let len = b.line_len(c.line);
    let max = match e.mode {
        Mode::Insert | Mode::Replace | Mode::Visual | Mode::VisualLine | Mode::VisualBlock => len,
        _ => len.saturating_sub(1),
    };
    if e.mode != Mode::Command {
        assert!(c.col <= max, "{step}: cursor {c:?} past column {max} in {:?}", e.mode);
        // A closed fold (#61) is one row, and the cursor in one shows on it.
        let closed = {
            let w = e.wins.iter().find(|w| w.id == e.win).unwrap();
            let mut f = w.folds.clone();
            f.update(b, &w.opt);
            if f.list.is_empty() { Vec::new() } else { f.closed_list(&w.opt) }
        };
        let in_fold = kiri::fold::lookup(&closed, c.line);
        let shown = in_fold.map_or(c.line, |(s, _)| s);
        let lines: usize = (b.top..shown).map(|l| kiri::fold::rows(&closed, l, |_| 1)).sum();
        assert!(b.top <= shown && lines < e.text_height, "{step}: cursor line {} not in view from {}", c.line, b.top);
        if e.set.wrap {
            // The cursor's screen row is in the window ('wrap' counts rows).
            let tw = e.width.saturating_sub(e.gutter_width()).max(2);
            let ts = e.buf().opt.tabstop;
            let above: usize = (b.top..shown).map(|l| kiri::fold::rows(&closed, l, |l| wrap::rows(b, l, tw, ts))).sum();
            let within = if in_fold.is_none() { wrap::place(b, c.line, c.col, tw, ts).0 } else { 0 };
            let row = (above + within).checked_sub(b.skip);
            assert!(row.is_some_and(|r| r < e.text_height), "{step}: cursor row {row:?} outside {} rows (top {}, skip {})", e.text_height, b.top, b.skip);
        } else {
            assert_eq!(b.skip, 0, "{step}: skip without 'wrap'");
        }
    }
    // The undo tree's current state is the buffer, once a command is done.
    if e.mode == Mode::Normal && e.pending_display().is_empty() {
        if let Some(n) = b.undo.current() {
            assert_eq!(n.snap.version, b.version, "{step}: the buffer is not the undo tree's current state");
            assert!(n.snap.text == b.text, "{step}: the undo tree's current text differs");
        }
    }
    // Tab pages: the current one has its windows in the editor, the others
    // keep theirs; no window is in two places, and all show a buffer.
    assert!(e.tab < e.tabs.len() && e.tabs[e.tab].wins.is_empty(), "{step}: the current tab page is not the empty entry");
    let mut all: Vec<usize> = e.wins.iter().map(|w| w.id).collect();
    for (i, t) in e.tabs.iter().enumerate().filter(|(i, _)| *i != e.tab) {
        let mut ids = t.layout.ids();
        ids.sort_unstable();
        let mut wins: Vec<usize> = t.wins.iter().map(|w| w.id).collect();
        wins.sort_unstable();
        assert_eq!(ids, wins, "{step}: layout and windows of tab page {i} differ");
        assert!(wins.contains(&t.win), "{step}: tab page {i} has no active window");
        for w in &t.wins {
            assert!(w.buf < e.bufs.len(), "{step}: a window of tab page {i} shows buffer {} of {}", w.buf, e.bufs.len());
            let b = &e.bufs[w.buf];
            assert!(w.view.cursor.line <= b.last_line(), "{step}: cursor of a window in tab page {i} is past the end");
        }
        all.extend(wins);
    }
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n, "{step}: a window is in two tab pages");
    // Deep fog: a mark is a range inside the text, and only in the fog.
    for (i, b) in e.bufs.iter().enumerate() {
        assert!(b.fog.iter().all(|m| m.start <= m.end && m.end <= b.text.len_chars()), "{step}: a fog mark of buffer {i} is outside the text");
        assert!(b.fog.is_empty() || b.fog_base.is_some(), "{step}: fog marks in buffer {i} with no fog");
        assert_eq!(b.fog_base.is_some() && e.set.deepfog, b.fog_base.is_some(), "{step}: buffer {i} keeps a fog base after the fog cleared");
    }
    // Jump lists: the place is in the list or at its end.
    for w in e.wins.iter().chain(e.tabs.iter().flat_map(|t| t.wins.iter())) {
        assert!(w.jumps.idx <= w.jumps.list.len() && w.jumps.list.len() <= 100, "{step}: window {} has a jump list out of order", w.id);
    }
    // Windows: the layout and the window list agree, every view fits.
    let mut ids = e.layout.ids();
    ids.sort_unstable();
    let mut wins: Vec<usize> = e.wins.iter().map(|w| w.id).collect();
    wins.sort_unstable();
    assert_eq!(ids, wins, "{step}: layout and windows differ");
    assert!(wins.contains(&e.win), "{step}: active window missing");
    for w in e.wins.iter().filter(|w| w.id != e.win) {
        assert!(w.buf < e.bufs.len(), "{step}: window {} shows a deleted buffer", w.id);
        let wb = &e.bufs[w.buf];
        assert!(w.view.cursor.line <= wb.last_line(), "{step}: window {} cursor past the end", w.id);
    }
    for (w, h) in [(40, 12), (7, 4)] {
        let f = render::build(e, w, h);
        assert!(f.cursor.0 < w && f.cursor.1 < h, "{step}: screen cursor {:?} outside {w}x{h}", f.cursor);
    }
}

fn run_case(seed: u64) -> Result<(), String> {
    let mut r = Rng::new(seed);
    let start = text(&mut r);
    let mut steps: Vec<String> = Vec::new();
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.bufs[0] = Buffer::from_text(&start);
        e.resize(40, 12);
        if std::env::var_os("KIRI_FUZZ_VERBOSE").is_some() {
            eprintln!("text: {start:?}");
        }
        for _ in 0..r.below(40) + 10 {
            let keys = if r.chance(10) { noise(&mut r) } else { command(&mut r) };
            steps.push(keys.clone());
            if std::env::var_os("KIRI_FUZZ_VERBOSE").is_some() {
                eprintln!("{keys:?}");
            }
            // A mapping may leave the command line open (`:nnoremap gq :noh`).
            // Close it, or the next keys could spell a command that writes
            // a file (`x` then `?x<CR>` is `:x?x`).
            if e.mode == Mode::Command {
                e.feed_str("<C-c>");
            }
            e.feed_str(&keys);
            if e.quit {
                return;
            }
            check(&e, &keys);
        }
        e.feed_str("<Esc><Esc>");
        check(&e, "<Esc><Esc>");
        // Undo everything, then redo everything: back to the same text
        // (with the keys meaning what they say: no mappings).
        e.run_ex("mapclear");
        e.run_ex("mapclear!");
        e.bufs.iter_mut().for_each(|b| b.maps = None);
        let text = e.buf().text.to_string();
        let n = e.buf().undo.depth();
        e.feed_str(&"u".repeat(n));
        e.feed_str(&"<C-r>".repeat(n));
        assert_eq!(e.buf().text.to_string(), text, "undo/redo round trip");
        check(&e, "u…<C-r>…");
        // The undo file ('undofile'), written to memory and read back,
        // gives every state of the tree again.
        let b = e.buf();
        if b.undo.is_empty() {
            return;
        }
        let mut file = Vec::new();
        b.undo.write(&mut file, &b.text, b.empty).unwrap();
        let mut fresh = u64::MAX / 2;
        let mut read = |bytes: &[u8]| {
            kiri::undo::UndoTree::read(&mut &bytes[..], &b.text, b.empty, b.version, || {
                fresh += 1;
                fresh
            })
        };
        assert!(read(&file[..file.len() / 2]).is_none(), "half an undo file was read");
        let read = read(&file).expect("the undo file reads back");
        assert_eq!((read.len(), read.seq()), (b.undo.len(), b.undo.seq()), "undo file: shape");
        for i in 0..read.len() {
            let (x, y) = (read.node(i), b.undo.node(i));
            assert_eq!((x.parent, x.seq, x.snap.empty, x.snap.cursor), (y.parent, y.seq, y.snap.empty, y.snap.cursor), "undo file: state {i}");
            assert!(x.snap.text == y.snap.text, "undo file: text of state {i}");
        }
    }));
    // Nothing may touch the file system (the test runs in an empty directory).
    let written: Vec<String> = std::fs::read_dir(".").unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    for f in &written {
        let _ = std::fs::remove_file(f);
    }
    // (Cases run side by side in this directory: the file may be from one
    // that ran at the same time. Run the seed alone to see.)
    let result = result.and_then(|()| if written.is_empty() { Ok(()) } else { Err(Box::new(format!("wrote files {written:?} (this case, or one running at the same time)"))) });
    result.map_err(|p| {
        let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        format!("seed {seed}: {msg}\n  text: {start:?}\n  keys: {:?}", steps.concat())
    })
}

#[test]
fn random_commands() {
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let seeds: Vec<u64> = match (env("KIRI_FUZZ_SEED"), env("KIRI_FUZZ_CASES")) {
        (Some(s), _) => vec![s],
        (None, Some(n)) => (1..=n).collect(),
        (None, None) => (1..=25).collect(),
    };
    // Run in an empty directory: a case that writes a file fails (see
    // `run_case`), and nothing lands in the repository.
    let dir = std::env::temp_dir().join(format!("kiri-fuzz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_current_dir(&dir).unwrap();
    // Panics are caught and reported per case; keep the default hook quiet.
    // (With one seed, to reproduce, the panic and its backtrace are shown.)
    let hook = std::panic::take_hook();
    if seeds.len() > 1 {
        std::panic::set_hook(Box::new(|_| {}));
    }
    // Cases run on worker threads, one per core: each case has its own
    // editor, so they do not disturb each other. A case that hangs is
    // reported (by seed) instead of stalling the test run.
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(seeds.len()).max(1);
    let next = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let list = std::sync::Arc::new(seeds.clone());
    let (tx, rx) = std::sync::mpsc::channel::<(usize, u64, Option<Option<String>>)>();
    for w in 0..workers {
        let (tx, next, list) = (tx.clone(), next.clone(), list.clone());
        std::thread::spawn(move || {
            while let Some(&s) = list.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                if std::env::var_os("KIRI_FUZZ_VERBOSE").is_some() {
                    eprintln!("seed {s}");
                }
                let _ = tx.send((w, s, None));
                // `run_case` catches the panics of a case itself; one from
                // anywhere else must not end the worker without a word.
                let res = catch_unwind(|| run_case(s)).unwrap_or_else(|_| Err(format!("seed {s}: panicked outside the case")));
                let _ = tx.send((w, s, Some(res.err())));
            }
        });
    }
    drop(tx);
    let mut failures = Vec::new();
    // The case each worker is on, and since when.
    let mut running: Vec<Option<(u64, std::time::Instant)>> = vec![None; workers];
    loop {
        match rx.recv_timeout(std::time::Duration::from_secs(1)) {
            Ok((w, s, None)) => running[w] = Some((s, std::time::Instant::now())),
            Ok((w, _, Some(res))) => {
                running[w] = None;
                failures.extend(res);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if let Some((s, _)) = running.iter().flatten().find(|(_, t)| t.elapsed().as_secs() >= 10) {
            failures.push(format!("seed {s}: still running after 10 s (hangs?)"));
            break;
        }
    }
    std::panic::set_hook(hook);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{} of {} cases failed:\n{}", failures.len(), seeds.len(), failures.iter().take(5).cloned().collect::<Vec<_>>().join("\n"));
}
