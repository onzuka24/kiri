//! A buffer that lists a directory (#14), in place of netrw and nvim-tree.
//!
//! `:e {dir}`, `:Explore` and `kiri {dir}` show a listing in the window,
//! `:Lexplore` keeps one in a narrow window on the left. A listing is a
//! buffer without a file whose line `i` is entry `i` (directories first,
//! with a `/`). Its keys act only there: kiri has no buffer-local mappings,
//! so `Editor::normal_key` asks `explorer_key` before the parser. The file
//! system is read when a listing is made or `R` is typed: no thread, no
//! watching, nothing at start-up.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::buffer::Pos;
use crate::editor::{same_file, CmdKind, Editor, Want};
use crate::key::{Builtin, Key};
use crate::undo::UndoTree;
use crate::window::{View, Window};

/// Width of the `:Lexplore` window, in text cells.
const SIDE_WIDTH: usize = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

impl Entry {
    fn line(&self) -> String {
        // A line break in a name would break "one line, one entry".
        let name = self.name.replace('\n', "?");
        if self.dir {
            name + "/"
        } else {
            name
        }
    }
}

/// A buffer that shows a directory.
struct Listing {
    /// The buffer's id (indices into `Editor::bufs` move when one goes).
    buf: usize,
    dir: PathBuf,
    entries: Vec<Entry>,
}

/// What the prompt on the command line asks for.
enum Ask {
    NewFile(PathBuf),
    NewDir(PathBuf),
    Rename(PathBuf),
    /// A yes / no question: one key answers it.
    Delete(Vec<PathBuf>),
}

/// The state of the feature: empty until a listing is first made.
#[derive(Default)]
pub struct Explorer {
    listings: Vec<Listing>,
    /// `gh`: dot files are listed too.
    hidden: bool,
    /// `c`, `J`, `K`: the marked entries, by full path (they stay when a
    /// listing moves to another directory).
    marks: Vec<PathBuf>,
    /// `y`: what `p` copies.
    copied: Vec<PathBuf>,
    /// The window of `:Lexplore`.
    side: Option<usize>,
    ask: Option<(String, Ask)>,
}

impl Explorer {
    fn find(&self, buf: usize) -> Option<&Listing> {
        self.listings.iter().find(|l| l.buf == buf)
    }

    /// The text before the answer on the command line.
    pub fn prompt(&self) -> &str {
        self.ask.as_ref().map_or("", |(p, _)| p)
    }

    /// For drawing buffer `buf` (by id): per line, whether the entry is a
    /// directory and whether it is marked. Empty if it is not a listing.
    pub fn line_kinds(&self, buf: usize) -> Vec<(bool, bool)> {
        let Some(l) = self.find(buf) else { return Vec::new() };
        l.entries.iter().map(|e| (e.dir, !self.marks.is_empty() && self.marks.contains(&l.dir.join(&e.name)))).collect()
    }
}

/// The entries of `dir`: directories first, then files, each by name. A
/// symbolic link to a directory counts as a directory.
pub fn read_dir(dir: &Path, hidden: bool) -> io::Result<Vec<Entry>> {
    let mut v: Vec<Entry> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|e| Entry { name: e.file_name().to_string_lossy().into_owned(), dir: e.path().is_dir() })
        .filter(|e| hidden || !e.name.starts_with('.'))
        .collect();
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
    Ok(v)
}

/// A directory as the status line names it: `~` for the home directory,
/// a `/` at the end.
fn shown(dir: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| !h.as_os_str().is_empty());
    let s = match home.and_then(|h| dir.strip_prefix(&h).ok().map(|r| Path::new("~").join(r))) {
        Some(p) => p.display().to_string(),
        None => dir.display().to_string(),
    };
    if s.ends_with('/') {
        s
    } else {
        s + "/"
    }
}

