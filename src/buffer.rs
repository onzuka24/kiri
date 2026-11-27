//! Text buffer: a rope plus file metadata, cursor/view state and undo history.
//!
//! Invariant: the rope never stores the file's final line terminator, and line
//! endings are normalised to `\n`. Thus `rope.len_lines()` equals the number of
//! lines Vim would show, and every line except the last is terminated by `\n`.

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use ropey::{Rope, RopeBuilder, RopeSlice};
use unicode_width::UnicodeWidthChar;

use crate::settings::BufOpts;
use crate::syntax::{self, Lang};
use crate::undo::{self, Step, UndoTree};

static VERSION: AtomicU64 = AtomicU64::new(1);
static BUF_ID: AtomicUsize = AtomicUsize::new(1);

fn next_version() -> u64 {
    VERSION.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }
}

/// One edit in line/column terms: the text in `[start, end)` was replaced by
/// text that ends at `new_end`. Used to keep other windows' views on the
/// same text (like Vim's `mark_adjust`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub start: Pos,
    pub end: Pos,
    pub new_end: Pos,
    /// Old lines `[gone, gone + ngone)` were removed entirely.
    pub gone: usize,
    pub ngone: usize,
    /// A line broken in two (`<CR>` in Insert mode): its marks stay on
    /// it, even when it was broken before its first character.
    pub split: bool,
    /// A run of whole lines replaced by others, from comparing the text
    /// before and after (undo, `:s`): manual folds follow it as Vim's undo
    /// moves them (#61).
    pub whole: bool,
}

impl Change {
    /// Where position `p` (taken before the change) is after it, following
    /// Vim's `mark_adjust`: only changes that add or remove lines move
    /// positions (an edit inside one line leaves them alone), and a position
    /// on a removed line goes to the start of the line before the removed
    /// ones. Other positions inside deleted text go to its start.
    pub fn shift(&self, p: Pos) -> Pos {
        let in_line = self.start.line == self.end.line && self.end.line == self.new_end.line;
        if in_line || p < self.start {
            p
        } else if p < self.end {
            if p.line >= self.gone && p.line < self.gone + self.ngone {
                Pos::new(self.gone.saturating_sub(1), 0)
            } else {
                self.start
            }
        } else if p.line == self.end.line {
            Pos::new(self.new_end.line, self.new_end.col + p.col - self.end.col)
        } else {
            Pos::new(p.line - self.end.line + self.new_end.line, p.col)
        }
    }

    /// Where a mark at `p` goes, by Vim's `mark_adjust`: only lines added
    /// or removed move marks (an edit inside a line leaves them where they
    /// are). A mark on a removed line is deleted (`None`) if `deletes`
    /// (the lowercase marks and `''`), otherwise it goes to the line that
    /// is now where the removed lines began (file marks, the jump list),
    /// in the same column.
    /// Text inserted in the middle of a line (a line broken with `<CR>`)
    /// leaves that line's marks where they are; whole lines inserted at the
    /// start of a line (`O`, `P`) move them down. A join moves the marks of
    /// the joined line along with its text.
    pub fn shift_mark(&self, p: Pos, deletes: bool) -> Option<Pos> {
        let in_line = self.start.line == self.end.line && self.end.line == self.new_end.line;
        if in_line || p < self.start {
            return Some(p);
        }
        if p >= self.end {
            if self.start.line != self.end.line {
                // A join, or lines removed above: as the text moves.
                return Some(self.shift(p));
            }
            let whole_lines = !self.split && self.start == self.end && self.start.col == 0 && self.new_end.col == 0;
            return Some(if p.line == self.start.line && !whole_lines { p } else { Pos::new(p.line + self.new_end.line - self.end.line, p.col) });
        }
        // In the text taken away.
        if p.line >= self.gone && p.line < self.gone + self.ngone {
            return (!deletes).then_some(Pos::new(self.gone, p.col));
        }
        Some(if p.line == self.start.line { p } else { Pos::new(self.new_end.line, self.new_end.col) })
    }
}

/// A mark that `Change::shift_mark` deletes when its line goes.
pub fn mark_deletes(c: char) -> bool {
    c.is_ascii_lowercase() || c == '\''
}

/// A point-in-time copy of the buffer. Cloning a rope is O(1) (shared nodes),
/// so snapshot-based undo costs memory only for the parts that changed.
#[derive(Clone)]
pub struct Snapshot {
    pub text: Rope,
    pub cursor: Pos,
    pub version: u64,
    pub empty: bool,
    /// The deep fog marks (`Buffer::fog`): they go back with the text on
    /// undo. Empty, and so free, outside the fog.
    pub fog: Vec<Range<usize>>,
    /// In an undo node: the lowercase marks set when the change began.
    /// Undoing it puts them back (as Vim's `uh_namedm`), and keeps the
    /// marks as they were for the redo. Elsewhere unused.
    pub marks: Vec<(char, Pos)>,
}