fn count(n: usize) -> String {
    if n == 1 {
        "1 entry".into()
    } else {
        format!("{n} entries")
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Where a copy of `name` goes in `dir`: the name itself if it is free,
/// else "a copy.txt", "a copy 2.txt", ...
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let free = |p: &PathBuf| fs::symlink_metadata(p).is_err();
    let p = dir.join(name);
    if free(&p) {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    (1..).map(|n| dir.join(if n == 1 { format!("{stem} copy{ext}") } else { format!("{stem} copy {n}{ext}") })).find(free).expect("a free name")
}

/// Copy `from` to `to` (which does not exist): a file, a directory with
/// all it holds, or a symbolic link as a link.
fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(fs::read_link(from)?, to);
        #[cfg(not(unix))]
        let made = fs::copy(from, to).map(|_| ());
        return made;
    }
    if meta.is_dir() {
        fs::create_dir(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy_entry(&e.path(), &to.join(e.file_name()))?;
        }
        return Ok(());
    }
    fs::copy(from, to).map(|_| ())
}

/// Delete a file, a symbolic link (not what it points to), or a directory
/// with all it holds.
fn remove_entry(p: &Path) -> io::Result<()> {
    if fs::symlink_metadata(p)?.is_dir() {
        fs::remove_dir_all(p)
    } else {
        fs::remove_file(p)
    }
}

fn io_err(p: &Path, e: io::Error) -> String {
    format!("\"{}\": {e}", p.display())
}

impl Editor {
    /// The current buffer's listing.
    fn listing(&self) -> Option<&Listing> {
        self.explorer.find(self.buf().id)
    }

    /// The entry under the cursor, as a full path, and whether it is a
    /// directory.
    pub(crate) fn entry_here(&self) -> Option<(PathBuf, bool)> {
        let l = self.listing()?;
        let e = l.entries.get(self.buf().cursor.line)?;
        Some((l.dir.join(&e.name), e.dir))
    }

    /// What `y` and `d` act on: the marked entries, else the one under the
    /// cursor.
    fn targets(&self) -> Vec<PathBuf> {
        if self.explorer.marks.is_empty() {
            self.entry_here().map(|(p, _)| p).into_iter().collect()
        } else {
            self.explorer.marks.clone()
        }
    }

    /// The window of `:Lexplore`, if it is still there and still a listing.
    fn side_win(&self) -> Option<usize> {
        let id = self.explorer.side?;
        let bi = if id == self.win { self.cur } else { self.wins.iter().find(|w| w.id == id)?.buf };
        self.explorer.find(self.bufs.get(bi)?.id).map(|_| id)
    }

    /// Show a listing of `dir` in the active window, the cursor on `focus`
    /// (a name in it). A listing shown here and nowhere else moves to the
    /// directory; else a hidden listing of it is shown again, or a new one
    /// made.
    pub fn explore(&mut self, dir: &Path, focus: Option<&str>) -> Result<(), String> {
        let dir = fs::canonicalize(dir).map_err(|e| io_err(dir, e))?;
        let entries = read_dir(&dir, self.explorer.hidden).map_err(|e| io_err(&dir, e))?;
        // Moving a listing is not a change to undo (`run_ex` would record one).
        self.undo_managed = true;
        let bi = if self.listing().is_some() && !self.shown_elsewhere(self.cur) {
            self.cur
        } else if let Some(i) = (0..self.bufs.len()).find(|&i| i != self.cur && !self.shown_elsewhere(i) && self.explorer.find(self.bufs[i].id).is_some_and(|l| l.dir == dir)) {
            self.switch_buffer(i);
            i
        } else {
            let b = self.empty_buffer();
            let c = self.buf();
            if c.path.is_none() && c.scratch_name.is_none() && !c.modified() && c.text.len_chars() == 0 && !self.shown_elsewhere(self.cur) {
                self.bufs[self.cur] = b;
            } else {
                self.bufs.push(b);
                self.switch_buffer(self.bufs.len() - 1);
            }
            self.cur
        };
        self.fill(bi, dir, entries, focus);
        Ok(())
    }