pub struct Buffer {
    pub id: usize,
    pub text: Rope,
    /// No lines at all (Vim's "--No lines in buffer--"): written as 0 bytes.
    /// Distinguishes an empty file from a file holding one empty line.
    pub empty: bool,
    pub path: Option<PathBuf>,
    pub crlf: bool,
    /// 'fileformat' of the file as read or last written: changing it makes
    /// the buffer modified.
    pub saved_crlf: bool,
    pub version: u64,
    pub saved_version: u64,
    pub cursor: Pos,
    /// Desired display column for vertical motions (`usize::MAX` = end of line).
    pub want_col: usize,
    /// `want_col` is stale and must be recomputed from the cursor before use
    /// (set during batch execution to avoid a line scan per key).
    pub want_dirty: bool,
    pub top: usize,
    pub left: usize,
    /// With 'wrap', screen rows of line `top` scrolled off (only when that
    /// line is taller than the window, as Vim's `w_skipcol`).
    pub skip: usize,
    pub undo: UndoTree,
    pub marks: HashMap<char, Pos>,
    pub lang: Option<&'static Lang>,
    /// This buffer's values of the buffer-local options.
    pub opt: BufOpts,
    /// Edits since the editor last looked, recorded only while another
    /// window shows this buffer. `None` entries mean the whole text was
    /// replaced (undo, `:s`, ...), which cannot be mapped.
    pub changes: Option<Vec<Option<Change>>>,
    /// The next insert breaks a line (see `Change::split`).
    pub(crate) breaking: bool,
    /// Deep fog (#75): the text when the fog came, to diff against when it
    /// clears (a Rope copy shares what has not changed since).
    pub fog_base: Option<(Rope, bool)>,
    /// Deep fog: the chars changed from outside (RPC) since then, drawn in
    /// fog. They move with every change of the text.
    pub fog: Vec<Range<usize>>,
    /// The name of a buffer that has no file (the diff of the deep fog):
    /// shown in place of "[No Name]".
    pub scratch_name: Option<String>,
    /// `:map <buffer>` (#129): none until the first one. They go with the
    /// buffer.
    pub maps: Option<Box<crate::map::Table>>,
    /// The lines with a sign (#16), in order of line, one per line. Set
    /// from the quickfix list when it changes; they do not follow edits.
    #[cfg(feature = "quickfix")]
    pub signs: Vec<Sign>,
    /// The diagnostics of its language server (#143), in order of place.
    #[cfg(feature = "lsp")]
    pub diags: Vec<crate::builtin::lsp::Diag>,
    /// `:FogOfWar` (#41): the lines that have been on the screen. They
    /// follow the edits, and a line that changes is unseen again.
    #[cfg(feature = "fogofwar")]
    pub war: Option<crate::builtin::fogofwar::Seen>,
    /// What is known of the file as read or written, to tell when it
    /// changed outside (#39, `builtin::gaslight`). None without a file.
    #[cfg(feature = "gaslight")]
    pub disk: Option<crate::builtin::gaslight::Disk>,
    /// The change list (`g;`, #40, `builtin::brainfog`).
    #[cfg(feature = "brainfog")]
    pub changelist: crate::builtin::brainfog::ChangeList,
    /// An image file (#34, `builtin::image`): the text is lines about it,
    /// and the buffer is never changed or written.
    #[cfg(feature = "image")]
    pub image: Option<crate::builtin::image::Image>,
}

/// A sign in the sign column: a line with a quickfix entry.
#[cfg(feature = "quickfix")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sign {
    /// From 0.
    pub line: usize,
    /// `E` (an error), `W` (a warning) or `I` (anything else).
    pub kind: char,
    /// The index of its entry in the quickfix list.
    pub entry: usize,
}

/// Line of the first difference between `a` and `b` (`None` if equal).
/// Compares chunk by chunk, so the shared parts of an undo snapshot are
/// passed over quickly.
pub fn first_diff_line(a: &Rope, b: &Rope) -> Option<usize> {
    let (mut ca, mut cb) = (a.chunks(), b.chunks());
    let (mut sa, mut sb): (&[u8], &[u8]) = (&[], &[]);
    let mut off = 0;
    loop {
        if sa.is_empty() {
            sa = ca.next().map_or(&[][..], str::as_bytes);
        }
        if sb.is_empty() {
            sb = cb.next().map_or(&[][..], str::as_bytes);
        }
        if sa.is_empty() || sb.is_empty() {
            if sa.is_empty() && sb.is_empty() {
                return None;
            }
            break;
        }
        let n = sa.len().min(sb.len());
        match sa[..n].iter().zip(&sb[..n]).position(|(x, y)| x != y) {
            Some(i) => {
                off += i;
                break;
            }
            None => {
                off += n;
                sa = &sa[n..];
                sb = &sb[n..];
            }
        }
    }
    // Where the texts part, a line break or the end on both sides means the
    // line itself is equal ("ab" vs "ab\ncd"); the next line is the first
    // that differs.
    let at = |r: &Rope| (off < r.len_bytes()).then(|| r.byte(off));
    let line = b.byte_to_line(off.min(b.len_bytes()));
    let boundary = |c: Option<u8>| c.is_none_or(|c| c == b'\n');
    Some(if boundary(at(a)) && boundary(at(b)) { line + 1 } else { line })
}

/// Display width of `c` when it starts at display column `dcol`.
pub fn char_width(c: char, dcol: usize, tabstop: usize) -> usize {
    if c == '\t' {
        let ts = tabstop.max(1);
        ts - dcol % ts
    } else if (c as u32) < 0x20 || c == '\u{7f}' {
        2 // shown as ^X
    } else {
        UnicodeWidthChar::width(c).unwrap_or(0)
    }
}

impl Buffer {
    pub fn empty() -> Buffer {
        Buffer::from_rope(Rope::new(), false)
    }

    pub fn from_text(s: &str) -> Buffer {
        Buffer::from_string(s.to_string())
    }

    fn from_string(mut s: String) -> Buffer {
        let crlf = s
            .find('\n')
            .is_some_and(|i| i > 0 && s.as_bytes()[i - 1] == b'\r');
        if crlf {
            s = s.replace("\r\n", "\n");
        }
        let empty = s.is_empty();
        if s.ends_with('\n') {
            s.pop();
        }
        let mut b = Buffer::from_rope(Rope::from_str(&s), crlf);
        b.empty = empty;
        b
    }

    fn from_rope(text: Rope, crlf: bool) -> Buffer {
        let v = next_version();
        Buffer {
            id: BUF_ID.fetch_add(1, Ordering::Relaxed),
            empty: text.len_chars() == 0,
            text,
            path: None,
            crlf,
            saved_crlf: crlf,
            version: v,
            saved_version: v,
            cursor: Pos::default(),
            want_col: 0,
            want_dirty: false,
            top: 0,
            left: 0,
            skip: 0,
            undo: UndoTree::default(),
            // `''` starts on the first line (Vim); it goes when its line is
            // deleted, and is set by every jump.
            marks: HashMap::from([('\'', Pos::default())]),
            lang: None,
            opt: BufOpts::default(),
            changes: None,
            breaking: false,
            fog_base: None,
            fog: Vec::new(),
            scratch_name: None,
            maps: None,
            #[cfg(feature = "quickfix")]
            signs: Vec::new(),
            #[cfg(feature = "lsp")]
            diags: Vec::new(),
            #[cfg(feature = "brainfog")]
            changelist: Default::default(),
            #[cfg(feature = "fogofwar")]
            war: None,
            #[cfg(feature = "gaslight")]
            disk: None,
            #[cfg(feature = "image")]
            image: None,
        }
    }

    /// Stream a file into a rope in 64 KiB pieces so peak memory stays close
    /// to the rope itself (no full-file `String`). CRLF is normalised on the
    /// fly. Returns `None` for invalid UTF-8 (caller falls back to lossy).
    fn stream_load(path: &Path) -> io::Result<Option<(Buffer, usize)>> {
        let mut f = fs::File::open(path)?;
        let mut builder = RopeBuilder::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut pend: Vec<u8> = Vec::new();
        let mut crlf: Option<bool> = None;
        let mut total = 0;
        loop {
            let n = f.read(&mut buf)?;
            let eof = n == 0;
            total += n;
            pend.extend_from_slice(&buf[..n]);
            let mut upto = match std::str::from_utf8(&pend) {
                Ok(_) => pend.len(),
                Err(e) if e.error_len().is_none() && !eof => e.valid_up_to(),
                Err(_) => return Ok(None),
            };
            // Hold back a trailing '\r' so a CRLF pair never straddles pieces.
            if !eof && upto > 0 && pend[upto - 1] == b'\r' {
                upto -= 1;
            }
            let s = std::str::from_utf8(&pend[..upto]).expect("validated above");
            if crlf.is_none() {
                if let Some(i) = s.find('\n') {
                    crlf = Some(i > 0 && s.as_bytes()[i - 1] == b'\r');
                }
            }
            if crlf == Some(true) {
                builder.append(&s.replace("\r\n", "\n"));
            } else {
                builder.append(s);
            }
            pend.drain(..upto);
            if eof {
                break;
            }
        }
        let mut rope = builder.finish();
        let empty = rope.len_chars() == 0;
        let len = rope.len_chars();
        if len > 0 && rope.char(len - 1) == '\n' {
            rope.remove(len - 1..len);
        }
        let mut b = Buffer::from_rope(rope, crlf == Some(true));
        b.empty = empty;
        Ok(Some((b, total)))
    }

    /// Open a file. A missing file yields an empty buffer bound to that path.
    /// Returns the buffer and an informational message.
    pub fn open(path: &Path) -> io::Result<(Buffer, String)> {
        #[cfg(feature = "image")]
        if let Some(opened) = crate::builtin::image::open(path) {
            return Ok(opened);
        }
        let name = path.display().to_string();
        // Before reading: a change made while it is read is seen later.
        #[cfg(feature = "gaslight")]
        let stamp = crate::builtin::gaslight::stamp(path);
        let streamed = match Buffer::stream_load(path) {
            Ok(r) => r,
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if let Some((mut b, nbytes)) = streamed {
            let mut msg = format!("\"{name}\" {}L, {}B", b.line_count(), nbytes);
            if b.crlf {
                msg.push_str(" [dos]");
            }
            b.set_filetype(syntax::filetype(path).unwrap_or(""));
            b.path = Some(path.to_path_buf());
            #[cfg(feature = "gaslight")]
            {
                b.disk = Some(crate::builtin::gaslight::Disk::new(stamp, b.text.clone()));
            }
            return Ok((b, msg));
        }
        let (mut buf, msg) = match fs::read(path) {
            Ok(bytes) => {
                let nbytes = bytes.len();
                let (s, lossy) = match String::from_utf8(bytes) {
                    Ok(s) => (s, false),
                    Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
                };
                let b = Buffer::from_string(s);
                let mut msg = format!("\"{name}\" {}L, {}B", b.line_count(), nbytes);
                if b.crlf {
                    msg.push_str(" [dos]");
                }
                if lossy {
                    msg.push_str(" [invalid UTF-8 replaced]");
                }
                (b, msg)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                (Buffer::empty(), format!("\"{name}\" [New]"))
            }
            Err(e) => return Err(e),
        };
        buf.set_filetype(syntax::filetype(path).unwrap_or(""));
        buf.path = Some(path.to_path_buf());
        #[cfg(feature = "gaslight")]
        {
            buf.disk = Some(crate::builtin::gaslight::Disk::new(stamp, buf.text.clone()));
        }
        Ok((buf, msg))
    }

    pub fn display_name(&self) -> String {
        match &self.path {
            Some(p) => p.display().to_string(),
            None => self.scratch_name.clone().unwrap_or_else(|| "[No Name]".to_string()),
        }
    }

    pub fn set_path(&mut self, p: PathBuf) {
        self.set_filetype(syntax::filetype(&p).unwrap_or(""));
        self.path = Some(p);
    }

    /// Set 'filetype', and what follows from it: the language for the
    /// colours, 'commentstring' and the indent options of some types.
    pub fn set_filetype(&mut self, ft: &str) {
        self.opt.filetype = ft.to_string();
        self.opt.commentstring = syntax::commentstring(ft);
        if let Some((ts, sts, sw, et)) = syntax::indent(ft) {
            (self.opt.tabstop, self.opt.softtabstop, self.opt.shiftwidth, self.opt.expandtab) = (ts, sts, sw, et);
        }
        self.lang = syntax::for_filetype(ft);
    }

    pub fn modified(&self) -> bool {
        self.version != self.saved_version || self.crlf != self.saved_crlf
    }

    /// The buffer is what its file holds (just read or written).
    pub fn mark_saved(&mut self) {
        self.saved_version = self.version;
        self.saved_crlf = self.crlf;
    }

    /// Take `new`, its own file read again ('autoread', a Claude Code log
    /// the hook wrote): its text, with no changes. Called inside
    /// `Editor::external_edit_in`, so that it is one undo step.
    pub fn read_again(&mut self, new: Buffer) {
        self.crlf = new.crlf;
        #[cfg(feature = "gaslight")]
        {
            self.disk = new.disk;
        }
        self.set_rope(new.text);
        self.empty = new.empty;
        self.mark_saved();
    }

    // ---- geometry -------------------------------------------------------

    pub fn line_count(&self) -> usize {
        self.text.len_lines()
    }

    pub fn last_line(&self) -> usize {
        self.text.len_lines() - 1
    }

    /// Length of line `l` in chars, excluding the newline. Computed from line
    /// start offsets (O(log n), no slice construction); exact because the rope
    /// only treats `\n` as a line break (ropey built without unicode_lines).
    pub fn line_len(&self, l: usize) -> usize {
        let s = self.text.line_to_char(l);
        if l + 1 < self.text.len_lines() {
            self.text.line_to_char(l + 1) - s - 1
        } else {
            self.text.len_chars() - s
        }
    }

    pub fn line_start(&self, l: usize) -> usize {
        self.text.line_to_char(l)
    }

    /// Char index just past the last char of line `l` (i.e. at its `\n`).
    pub fn line_end(&self, l: usize) -> usize {
        self.line_start(l) + self.line_len(l)
    }

    pub fn line_slice(&self, l: usize) -> RopeSlice<'_> {
        let s = self.line_start(l);
        self.text.slice(s..s + self.line_len(l))
    }