    /// Make buffer `bi` the listing of `dir`. The active window's cursor
    /// goes to `focus`, or stays on the entry it was on.
    fn fill(&mut self, bi: usize, dir: PathBuf, entries: Vec<Entry>, focus: Option<&str>) {
        let id = self.bufs[bi].id;
        let same = self.explorer.find(id).filter(|l| l.dir == dir);
        let was = same.and_then(|l| l.entries.get(self.bufs[bi].cursor.line)).map(|e| e.name.clone());
        let stay = same.is_some();
        let line = focus.map(str::to_string).or(was).and_then(|n| entries.iter().position(|e| e.name == n));
        let text: Vec<String> = entries.iter().map(Entry::line).collect();
        let b = &mut self.bufs[bi];
        b.set_text(&text.join("\n"));
        // Nothing to undo, and nothing to write.
        b.undo = UndoTree::default();
        b.mark_saved();
        b.scratch_name = Some(shown(&dir));
        // Not a file either for the deep fog: it is never in its diff.
        if b.fog_base.is_some() {
            b.fog_base = Some((b.text.clone(), b.empty));
        }
        if bi == self.cur {
            let l = line.unwrap_or(if stay { b.cursor.line } else { 0 }).min(b.last_line());
            b.cursor = Pos::new(l, 0);
            if !stay {
                (b.top, b.left, b.skip) = (0, 0, 0);
            }
        }
        let ids: Vec<usize> = self.bufs.iter().map(|b| b.id).collect();
        let ls = &mut self.explorer.listings;
        ls.retain(|l| l.buf != id && ids.contains(&l.buf));
        ls.push(Listing { buf: id, dir, entries });
    }

    /// Read every listing again (the file system changed), each keeping
    /// its cursor on the same entry. The current one's goes to `focus`.
    fn refresh_listings(&mut self, focus: Option<&str>) {
        for bi in 0..self.bufs.len() {
            let Some(dir) = self.explorer.find(self.bufs[bi].id).map(|l| l.dir.clone()) else { continue };
            // A directory that went away keeps its last listing.
            if let Ok(entries) = read_dir(&dir, self.explorer.hidden) {
                self.fill(bi, dir, entries, focus.filter(|_| bi == self.cur));
            }
        }
    }

    /// The directory of the current buffer and the name of its file: a
    /// listing's own directory, else the file's, else the working one.
    fn origin(&self) -> (PathBuf, Option<String>) {
        if let Some(l) = self.listing() {
            return (l.dir.clone(), None);
        }
        match &self.buf().path {
            Some(p) => {
                let abs = std::path::absolute(p).unwrap_or_else(|_| p.clone());
                (abs.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf), abs.file_name().map(|n| n.to_string_lossy().into_owned()))
            }
            None => (PathBuf::from("."), None),
        }
    }

    /// `:Explore [dir]`: a listing of `dir`, or of the current file's
    /// directory with the cursor on the file.
    pub(crate) fn ex_explore(&mut self, arg: &str) -> Result<(), String> {
        if !arg.is_empty() {
            return self.explore(Path::new(&crate::ex::expand_tilde(arg)), None);
        }
        let (dir, focus) = self.origin();
        self.explore(&dir, focus.as_deref())
    }

    /// `:Lexplore [dir]`: a listing of `dir` (or the working directory) in
    /// a narrow window on the left; when there is one, it closes.
    pub(crate) fn ex_lexplore(&mut self, arg: &str) -> Result<(), String> {
        self.undo_managed = true;
        if let Some(id) = self.side_win() {
            return self.close_window(id);
        }
        let dir = if arg.is_empty() { ".".to_string() } else { crate::ex::expand_tilde(arg) };
        self.open_side(Path::new(&dir), None)
    }

    /// `<Plug>(kiri-explore-here)`: the `:Lexplore` window, on the
    /// directory of the file being edited with the cursor on the file. In
    /// that window, it closes.
    fn explore_here(&mut self) -> Result<(), String> {
        let side = self.side_win();
        if side == Some(self.win) {
            return self.close_window(self.win);
        }
        let (dir, focus) = self.origin();
        match side {
            Some(id) => {
                self.goto_win(id);
                self.explore(&dir, focus.as_deref())
            }
            None => self.open_side(&dir, focus.as_deref()),
        }
    }

    /// A new window along the whole left edge, with a listing of `dir`.
    fn open_side(&mut self, dir: &Path, focus: Option<&str>) -> Result<(), String> {
        let dir = fs::canonicalize(dir).map_err(|e| io_err(dir, e))?;
        let entries = read_dir(&dir, self.explorer.hidden).map_err(|e| io_err(&dir, e))?;
        let width = SIDE_WIDTH.min(self.layout.size().0 / 3).max(1);
        let id = self.next_win;
        // The separator column is the window's too.
        self.layout.split_edge(id, true, false, width + 1)?;
        self.next_win += 1;
        self.save_view();
        let w = &self.wins[self.win_idx(self.win)];
        let (jumps, alt) = (w.jumps.clone(), w.alt);
        self.bufs.push(self.empty_buffer());
        let bi = self.bufs.len() - 1;
        self.wins.push(Window { id, buf: bi, view: View::default(), jumps, alt, opt: self.set.win.clone(), scb_pos: 0, folds: Default::default() });
        self.prev_win = Some(self.win);
        self.win = id;
        self.load_view();
        self.explorer.side = Some(id);
        self.fill(bi, dir, entries, focus);
        self.sync_layout();
        Ok(())
    }

    /// From the `:Lexplore` window, go where files open: the window used
    /// last, else the first other one. With none, files open in it, and it
    /// is an ordinary window from then on.
    fn leave_side(&mut self) {
        let side = self.win;
        let others: Vec<usize> = self.layout.ids().into_iter().filter(|&w| w != side).collect();
        match self.prev_win.filter(|w| others.contains(w)).or(others.first().copied()) {
            Some(w) => self.goto_win(w),
            None => self.explorer.side = None,
        }
    }

    /// A key in Normal mode: true if the explorer took it. In a listing
    /// its keys are its own (after a count too); `<Plug>(kiri-explore-here)`
    /// works anywhere.
    pub(crate) fn explorer_key(&mut self, key: Key) -> bool {
        if key == Key::Builtin(Builtin::ExploreHere) {
            self.pending.clear();
            if let Err(e) = self.explore_here() {
                self.error(e);
            }
            return true;
        }
        if self.listing().is_none() {
            return false;
        }
        let gh = self.pending == [Key::Char('g')] && key == Key::Char('h');
        let counted = self.pending.iter().all(|k| matches!(k, Key::Char(c) if c.is_ascii_digit()));
        let ours = matches!(key, Key::Enter | Key::Char('-' | 'R' | 'a' | 'A' | 'r' | 'd' | 'y' | 'p' | 'c' | 'x' | 'J' | 'K' | 'o' | 'O'));
        if !gh && !(counted && ours) {
            return false;
        }
        let n = self.pending.iter().filter_map(|k| if let Key::Char(c) = k { c.to_digit(10) } else { None }).fold(0usize, |a, d| a.saturating_mul(10).saturating_add(d as usize));
        self.pending.clear();
        self.want = Want::Update;
        let res = match key {
            _ if gh => {
                self.explorer.hidden = !self.explorer.hidden;
                self.refresh_listings(None);
                self.info(if self.explorer.hidden { "dot files shown" } else { "dot files hidden" });
                Ok(())
            }
            Key::Enter | Key::Char('o') => self.open_entry(false),
            Key::Char('O') => self.open_entry(true),
            Key::Char('-') => self.explore_parent(),
            Key::Char('R') => {
                self.refresh_listings(None);
                Ok(())
            }
            Key::Char('a' | 'A') => {
                let dir = self.listing().map(|l| l.dir.clone()).expect("in a listing");
                if key == Key::Char('a') {
                    self.ask("New file: ", Ask::NewFile(dir), "");
                } else {
                    self.ask("New directory: ", Ask::NewDir(dir), "");
                }
                Ok(())
            }
            Key::Char('r') => {
                match self.entry_here() {
                    Some((p, _)) => self.ask("Rename to: ", Ask::Rename(p.clone()), &name_of(&p)),
                    None => self.beeped = true,
                }
                Ok(())
            }
            Key::Char('d') => {
                let t = self.targets();
                match t.len() {
                    0 => self.beeped = true,
                    1 => self.ask(&format!("Delete 1 entry ({})? [y/N] ", name_of(&t[0])), Ask::Delete(t), ""),
                    k => self.ask(&format!("Delete {k} entries? [y/N] "), Ask::Delete(t), ""),
                }
                Ok(())
            }
            Key::Char('y') => {
                let t = self.targets();
                if t.is_empty() {
                    self.beeped = true;
                } else {
                    self.info(format!("{} to paste with p", count(t.len())));
                    self.explorer.copied = t;
                    self.explorer.marks.clear();
                }
                Ok(())
            }
            Key::Char('p') => self.paste_entries(),
            Key::Char('c') => {
                match self.entry_here() {
                    Some((p, _)) => match self.explorer.marks.iter().position(|m| *m == p) {
                        Some(i) => {
                            self.explorer.marks.remove(i);
                        }
                        None => self.explorer.marks.push(p),
                    },
                    None => self.beeped = true,
                }
                Ok(())
            }
            Key::Char('x') => {
                self.explorer.marks.clear();
                Ok(())
            }
            Key::Char('J' | 'K') => {
                self.extend_marks(key == Key::Char('J'), n.max(1));
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(e) = res {
            self.error(e);
        }
        true
    }

    /// `J` / `K`: mark the entry under the cursor and the `n` below (above)
    /// it, and move there.
    fn extend_marks(&mut self, down: bool, n: usize) {
        let Some(l) = self.listing() else { return };
        let mut line = self.buf().cursor.line;
        if line >= l.entries.len() {
            self.beeped = true;
            return;
        }
        let mut paths = vec![l.dir.join(&l.entries[line].name)];
        for _ in 0..n {
            let next = if down { Some(line + 1).filter(|&x| x < l.entries.len()) } else { line.checked_sub(1) };
            let Some(next) = next else { break };
            line = next;
            paths.push(l.dir.join(&l.entries[line].name));
        }
        for p in paths {
            if !self.explorer.marks.contains(&p) {
                self.explorer.marks.push(p);
            }
        }
        self.bufm().cursor = Pos::new(line, 0);
    }

    /// `<CR>`, `o`: open the file or enter the directory under the cursor.
    /// `O`: the same in a new window above. From the `:Lexplore` window,
    /// files open in the window beside it and the listing stays.
    fn open_entry(&mut self, split: bool) -> Result<(), String> {
        let Some((path, dir)) = self.entry_here() else {
            self.beeped = true;
            return Ok(());
        };
        if dir && !split {
            return self.explore(&path, None);
        }
        if self.side_win() == Some(self.win) {
            self.leave_side();
        }
        if split {
            self.split_window(false, None, None)?;
        }
        if dir {
            self.explore(&path, None)
        } else {
            self.open(&path)
        }
    }

    /// `-`: the parent directory, the cursor on the one left.
    fn explore_parent(&mut self) -> Result<(), String> {
        let dir = self.listing().map(|l| l.dir.clone()).expect("in a listing");
        let Some(up) = dir.parent() else {
            self.beeped = true;
            return Ok(());
        };
        self.explore(up, Some(&name_of(&dir)))
    }

    /// `p`: copy what `y` took into the directory under the cursor, or the
    /// listing's. A name already there gets " copy" added.
    fn paste_entries(&mut self) -> Result<(), String> {
        if self.explorer.copied.is_empty() {
            return Err("nothing to paste: copy entries with y first".into());
        }
        let into = match self.entry_here() {
            Some((p, true)) => p,
            _ => self.listing().map(|l| l.dir.clone()).expect("in a listing"),
        };
        let copied = self.explorer.copied.clone();
        if let Some(p) = copied.iter().find(|p| into.starts_with(p) && p.is_dir()) {
            return Err(format!("cannot copy {} into itself", shown(p)));
        }
        let mut n = 0;
        let mut res = Ok(());
        for from in &copied {
            let to = free_name(&into, &name_of(from));
            if let Err(e) = copy_entry(from, &to) {
                res = Err(io_err(from, e));
                break;
            }
            n += 1;
        }
        self.refresh_listings(None);
        res?;
        self.info(format!("pasted {} into {}", count(n), shown(&into)));
        Ok(())
    }

    fn ask(&mut self, prompt: &str, ask: Ask, init: &str) {
        self.explorer.ask = Some((prompt.to_string(), ask));
        self.enter_cmdline(CmdKind::Prompt, init.to_string());
    }

    /// A key on the command line while the explorer asks: true if it was
    /// the answer to a yes / no question.
    pub(crate) fn explorer_prompt_key(&mut self, key: Key) -> bool {
        if !matches!(self.explorer.ask, Some((_, Ask::Delete(_)))) {
            return false;
        }
        let Some((_, Ask::Delete(paths))) = self.explorer.ask.take() else { return false };
        self.cmdline.clear();
        self.mode = crate::editor::Mode::Normal;
        if matches!(key, Key::Char('y' | 'Y')) {
            self.delete_entries(&paths);
        } else {
            self.info("nothing deleted");
        }
        true
    }

    /// The command line was answered (`<CR>`). An empty answer does nothing.
    pub(crate) fn explorer_answer(&mut self, text: &str) {
        let Some((_, ask)) = self.explorer.ask.take() else { return };
        let name = text.trim();
        if name.is_empty() {
            return;
        }
        let res = match ask {
            Ask::NewFile(dir) => self.create(&dir, name, false),
            Ask::NewDir(dir) => self.create(&dir, name, true),
            Ask::Rename(from) => self.rename_entry(&from, name),
            Ask::Delete(_) => Ok(()),
        };
        if let Err(e) = res {
            self.error(e);
        }
    }

    /// The command line was left without an answer.
    pub(crate) fn explorer_cancel(&mut self) {
        self.explorer.ask = None;
    }

    /// `a` / `A`: make a file (a directory if the name ends in `/`) or a
    /// directory, with the directories leading to it.
    fn create(&mut self, dir: &Path, name: &str, is_dir: bool) -> Result<(), String> {
        let path = dir.join(name);
        if fs::symlink_metadata(&path).is_ok() {
            return Err(format!("\"{name}\" already exists"));
        }
        let made = if is_dir || name.ends_with('/') {
            fs::create_dir_all(&path)
        } else {
            path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::OpenOptions::new().write(true).create_new(true).open(&path).map(|_| ()))
        };
        made.map_err(|e| io_err(&path, e))?;
        // The cursor goes to what was made (to `a` for `a/b`).
        let first = Path::new(name).components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
        self.refresh_listings(first.as_deref());
        Ok(())
    }

    /// `r`: rename (or move: the name is taken from the entry's directory).
    /// Buffers of the file follow it.
    fn rename_entry(&mut self, from: &Path, name: &str) -> Result<(), String> {
        let to = from.parent().unwrap_or(Path::new("/")).join(name);
        if fs::symlink_metadata(&to).is_ok() {
            return Err(format!("\"{name}\" already exists"));
        }
        let open: Vec<usize> = (0..self.bufs.len()).filter(|&i| self.bufs[i].path.as_deref().is_some_and(|p| same_file(p, from))).collect();
        fs::rename(from, &to).map_err(|e| io_err(from, e))?;
        for i in open {
            self.bufs[i].set_path(to.clone());
        }
        for m in self.explorer.marks.iter_mut().chain(self.explorer.copied.iter_mut()).filter(|m| *m == from) {
            *m = to.clone();
        }
        let first = Path::new(name).components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
        self.refresh_listings(first.as_deref());
        Ok(())
    }

    fn delete_entries(&mut self, paths: &[PathBuf]) {
        let mut n = 0;
        let mut err = None;
        for p in paths {
            match remove_entry(p) {
                Ok(()) => n += 1,
                Err(e) => {
                    err = Some(io_err(p, e));
                    break;
                }
            }
        }
        self.explorer.marks.clear();
        self.refresh_listings(None);
        match err {
            Some(e) => self.error(e),
            None => self.info(format!("deleted {}", count(n))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own under the temporary one, removed on drop.
    struct Tmp(PathBuf);

    impl Tmp {
        fn new(name: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("kiri-explorer-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(p.join("sub/deep")).unwrap();
            fs::create_dir_all(p.join("Adir")).unwrap();
            fs::write(p.join("b.txt"), "b\n").unwrap();
            fs::write(p.join("a.rs"), "fn a() {}\n").unwrap();
            fs::write(p.join(".hidden"), "").unwrap();
            fs::write(p.join("sub/x.txt"), "x\n").unwrap();
            Tmp(fs::canonicalize(&p).unwrap())
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn lines(e: &Editor) -> String {
        e.buf().text.to_string()
    }

    fn opened(t: &Tmp) -> Editor {
        let mut e = Editor::new();
        e.open(&t.0).unwrap();
        e
    }

    #[test]
    fn lists_directories_first_and_moves_around() {
        let t = Tmp::new("list");
        let mut e = opened(&t);
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt");
        assert_eq!(e.buf().display_name(), shown(&t.0));
        assert!(e.buf().display_name().ends_with('/'));
        assert!(!e.buf().modified());
        // Dot files come and go with `gh`.
        e.feed_str("gh");
        assert_eq!(lines(&e), "Adir/\nsub/\n.hidden\na.rs\nb.txt");
        e.feed_str("gh");
        // Into `sub/`, and back up with the cursor on it.
        e.feed_str("j<CR>");
        assert_eq!(lines(&e), "deep/\nx.txt");
        e.feed_str("-");
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt");
        assert_eq!(e.buf().cursor.line, 1);
        // `-` and `<CR>` keep their Vim meaning elsewhere.
        e.feed_str("G<CR>");
        assert_eq!(e.buf().path.as_deref(), Some(t.0.join("b.txt").as_path()));
        assert_eq!(lines(&e), "b");
        e.feed_str("-");
        assert_eq!(lines(&e), "b");
        // The listing is still a buffer, to come back to.
        e.feed_str("<C-^>");
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt");
        // `R` reads it again; nothing to undo in a listing.
        fs::write(t.0.join("c.txt"), "").unwrap();
        e.feed_str("R");
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt\nc.txt");
        assert_eq!(e.buf().cursor.line, 3);
        e.feed_str("u");
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt\nc.txt");
    }

    #[test]
    fn explore_starts_at_the_current_file() {
        let t = Tmp::new("ex");
        let mut e = Editor::new();
        e.open(&t.0.join("sub/x.txt")).unwrap();
        e.run_ex("Ex");
        assert_eq!(lines(&e), "deep/\nx.txt");
        assert_eq!(e.buf().cursor.line, 1);
        e.run_ex(&format!("Explore {}", t.0.display()));
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt");
        // `:e {dir}` from a file.
        e.feed_str("3j<CR>");
        e.run_ex(&format!("e {}/sub", t.0.display()));
        assert_eq!(lines(&e), "deep/\nx.txt");
    }

    #[test]
    fn lexplore_opens_and_closes_a_window_on_the_left() {
        let t = Tmp::new("lex");
        let mut e = Editor::new();
        e.resize(100, 20);
        e.open(&t.0.join("sub/x.txt")).unwrap();
        e.run_ex(&format!("Lexplore {}", t.0.display()));
        assert_eq!(e.wins.len(), 2);
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt");
        let r = e.win_rect(e.win);
        assert_eq!((r.x, r.text_w(), r.h), (0, 30, e.win_rect(e.prev_win.unwrap()).h));
        // A file opens in the other window; the listing stays.
        e.feed_str("3j<CR>");
        assert_eq!(lines(&e), "b");
        assert_ne!(e.win, e.explorer.side.unwrap());
        assert_eq!(e.wins.len(), 2);
        // Typed again, it closes.
        e.run_ex("Lex");
        assert_eq!(e.wins.len(), 1);
        assert_eq!(lines(&e), "b");
        // `<Plug>(kiri-explore-here)`: on the file being edited, and it
        // closes from inside.
        e.run_ex("nmap <Space>n <Plug>(kiri-explore-here)");
        e.feed_str(" n");
        assert_eq!(e.wins.len(), 2);
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt");
        assert_eq!(e.buf().cursor.line, 3);
        e.feed_str(" n");
        assert_eq!(e.wins.len(), 1);
        assert_eq!(lines(&e), "b");
    }

    #[test]
    fn makes_renames_copies_and_deletes() {
        let t = Tmp::new("ops");
        let mut e = opened(&t);
        // A new file, a new directory, a file in a new directory.
        e.feed_str("anew.txt<CR>");
        assert!(t.0.join("new.txt").is_file());
        assert_eq!(e.buf().line_string(e.buf().cursor.line), "new.txt");
        e.feed_str("Ad1<CR>");
        assert!(t.0.join("d1").is_dir());
        e.feed_str("ad2/f.txt<CR>");
        assert!(t.0.join("d2/f.txt").is_file());
        assert_eq!(e.buf().line_string(e.buf().cursor.line), "d2/");
        e.feed_str("anew.txt<CR>");
        assert_eq!(e.msg.as_ref().unwrap(), &("\"new.txt\" already exists".to_string(), true));
        // A prompt left with `<Esc>` makes nothing.
        e.feed_str("agone<Esc>");
        assert!(!t.0.join("gone").exists());
        // Rename: the prompt starts with the name; an open buffer follows.
        e.open(&t.0.join("b.txt")).unwrap();
        e.feed_str("<C-^>");
        e.feed_str("/b.txt<CR>r<C-u>c.txt<CR>");
        assert!(t.0.join("c.txt").is_file() && !t.0.join("b.txt").exists());
        assert!(e.bufs.iter().any(|b| b.path.as_deref() == Some(t.0.join("c.txt").as_path())));
        assert_eq!(e.buf().line_string(e.buf().cursor.line), "c.txt");
        // Copy two marked files into `sub/` (the directory under the cursor).
        e.feed_str("gg/a.rs<CR>Jy");
        assert_eq!(e.msg.as_ref().unwrap().0, "2 entries to paste with p");
        e.feed_str("gg/sub<CR>p");
        assert!(t.0.join("sub/a.rs").is_file() && t.0.join("sub/c.txt").is_file());
        // Again: the names are taken, so they get " copy".
        e.feed_str("p");
        assert!(t.0.join("sub/a copy.rs").is_file() && t.0.join("sub/c copy.txt").is_file());
        // Into the listing's own directory, from a file line.
        e.feed_str("G/a.rs<CR>yp");
        assert!(t.0.join("a copy.rs").is_file());
        // A directory not into itself.
        e.feed_str("gg/sub<CR>yp");
        assert!(e.msg.as_ref().unwrap().1);
        // Delete asks first, naming how many; only `y` deletes.
        e.feed_str("gg/a copy.rs<CR>d");
        assert_eq!(e.explorer.prompt(), "Delete 1 entry (a copy.rs)? [y/N] ");
        e.feed_str("n");
        assert!(t.0.join("a copy.rs").exists());
        e.feed_str("dy");
        assert!(!t.0.join("a copy.rs").exists());
        e.feed_str("gg/sub<CR>cjcd");
        assert_eq!(e.explorer.prompt(), "Delete 2 entries? [y/N] ");
        e.feed_str("y");
        assert!(!t.0.join("sub").exists() && !t.0.join("a.rs").exists());
        assert_eq!(e.msg.as_ref().unwrap().0, "deleted 2 entries");
        // `x` drops the marks: `d` is then about the cursor's entry.
        e.feed_str("ggcjcxd");
        assert!(e.explorer.prompt().starts_with("Delete 1 entry"));
        e.feed_str("<Esc>");
    }

    #[test]
    fn listing_keys_stay_in_listings() {
        let mut e = Editor::new();
        e.bufm().set_text("a\nb\nc");
        e.feed_str("ddyyp");
        assert_eq!(lines(&e), "b\nb\nc");
        assert!(e.explorer.listings.is_empty());
    }
}