    pub fn line_string(&self, l: usize) -> String {
        self.line_slice(l).to_string()
    }

    /// Line contents without the newline, borrowing when the line is contiguous.
    pub fn line_cow(&self, l: usize) -> std::borrow::Cow<'_, str> {
        let sl = self.line_slice(l);
        match sl.as_str() {
            Some(s) => std::borrow::Cow::Borrowed(s),
            None => std::borrow::Cow::Owned(sl.to_string()),
        }
    }

    pub fn pos_to_idx(&self, p: Pos) -> usize {
        let line = p.line.min(self.last_line());
        self.line_start(line) + p.col.min(self.line_len(line))
    }

    pub fn idx_to_pos(&self, i: usize) -> Pos {
        let i = i.min(self.text.len_chars());
        let line = self.text.char_to_line(i);
        Pos::new(line, i - self.line_start(line))
    }

    pub fn char_at(&self, p: Pos) -> Option<char> {
        if p.line >= self.line_count() || p.col >= self.line_len(p.line) {
            None
        } else {
            Some(self.text.char(self.line_start(p.line) + p.col))
        }
    }

    pub fn first_non_blank(&self, l: usize) -> usize {
        self.line_slice(l)
            .chars()
            .position(|c| c != ' ' && c != '\t')
            .unwrap_or_else(|| self.line_len(l))
    }

    pub fn leading_ws(&self, l: usize) -> String {
        self.line_slice(l)
            .chars()
            .take_while(|&c| c == ' ' || c == '\t')
            .collect()
    }

    pub fn is_blank_line(&self, l: usize) -> bool {
        self.line_len(l) == 0
    }

    /// Empty or only blanks (Vim's `linewhite()`, for `ip` / `ap`).
    pub fn is_white_line(&self, l: usize) -> bool {
        self.line_slice(l).chars().all(|c| c == ' ' || c == '\t')
    }

    /// Display column at which char `col` of `line` starts.
    pub fn display_col(&self, line: usize, col: usize, ts: usize) -> usize {
        let mut d = 0;
        for c in self.line_slice(line).chars().take(col) {
            d += char_width(c, d, ts);
        }
        d
    }

    /// Char column covering display column `target` (line length if beyond).
    pub fn col_for_display(&self, line: usize, target: usize, ts: usize) -> usize {
        let mut d = 0;
        for (i, c) in self.line_slice(line).chars().enumerate() {
            let w = char_width(c, d, ts);
            if d + w > target {
                return i;
            }
            d += w;
        }
        self.line_len(line)
    }

    /// Effective desired column for vertical motions.
    pub fn want(&self, ts: usize) -> usize {
        if self.want_dirty {
            self.display_col(self.cursor.line, self.cursor.col, ts)
        } else {
            self.want_col
        }
    }

    // ---- editing --------------------------------------------------------

    fn bump(&mut self) {
        self.version = next_version();
    }

    /// Make the next undo step without changing the text, as Vim does for
    /// a change that changed nothing (`x` on an empty line). An unmodified
    /// buffer stays unmodified.
    pub fn touch(&mut self) {
        let saved = !self.modified();
        self.bump();
        if saved {
            self.saved_version = self.version;
        }
    }

    /// Record replacing chars `r` with `s` (call before changing the text),
    /// and move the marks with it.
    fn log_change(&mut self, r: &Range<usize>, s: &str) {
        let start = self.idx_to_pos(r.start);
        let end = if r.end == r.start { start } else { self.idx_to_pos(r.end) };
        // The change list (#40) gets its entry after the marks moved (Vim).
        #[cfg(feature = "brainfog")]
        let (at, typed) = crate::builtin::brainfog::place(self, r, start, end, s);
        self.log_moves(s, start, end);
        #[cfg(feature = "brainfog")]
        self.changelist.note(at, typed, crate::builtin::brainfog::cols(self));
    }

    /// Nothing follows the edits: no log for other windows, no marks, no
    /// change list (#40), no lines seen (#41).
    fn unfollowed(&self) -> bool {
        let none = self.changes.is_none() && self.marks.is_empty();
        #[cfg(feature = "brainfog")]
        let none = none && self.changelist.list.is_empty();
        #[cfg(feature = "fogofwar")]
        let none = none && self.war.is_none();
        none
    }

    fn log_moves(&mut self, s: &str, start: Pos, end: Pos) {
        if self.unfollowed() {
            return;
        }
        let new_end = match s.rfind('\n') {
            None => Pos::new(start.line, start.col + s.chars().count()),
            Some(i) => Pos::new(start.line + s.bytes().filter(|&c| c == b'\n').count(), s[i + 1..].chars().count()),
        };
        // Lines `start.line..=end.line` merge into one. The first survives if
        // it keeps text before the deletion, or if the deletion runs to the
        // end of a non-empty last line (`dd` on the last line). Otherwise
        // whole lines went (`dd` elsewhere: `(k, 0)..(k + 1, 0)`), and the
        // last one survives.
        let ngone = end.line - start.line;
        let first_survives = start.col > 0 || (end.col > 0 && end.col == self.line_len(end.line));
        let gone = if first_survives { start.line + 1 } else { start.line };
        let split = std::mem::take(&mut self.breaking);
        #[cfg(feature = "fogofwar")]
        {
            // Lines put after the end of the first one leave it as it was.
            let lead = self.war.is_some() && start == end && s.starts_with('\n') && start.col == self.line_len(start.line);
            if let Some(w) = &mut self.war {
                let (at, old, new) = crate::builtin::fogofwar::touched((start.line, start.col), (end.line, end.col), (new_end.line, new_end.col), lead);
                w.changed(at, old, new);
            }
        }
        self.log(Change { start, end, new_end, gone, ngone, split, whole: false });
    }

    fn log(&mut self, c: Change) {
        #[cfg(feature = "brainfog")]
        self.changelist.shift(&c);
        self.marks.retain(|&m, p| match c.shift_mark(*p, mark_deletes(m)) {
            Some(q) => {
                *p = q;
                true
            }
            None => false,
        });
        if let Some(log) = &mut self.changes {
            log.push(Some(c));
        }
    }

    /// Record replacing the whole text with `new` (undo, `:s`, `:e!`), as
    /// the lines that differ: lines changed in place keep their marks, as
    /// in Vim, and runs of lines that grew or shrank are taken as removed
    /// and added. A large difference is one run.
    fn log_whole(&mut self, new: &Rope) {
        if self.unfollowed() {
            return;
        }
        for (a0, a1, b0, b1) in line_changes(&self.text, new, 200) {
            #[cfg(feature = "fogofwar")]
            if let Some(w) = &mut self.war {
                w.changed(b0, a1 - a0, b1 - b0);
            }
            if a1 - a0 == b1 - b0 {
                continue;
            }
            // In the text as it is by now (the runs before are applied).
            let (s, e) = (Pos::new(b0, 0), Pos::new(b0 + a1 - a0, 0));
            self.log(Change { start: s, end: e, new_end: Pos::new(b1, 0), gone: b0, ngone: a1 - a0, split: false, whole: true });
        }
    }

    /// Move the fog marks with the change of chars `r` into `n` chars. A
    /// mark before it stays, one after it shifts, and one it overlaps grows
    /// to cover it. A change right next to a mark does not grow it (someone
    /// typing just after an agent's edit is not in the fog).
    fn fog_follow(&mut self, r: &Range<usize>, n: usize) {
        if self.fog.is_empty() {
            return;
        }
        let delta = n as isize - (r.end - r.start) as isize;
        let shift = |x: usize| (x as isize + delta) as usize;
        for m in &mut self.fog {
            if m.end <= r.start {
                continue;
            }
            if m.start >= r.end {
                *m = shift(m.start)..shift(m.end);
                continue;
            }
            let end = if m.end > r.end { shift(m.end) } else { r.start + n };
            m.start = m.start.min(r.start);
            m.end = end.max(m.start);
        }
    }

    /// Mark chars `r` (as they are now) as changed from outside, under the
    /// deep fog. An empty range marks the place of a deletion.
    pub fn fog_mark(&mut self, r: Range<usize>) {
        if self.fog_base.is_some() {
            self.fog.push(r);
        }
    }

    /// The lines with fog marks on them, as ranges `(first, last)`.
    pub fn fog_spans(&self) -> Vec<(usize, usize)> {
        let len = self.text.len_chars();
        self.fog
            .iter()
            .map(|m| {
                let (s, e) = (m.start.min(len), m.end.min(len));
                let a = self.text.char_to_line(s);
                (a, if e > s { self.text.char_to_line(e - 1) } else { a })
            })
            .collect()
    }

    pub fn insert(&mut self, idx: usize, s: &str) {
        if s.is_empty() {
            return;
        }
        self.fog_follow(&(idx..idx), s.chars().count());
        self.log_change(&(idx..idx), s);
        self.text.insert(idx, s);
        self.empty = false;
        self.bump();
    }

    pub fn remove(&mut self, r: Range<usize>) {
        if r.start >= r.end {
            return;
        }
        self.fog_follow(&r, 0);
        self.log_change(&r, "");
        self.text.remove(r);
        self.bump();
    }

    pub fn replace(&mut self, r: Range<usize>, s: &str) {
        self.fog_follow(&r, s.chars().count());
        self.log_change(&r, s);
        let start = r.start;
        if r.start < r.end {
            self.text.remove(r);
        }
        if !s.is_empty() {
            self.text.insert(start, s);
            self.empty = false;
        }
        self.bump();
    }

    /// Replace the whole contents (keeps undo history: caller snapshots).
    pub fn set_text(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n");
        let s = s.strip_suffix('\n').unwrap_or(&s);
        self.empty = s.is_empty();
        self.set_rope(Rope::from_str(s));
    }

    pub fn set_rope(&mut self, r: Rope) {
        #[cfg(feature = "brainfog")]
        let first = first_diff_line(&self.text, &r);
        self.log_whole(&r);
        self.text = r;
        self.bump();
        // Neovim's `:s` and the like report the first line they changed.
        #[cfg(feature = "brainfog")]
        if let Some(l) = first {
            self.changelist.note(Pos::new(l, 0), None, crate::builtin::brainfog::cols(self));
        }
    }

    // ---- undo -----------------------------------------------------------

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            version: self.version,
            empty: self.empty,
            fog: self.fog.clone(),
            marks: self.marks.iter().filter(|(c, _)| c.is_ascii_lowercase()).map(|(&c, &p)| (c, p)).collect(),
        }
    }

    /// Record the change from `before` to the buffer as it is now.
    pub fn push_undo(&mut self, before: Snapshot) {
        let after = self.snapshot();
        self.undo.push(before, after);
        #[cfg(feature = "brainfog")]
        self.changelist.ended();
    }

    pub fn undo(&mut self) -> bool {
        self.undo_step(Step::Undo)
    }

    pub fn redo(&mut self) -> bool {
        self.undo_step(Step::Redo(None))
    }

    /// One step in the undo tree. Afterwards `cursor` is where it was
    /// before the change undone or redone (see `Editor::undo_do`).
    pub fn undo_step(&mut self, step: Step) -> bool {
        // A change nothing recorded yet is a state of its own.
        let now = self.snapshot();
        let marks = now.marks.clone();
        self.undo.sync(now);
        match self.undo.step(step, marks) {
            Some(s) => {
                self.restore(s);
                true
            }
            None => false,
        }
    }

    /// Write the undo tree to `path` ('undofile'), replacing the file whole.
    pub fn save_undo(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        // Never replace a file that is not ours (an 'undodir' shared with
        // Neovim holds its undo files under the same names).
        if let Ok(mut f) = fs::File::open(path) {
            let mut magic = [0u8; 8];
            if f.read_exact(&mut magic).is_err() || magic != undo::MAGIC[..8] {
                return Err(io::Error::other("not a kiri undo file"));
            }
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        let res = (|| {
            let mut w = BufWriter::new(fs::File::create(&tmp)?);
            self.undo.write(&mut w, &self.text, self.empty)?;
            w.flush()?;
            fs::rename(&tmp, path)
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        res
    }

    /// Take the undo tree from `path` if it was written for this text.
    pub fn load_undo(&mut self, path: &Path) -> bool {
        let Ok(f) = fs::File::open(path) else { return false };
        match UndoTree::read(&mut io::BufReader::new(f), &self.text, self.empty, self.version, next_version) {
            Some(t) => {
                self.undo = t;
                true
            }
            None => false,
        }
    }

    /// Where this buffer's undo file goes under `dir`.
    pub fn undo_file(&self, dir: &Path) -> Option<PathBuf> {
        self.path.as_deref().map(|p| undo::file_for(dir, p))
    }

    fn restore(&mut self, s: Snapshot) {
        #[cfg(feature = "brainfog")]
        let first = first_diff_line(&self.text, &s.text);
        self.log_whole(&s.text);
        #[cfg(feature = "brainfog")]
        if let Some(l) = first {
            self.changelist.undone(l, crate::builtin::brainfog::cols(self));
        }
        // The marks the undone (or redone) change began with come back.
        for (c, p) in s.marks {
            self.marks.insert(c, p);
        }
        self.text = s.text;
        self.version = s.version;
        self.cursor = s.cursor;
        self.empty = s.empty;
        if self.fog_base.is_some() {
            self.fog = s.fog;
        }
    }

    // ---- saving ---------------------------------------------------------

    fn write_contents<W: Write>(&self, w: &mut W) -> io::Result<usize> {
        let mut n = 0;
        for chunk in self.text.chunks() {
            if self.crlf {
                let c = chunk.replace('\n', "\r\n");
                w.write_all(c.as_bytes())?;
                n += c.len();
            } else {
                w.write_all(chunk.as_bytes())?;
                n += chunk.len();
            }
        }
        if !(self.empty && self.text.len_chars() == 0) {
            let eol: &[u8] = if self.crlf { b"\r\n" } else { b"\n" };
            w.write_all(eol)?;
            n += eol.len();
        }
        Ok(n)
    }

    /// Write to `path` atomically (temp file + rename), following symlinks and
    /// preserving permissions. Falls back to an in-place write when the
    /// directory is not writable. Returns bytes written.
    pub fn write_to(&self, path: &Path) -> io::Result<usize> {
        let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let dir = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let fname = target
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        let tmp = dir.join(format!(".{fname}.kiri~{}", std::process::id()));
        match fs::File::create(&tmp) {
            Ok(f) => {
                let res = (|| {
                    let mut w = BufWriter::with_capacity(1 << 16, f);
                    let n = self.write_contents(&mut w)?;
                    let f = w.into_inner().map_err(|e| e.into_error())?;
                    f.sync_all()?;
                    if let Ok(meta) = fs::metadata(&target) {
                        fs::set_permissions(&tmp, meta.permissions())?;
                    }
                    fs::rename(&tmp, &target)?;
                    Ok(n)
                })();
                if res.is_err() {
                    let _ = fs::remove_file(&tmp);
                }
                res
            }
            Err(_) => {
                let f = fs::File::create(&target)?;
                let mut w = BufWriter::with_capacity(1 << 16, f);
                let n = self.write_contents(&mut w)?;
                w.flush()?;
                Ok(n)
            }
        }
    }

    pub fn contents(&self) -> String {
        let mut v = Vec::new();
        let _ = self.write_contents(&mut v);
        String::from_utf8(v).unwrap_or_default()
    }
}

/// Past this many lines between the alike ends, `line_changes` gives one run.
const MAX_LINE_DIFF: usize = 20_000;

/// The runs of lines that differ between two texts, as `(a0, a1, b0,
/// b1)`: `a`'s lines `a0..a1` became `b`'s lines `b0..b1`. The alike lines
/// at both ends are compared in the ropes; only the middle is copied out.
pub fn line_changes(a: &Rope, b: &Rope, max_d: usize) -> Vec<(usize, usize, usize, usize)> {
    let (n, m) = (a.len_lines(), b.len_lines());
    fn line(r: &Rope, i: usize) -> ropey::RopeSlice<'_> {
        let l = r.line(i);
        let k = l.len_chars();
        if k > 0 && l.char(k - 1) == '\n' {
            l.slice(..k - 1)
        } else {
            l
        }
    }
    let mut pre = 0;
    while pre < n && pre < m && line(a, pre) == line(b, pre) {
        pre += 1;
    }
    let mut suf = 0;
    while suf < n - pre && suf < m - pre && line(a, n - 1 - suf) == line(b, m - 1 - suf) {
        suf += 1;
    }
    if pre == n && pre == m {
        return Vec::new();
    }
    // Many lines between the alike ends (`:%s` over a large file): one run,
    // without copying them out to compare.
    if n - pre - suf > MAX_LINE_DIFF || m - pre - suf > MAX_LINE_DIFF {
        return vec![(pre, n - suf, pre, m - suf)];
    }
    let mid = |r: &Rope, len: usize| (pre..len - suf).map(|i| line(r, i).to_string()).collect::<Vec<_>>();
    crate::diff::diff_limited(&mid(a, n), &mid(b, m), max_d).into_iter().map(|c| (c.a0 + pre, c.a1 + pre, c.b0 + pre, c.b1 + pre)).collect()
}

/// Proofs for the Kani model checker (#156): `cargo kani --harness change`.
/// They hold for every change `Buffer` makes (`log_moves`, `log_whole`)
/// and every position: with no loops in `shift`, the solver takes any
/// line and column (below a quarter of `usize`, so that adding two never
/// overflows), not only small ones.
#[cfg(kani)]
mod proofs {
    use super::{Change, Pos};

    fn any_index() -> usize {
        kani::any_where(|&x| x < usize::MAX / 4)
    }

    fn any_pos() -> Pos {
        Pos::new(any_index(), any_index())
    }

    /// A change as `log_moves` or `log_whole` makes it: text from `start`
    /// to `end` replaced by text that ends at `new_end`, the lines between
    /// `start` and `end` merged, whole lines starting at `gone`.
    fn any_change() -> Change {
        let (start, end, new_end) = (any_pos(), any_pos(), any_pos());
        kani::assume(start <= end && start <= new_end);
        let whole: bool = kani::any();
        if whole {
            kani::assume(start.col == 0 && end.col == 0 && new_end.col == 0);
        }
        let gone = if !whole && kani::any() { start.line + 1 } else { start.line };
        Change { start, end, new_end, gone, ngone: end.line - start.line, split: !whole && kani::any(), whole }
    }

    fn inside(c: &Change, p: Pos) -> bool {
        c.start <= p && p < c.end
    }

    /// An edit inside one line moves no position and no mark (Vim's
    /// `mark_adjust`).
    #[kani::proof]
    fn change_in_a_line_moves_nothing() {
        let (c, p) = (any_change(), any_pos());
        kani::assume(c.start.line == c.end.line && c.end.line == c.new_end.line);
        assert_eq!(c.shift(p), p);
        assert_eq!(c.shift_mark(p, kani::any()), Some(p));
    }

    /// Positions before the change stay where they are.
    #[kani::proof]
    fn change_leaves_what_is_before() {
        let (c, p) = (any_change(), any_pos());
        kani::assume(p < c.start);
        assert_eq!(c.shift(p), p);
        assert_eq!(c.shift_mark(p, kani::any()), Some(p));
    }

    /// Positions outside the text taken away keep their order, so marks,
    /// cursors and the jump list never cross; one after the change ends up
    /// after the new text.
    #[kani::proof]
    fn change_keeps_the_order() {
        let (c, p, q) = (any_change(), any_pos(), any_pos());
        kani::assume(p <= q && !inside(&c, p) && !inside(&c, q));
        assert!(c.shift(p) <= c.shift(q));
        let d = kani::any();
        let (mp, mq) = (c.shift_mark(p, d), c.shift_mark(q, d));
        assert!(mp.is_some() && mq.is_some() && mp <= mq);
        let in_line = c.start.line == c.end.line && c.end.line == c.new_end.line;
        if p >= c.end && !in_line {
            assert!(c.shift(p) >= c.new_end);
        }
    }

    /// A mark is deleted only when its line went, and only a lowercase
    /// mark or `''` (`deletes`); the others always find a place.
    #[kani::proof]
    fn change_deletes_only_marks_on_lines_gone() {
        let (c, p) = (any_change(), any_pos());
        assert!(c.shift_mark(p, false).is_some());
        if c.shift_mark(p, true).is_none() {
            assert!(c.gone <= p.line && p.line < c.gone + c.ngone);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_newline_and_crlf() {
        let b = Buffer::from_text("a\r\nb\r\n");
        assert!(b.crlf);
        assert_eq!(b.line_count(), 2);
        assert_eq!(b.line_string(1), "b");
        assert_eq!(b.contents(), "a\r\nb\r\n");
        let e = Buffer::from_text("");
        assert_eq!(e.line_count(), 1);
        assert_eq!(e.contents(), "");
        let one = Buffer::from_text("\n");
        assert_eq!(one.line_count(), 1);
        assert_eq!(one.contents(), "\n");
    }

    #[test]
    fn stream_load_matches_from_text() {
        let dir = std::env::temp_dir().join(format!("kiri-load-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.txt");
        // Large enough to span many 64 KiB pieces, with multi-byte chars and CRLF.
        let body: String = (0..20_000).map(|i| format!("行{i} äöü\r\n")).collect();
        for text in [body.as_str(), "", "\n", "a", "a\nb\n", "x\r\ny\r\n"] {
            fs::write(&p, text).unwrap();
            let (b, _) = Buffer::open(&p).unwrap();
            let r = Buffer::from_text(text);
            assert_eq!(b.text, r.text);
            assert_eq!((b.crlf, b.empty), (r.crlf, r.empty));
            assert_eq!(b.contents(), r.contents());
        }
        fs::write(&p, b"ok\xff\n").unwrap();
        let (b, msg) = Buffer::open(&p).unwrap();
        assert!(msg.contains("invalid UTF-8"));
        assert_eq!(b.line_string(0), "ok\u{fffd}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn line_len_ignores_other_breaks() {
        // \r, \u{2028} etc. are ordinary chars, not line breaks.
        let b = Buffer::from_text("a\rb\u{2028}c\nxy");
        assert_eq!(b.line_count(), 2);
        assert_eq!(b.line_len(0), 5);
        assert_eq!(b.line_len(1), 2);
    }

    #[test]
    fn fog_marks_follow_the_text() {
        let mut b = Buffer::from_text("aaa\nbbb\nccc\nddd");
        b.fog_base = Some((b.text.clone(), false));
        b.replace(4..7, "BBB");
        b.fog_mark(4..7);
        let lines = |b: &Buffer| -> Vec<bool> { (0..b.line_count()).map(|l| b.fog_spans().iter().any(|&(a, z)| a <= l && l <= z)).collect() };
        assert_eq!(lines(&b), [false, true, false, false]);
        // Lines added above move it; typing right after it does not grow it.
        b.insert(0, "new\n");
        assert_eq!(lines(&b), [false, false, true, false, false]);
        b.insert(11, "x");
        assert_eq!((b.fog.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>(), lines(&b)), (vec![(8, 11)], vec![false, false, true, false, false]));
        // A change inside it keeps it whole; deleting it leaves a mark of
        // nothing where it was, still on its line.
        b.replace(9..10, "zz");
        assert_eq!((b.fog[0].start, b.fog[0].end, b.fog.len()), (8, 12, 1));
        b.remove(8..12);
        assert_eq!((b.fog.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>(), lines(&b)), (vec![(8, 8)], vec![false, false, true, false, false]));
        // Undo takes the marks back with the text.
        let snap = b.snapshot();
        b.insert(0, "x");
        b.fog.clear();
        b.restore(snap);
        assert_eq!((b.fog[0].start, b.fog[0].end, b.fog.len()), (8, 8, 1));
        // Outside the fog nothing is marked.
        let mut c = Buffer::from_text("a");
        c.fog_mark(0..1);
        assert!(c.fog.is_empty());
    }

    #[test]
    fn widths() {
        let b = Buffer::from_text("\tあいa");
        assert_eq!(b.display_col(0, 1, 8), 8);
        assert_eq!(b.display_col(0, 3, 8), 12);
        assert_eq!(b.col_for_display(0, 9, 8), 1);
        assert_eq!(b.col_for_display(0, 10, 8), 2);
        // Block elements take one cell (the Neovim setup this replaces
        // needed `setcellwidths()` for that).
        for c in '\u{2588}'..='\u{258f}' {
            assert_eq!(char_width(c, 0, 8), 1, "{c}");
        }
    }

    #[test]
    fn change_shifts_positions() {
        let mut b = Buffer::from_text("aaa\nbbb\nccc\nddd");
        b.changes = Some(Vec::new());
        b.remove(b.line_start(1)..b.line_start(2)); // dd on "bbb"
        b.insert(b.line_start(0), "new\n"); // O above "aaa"
        b.insert(1, "xy"); // typing inside a line
        b.replace(b.line_end(2) - 1..b.line_start(3) + 1, "C\nD"); // "cc[c\nd]dd"
        let log: Vec<Change> = b.changes.take().unwrap().into_iter().map(Option::unwrap).collect();
        let shift = |p: Pos| log.iter().fold(p, |p, c| c.shift(p));
        assert_eq!(shift(Pos::new(0, 1)), Pos::new(1, 1)); // "aaa" moved down
        assert_eq!(shift(Pos::new(1, 2)), Pos::new(1, 0)); // deleted line: line before it
        assert_eq!(shift(Pos::new(2, 1)), Pos::new(2, 1)); // "ccc"
        assert_eq!(shift(Pos::new(3, 2)), Pos::new(3, 2)); // "ddd" -> "Ddd"
        assert_eq!(b.contents(), "nxyew\naaa\nccC\nDdd\n");
        // Deleting the last line: positions on it go to the start of the
        // line before (Vim), not to where the deletion starts.
        let mut b = Buffer::from_text("aaa\nbbb");
        b.changes = Some(Vec::new());
        b.remove(b.line_end(0)..b.line_end(1));
        let c = b.changes.take().unwrap()[0].unwrap();
        assert_eq!(c.shift(Pos::new(1, 2)), Pos::new(0, 0));
        assert_eq!(c.shift(Pos::new(0, 2)), Pos::new(0, 2));
        // `dd` on a line followed by an empty one removes that line.
        let mut b = Buffer::from_text("aaa\nbbb\n\nccc");
        b.changes = Some(Vec::new());
        b.remove(b.line_start(1)..b.line_start(2));
        let c = b.changes.take().unwrap()[0].unwrap();
        assert_eq!(c.shift(Pos::new(1, 1)), Pos::new(0, 0));
        assert_eq!(c.shift(Pos::new(2, 0)), Pos::new(1, 0));
    }

    #[test]
    fn diff_line() {
        let a = Rope::from_str(&"line\n".repeat(5000));
        let mut b = a.clone();
        assert_eq!(first_diff_line(&a, &b), None);
        b.insert(b.line_to_char(4321) + 2, "x");
        assert_eq!(first_diff_line(&a, &b), Some(4321));
        b.remove(b.len_chars() - 1..b.len_chars());
        assert_eq!(first_diff_line(&a, &b.slice(..b.line_to_char(4000)).into()), Some(4000));
        // "ab" vs "ab\ncd": line 0 is the same in both.
        assert_eq!(first_diff_line(&Rope::from_str("ab"), &Rope::from_str("ab\ncd")), Some(1));
        assert_eq!(first_diff_line(&Rope::from_str("ab\ncd"), &Rope::from_str("ab")), Some(1));
        assert_eq!(first_diff_line(&Rope::from_str("ab\ncd"), &Rope::from_str("abx\ncd")), Some(0));
    }

    #[test]
    fn undo_redo() {
        let mut b = Buffer::from_text("abc");
        let s = b.snapshot();
        b.insert(0, "x");
        b.push_undo(s);
        assert!(b.modified());
        assert!(b.undo());
        assert!(!b.modified());
        assert!(b.redo());
        assert_eq!(b.line_string(0), "xabc");
    }
}
