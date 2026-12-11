//! A buffer that lists a directory (#14), in place of netrw and nvim-tree.
//!
//! `:e {dir}`, `:Explore` and `kiri {dir}` show a flat listing in the
//! window: a buffer without a file whose line `i` is entry `i` (directories
//! first, with a `/`). `:Lexplore` keeps a tree in a narrow window on the
//! left (#99): line 0 names the root, and folders open and close in place,
//! indented two cells a level after a `+` (closed) or `-` (open). Its keys
//! act only there: kiri has no buffer-local mappings, so
//! `Editor::normal_key` asks `explorer_key` before the parser. The file
//! system is read when a listing is made, a folder first opened in the
//! tree, or `R` typed: no thread, no watching, nothing at start-up.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::buffer::Pos;
use crate::editor::{same_file, CmdKind, Editor, Mode, Want};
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

/// One entry of a listing, on its own line.
#[derive(Clone, Debug)]
struct Row {
    path: PathBuf,
    name: String,
    dir: bool,
    /// How many folders down from the root (0 in a flat listing).
    depth: usize,
}

/// A buffer that shows a directory.
struct Listing {
    /// The buffer's id (indices into `Editor::bufs` move when one goes).
    buf: usize,
    /// The directory listed: the root of a tree.
    dir: PathBuf,
    /// The tree of the `:Lexplore` window: line 0 names `dir`, the rows
    /// follow.
    tree: bool,
    rows: Vec<Row>,
}

impl Listing {
    /// The first line that is an entry.
    fn first(&self) -> usize {
        usize::from(self.tree)
    }

    fn row(&self, line: usize) -> Option<&Row> {
        self.rows.get(line.checked_sub(self.first())?)
    }

    /// The path line `line` names (in a tree, line 0 names the root).
    fn path_at(&self, line: usize) -> Option<&Path> {
        if self.tree && line == 0 {
            return Some(&self.dir);
        }
        self.row(line).map(|r| r.path.as_path())
    }

    /// The line of `path`, else of the deepest entry it is under.
    fn line_of(&self, path: &Path) -> Option<usize> {
        if self.tree && path == self.dir {
            return Some(0);
        }
        let i = self.rows.iter().position(|r| r.path == path).or_else(|| self.rows.iter().rposition(|r| path.starts_with(&r.path)))?;
        Some(i + self.first())
    }

    /// Where the name starts on `line`: the cursor goes there, not on the
    /// indent or the `+` / `-`.
    fn name_col(&self, line: usize) -> usize {
        self.row(line).filter(|_| self.tree).map_or(0, |r| 2 * r.depth + 2)
    }

    fn text(&self, open: &BTreeSet<PathBuf>) -> String {
        // A line break in a name would break "one line, one entry".
        let mut lines: Vec<String> = Vec::with_capacity(self.rows.len() + 1);
        if self.tree {
            lines.push(shown(&self.dir));
        }
        for r in &self.rows {
            let mut s = String::new();
            if self.tree {
                s.push_str(&"  ".repeat(r.depth));
                s.push_str(match (r.dir, open.contains(&r.path)) {
                    (false, _) => "  ",
                    (true, true) => "- ",
                    (true, false) => "+ ",
                });
            }
            s.push_str(&r.name.replace('\n', "?"));
            if r.dir {
                s.push('/');
            }
            lines.push(s);
        }
        lines.join("\n")
    }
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
    /// Dot files are listed too: 'explorerdotfiles', which `gh` flips,
    /// copied here by `Editor::list` before each reading.
    hidden: bool,
    /// `c`, `J`, `K`: the marked entries, by full path (they stay when a
    /// listing moves to another directory).
    marks: Vec<PathBuf>,
    /// `y`: what `p` copies.
    copied: Vec<PathBuf>,
    /// The windows of `:Lexplore`, one at most in each tab page (window
    /// ids are not shared between tab pages, nor used again).
    side: Vec<usize>,
    ask: Option<(String, Ask)>,
    /// The folders open in the tree, by full path. They stay open when
    /// the root moves or the window is closed and opened again.
    open: BTreeSet<PathBuf>,
    /// The directories the tree has read, until `R` (or the window is
    /// opened again): closing and opening a folder does not read it again.
    read: HashMap<PathBuf, Vec<Entry>>,
    /// The tree's buffer id and cursor line after the last key: on another
    /// line, the cursor goes to the name.
    at: Option<(usize, usize)>,
}

impl Explorer {
    fn find(&self, buf: usize) -> Option<&Listing> {
        self.listings.iter().find(|l| l.buf == buf)
    }

    /// The text before the answer on the command line.
    pub fn prompt(&self) -> &str {
        self.ask.as_ref().map_or("", |(p, _)| p)
    }

    /// For drawing buffer `buf` (by id): per line, whether it is drawn as a
    /// directory and whether it is marked. `None` if it is not a listing
    /// (a listing's cursor line is drawn with `CursorLine`).
    pub fn line_kinds(&self, buf: usize) -> Option<Vec<(bool, bool)>> {
        let l = self.find(buf)?;
        let root = l.tree.then_some((true, false));
        Some(root.into_iter().chain(l.rows.iter().map(|r| (r.dir, !self.marks.is_empty() && self.marks.contains(&r.path)))).collect())
    }

    /// The entries of `dir` for the tree: read once, until `R`.
    fn entries(&mut self, dir: &Path) -> io::Result<Vec<Entry>> {
        if let Some(v) = self.read.get(dir) {
            return Ok(v.clone());
        }
        let v = read_dir(dir, self.hidden)?;
        self.read.insert(dir.to_path_buf(), v.clone());
        Ok(v)
    }

    /// The rows of a listing of `dir`: its entries, and in a tree those of
    /// the open folders under them.
    fn rows(&mut self, dir: &Path, tree: bool) -> io::Result<Vec<Row>> {
        let mut rows = Vec::new();
        if tree {
            self.add_rows(dir, 0, &mut rows)?;
        } else {
            rows = read_dir(dir, self.hidden)?.into_iter().map(|e| Row { path: dir.join(&e.name), name: e.name, dir: e.dir, depth: 0 }).collect();
        }
        Ok(rows)
    }

    fn add_rows(&mut self, dir: &Path, depth: usize, rows: &mut Vec<Row>) -> io::Result<()> {
        for e in self.entries(dir)? {
            let path = dir.join(&e.name);
            let open = e.dir && self.open.contains(&path);
            rows.push(Row { path: path.clone(), name: e.name, dir: e.dir, depth });
            if open {
                // A folder that cannot be read is open and empty.
                let _ = self.add_rows(&path, depth + 1, rows);
            }
        }
        Ok(())
    }

    /// Open the folders between `root` and `path`, so that it shows.
    fn open_to(&mut self, root: &Path, path: &Path) {
        for a in path.ancestors().skip(1) {
            if a == root || !a.starts_with(root) {
                break;
            }
            self.open.insert(a.to_path_buf());
        }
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

/// `p` with its directory as the listings name it (symbolic links taken
/// out, as `canonicalize` does), but not the file itself followed.
fn real(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    match (abs.parent(), abs.file_name()) {
        (Some(d), Some(n)) => fs::canonicalize(d).map_or_else(|_| abs.clone(), |d| d.join(n)),
        _ => fs::canonicalize(&abs).unwrap_or(abs),
    }
}

/// The root of a tree that shows `target`: the working directory `cwd` if
/// it is under it, else the directory it is in.
fn tree_root(target: Option<&Path>, cwd: &Path) -> PathBuf {
    match target {
        Some(t) if !t.starts_with(cwd) => t.parent().unwrap_or(t).to_path_buf(),
        _ => cwd.to_path_buf(),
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

    fn in_tree(&self) -> bool {
        self.listing().is_some_and(|l| l.tree)
    }

    /// The entry under the cursor, as a full path, and whether it is a
    /// directory.
    pub(crate) fn entry_here(&self) -> Option<(PathBuf, bool)> {
        let r = self.listing()?.row(self.buf().cursor.line)?;
        Some((r.path.clone(), r.dir))
    }

    /// The directory `a`, `A` and `p` act in: in a tree, the folder under
    /// the cursor or the one its entry is in; in a flat listing, the
    /// listing's (`into`: the directory under the cursor first).
    fn here_dir(&self, into: bool) -> PathBuf {
        let l = self.listing().expect("in a listing");
        match l.row(self.buf().cursor.line) {
            Some(r) if r.dir && (into || l.tree) => r.path.clone(),
            Some(r) if l.tree => r.path.parent().map_or_else(|| l.dir.clone(), Path::to_path_buf),
            _ => l.dir.clone(),
        }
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

    /// The window of `:Lexplore` in this tab page, if it is still there
    /// and still a listing.
    fn side_win(&self) -> Option<usize> {
        let id = *self.explorer.side.iter().find(|&&id| self.wins.iter().any(|w| w.id == id))?;
        let bi = if id == self.win { self.cur } else { self.wins.iter().find(|w| w.id == id)?.buf };
        self.explorer.find(self.bufs.get(bi)?.id).map(|_| id)
    }

    /// The rows of a listing of `dir`; in a tree, with the folders down to
    /// `focus` opened first.
    fn list(&mut self, dir: &Path, tree: bool, focus: Option<&Path>) -> Result<Vec<Row>, String> {
        if let Some(f) = focus.filter(|_| tree) {
            self.explorer.open_to(dir, f);
        }
        self.explorer.hidden = self.set.explorerdotfiles;
        self.explorer.rows(dir, tree).map_err(|e| io_err(dir, e))
    }

    /// Show a listing of `dir` in the active window, the cursor on `focus`
    /// (a path in it). A listing shown here and nowhere else moves to the
    /// directory (a tree stays a tree); else a hidden listing of it is
    /// shown again, or a new one made.
    pub fn explore(&mut self, dir: &Path, focus: Option<&Path>) -> Result<(), String> {
        let dir = fs::canonicalize(dir).map_err(|e| io_err(dir, e))?;
        let here = self.listing().is_some() && !self.shown_elsewhere(self.cur);
        let tree = here && self.in_tree();
        let rows = self.list(&dir, tree, focus)?;
        // Moving a listing is not a change to undo (`run_ex` would record one).
        self.undo_managed = true;
        let bi = if here {
            self.cur
        } else if let Some(i) = (0..self.bufs.len()).find(|&i| i != self.cur && !self.shown_elsewhere(i) && self.explorer.find(self.bufs[i].id).is_some_and(|l| l.dir == dir && !l.tree)) {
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
        self.fill(bi, dir, tree, rows, focus);
        Ok(())
    }

    /// Make buffer `bi` the listing of `dir` with `rows`. The active
    /// window's cursor goes to `focus`, or stays on the entry it was on.
    fn fill(&mut self, bi: usize, dir: PathBuf, tree: bool, rows: Vec<Row>, focus: Option<&Path>) {
        let id = self.bufs[bi].id;
        let same = self.explorer.find(id).filter(|l| l.dir == dir && l.tree == tree);
        let was = same.and_then(|l| l.path_at(self.bufs[bi].cursor.line)).map(Path::to_path_buf);
        let stay = same.is_some();
        let new = Listing { buf: id, dir, tree, rows };
        let line = focus.map(Path::to_path_buf).or(was).and_then(|p| new.line_of(&p));
        let text = new.text(&self.explorer.open);
        let b = &mut self.bufs[bi];
        b.set_text(&text);
        // Nothing to undo, and nothing to write.
        b.undo = UndoTree::default();
        b.mark_saved();
        b.scratch_name = Some(shown(&new.dir));
        // Not a file either for the deep fog: it is never in its diff.
        if b.fog_base.is_some() {
            b.fog_base = Some((b.text.clone(), b.empty));
        }
        if bi == self.cur {
            // A new tree starts on its first entry, not on the root.
            let l = line.unwrap_or(if stay { b.cursor.line } else { new.first() }).min(b.last_line());
            b.cursor = Pos::new(l, new.name_col(l));
            if !stay {
                (b.top, b.left, b.skip) = (0, 0, 0);
            }
        }
        let ids: Vec<usize> = self.bufs.iter().map(|b| b.id).collect();
        let ls = &mut self.explorer.listings;
        ls.retain(|l| l.buf != id && ids.contains(&l.buf));
        ls.push(new);
    }

    /// Make the current listing again from what was read (a folder opened
    /// or closed), the cursor on `focus`.
    fn relist(&mut self, focus: Option<&Path>) -> Result<(), String> {
        let (dir, tree) = self.listing().map(|l| (l.dir.clone(), l.tree)).expect("in a listing");
        let rows = self.list(&dir, tree, focus)?;
        self.fill(self.cur, dir, tree, rows, focus);
        Ok(())
    }

    /// Read every listing again (the file system changed), each keeping
    /// its cursor on the same entry. The current one's goes to `focus`.
    pub(crate) fn refresh_listings(&mut self, focus: Option<&Path>) {
        self.explorer.read.clear();
        self.explorer.open.retain(|p| p.is_dir());
        for bi in 0..self.bufs.len() {
            let Some((dir, tree)) = self.explorer.find(self.bufs[bi].id).map(|l| (l.dir.clone(), l.tree)) else { continue };
            let focus = focus.filter(|_| bi == self.cur);
            // A directory that went away keeps its last listing.
            if let Ok(rows) = self.list(&dir, tree, focus) {
                self.fill(bi, dir, tree, rows, focus);
            }
        }
    }

    /// What the current buffer is about, for `:Explore` and the tree: a
    /// listing's own directory, else its file.
    fn here_path(&self) -> Option<PathBuf> {
        if let Some(l) = self.listing() {
            return Some(l.dir.clone());
        }
        self.buf().path.as_deref().map(real)
    }

    /// `:Explore [dir]`: a listing of `dir`, or of the current file's
    /// directory with the cursor on the file.
    pub(crate) fn ex_explore(&mut self, arg: &str) -> Result<(), String> {
        if !arg.is_empty() {
            return self.explore(Path::new(&crate::ex::expand_tilde(arg)), None);
        }
        if let Some(l) = self.listing() {
            let dir = l.dir.clone();
            return self.explore(&dir, None);
        }
        match self.here_path() {
            Some(p) => self.explore(p.parent().unwrap_or(&p), Some(&p)),
            None => self.explore(Path::new("."), None),
        }
    }

    /// `:Lexplore [dir]`: a tree of `dir` (or the working directory) in a
    /// narrow window on the left, the current file shown if it is under
    /// it; when there is one, it closes.
    pub(crate) fn ex_lexplore(&mut self, arg: &str) -> Result<(), String> {
        self.undo_managed = true;
        if let Some(id) = self.side_win() {
            return self.close_window(id);
        }
        let dir = if arg.is_empty() { ".".to_string() } else { crate::ex::expand_tilde(arg) };
        let root = fs::canonicalize(&dir).map_err(|e| io_err(Path::new(&dir), e))?;
        let focus = self.here_path().filter(|p| p.starts_with(&root));
        self.open_side(&root, focus.as_deref())
    }

    /// `<Plug>(kiri-explore-here)`: the `:Lexplore` window with the file
    /// being edited shown (its folders opened) and the cursor on it. The
    /// root is the working directory if the file is under it, else the
    /// file's directory (an open tree keeps its root if the file is under
    /// it). In that window, it closes.
    fn explore_here(&mut self) -> Result<(), String> {
        let side = self.side_win();
        if side == Some(self.win) {
            return self.close_window(self.win);
        }
        let target = self.here_path();
        let cwd = std::env::current_dir().and_then(fs::canonicalize).map_err(|e| e.to_string())?;
        match side {
            Some(id) => {
                self.goto_win(id);
                let root = self.listing().map(|l| l.dir.clone()).filter(|r| target.as_ref().is_some_and(|t| t.starts_with(r)));
                let root = root.unwrap_or_else(|| tree_root(target.as_deref(), &cwd));
                self.explore(&root, target.as_deref())
            }
            None => self.open_side(&tree_root(target.as_deref(), &cwd), target.as_deref()),
        }
    }

    /// A new window along the whole left edge, with a tree of `dir`.
    fn open_side(&mut self, dir: &Path, focus: Option<&Path>) -> Result<(), String> {
        let dir = fs::canonicalize(dir).map_err(|e| io_err(dir, e))?;
        // Opened again, it reads the file system again.
        self.explorer.read.clear();
        self.explorer.open.retain(|p| p.is_dir());
        let rows = self.list(&dir, true, focus)?;
        let width = SIDE_WIDTH.min(self.layout.size().0 / 3).max(1);
        let id = self.next_win;
        // The separator column is the window's too.
        self.layout.split_edge(id, true, false, width + 1)?;
        self.next_win += 1;
        self.save_view();
        let w = &self.wins[self.win_idx(self.win)];
        let (jumps, alt) = (w.jumps.clone(), w.alt);
        // The tree of a closed window is shown again, not made anew.
        let bi = match (0..self.bufs.len()).find(|&i| i != self.cur && !self.shown_elsewhere(i) && self.explorer.find(self.bufs[i].id).is_some_and(|l| l.tree)) {
            Some(i) => i,
            None => {
                self.bufs.push(self.empty_buffer());
                self.bufs.len() - 1
            }
        };
        self.wins.push(Window { id, buf: bi, view: View::default(), jumps, alt, opt: self.set.win.clone(), scb_pos: 0, folds: Default::default() });
        self.prev_win = Some(self.win);
        self.win = id;
        self.load_view();
        // Those of the other tab pages stay; one of this tab page (an
        // ordinary window now) and those of closed windows go.
        let tabs = &self.tabs;
        self.explorer.side.retain(|&s| tabs.iter().any(|t| t.wins.iter().any(|w| w.id == s)));
        self.explorer.side.push(id);
        self.fill(bi, dir, true, rows, focus);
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
            None => self.explorer.side.retain(|&w| w != side),
        }
    }

    /// After a key in Normal mode: in a tree, a cursor that came to
    /// another line goes to the name on it, and is never on the indent.
    pub(crate) fn explorer_cursor(&mut self) {
        if self.explorer.listings.is_empty() || self.mode != Mode::Normal {
            return;
        }
        let Some(col) = self.listing().filter(|l| l.tree).map(|l| l.name_col(self.buf().cursor.line)) else { return };
        let (id, c) = (self.buf().id, self.buf().cursor);
        let moved = self.explorer.at != Some((id, c.line));
        self.explorer.at = Some((id, c.line));
        if moved || c.col < col {
            let b = self.bufm();
            b.cursor.col = col.min(b.line_len(c.line).saturating_sub(1));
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
        let Some(tree) = self.listing().map(|l| l.tree) else { return false };
        let gh = self.pending == [Key::Char('g')] && key == Key::Char('h');
        let counted = self.pending.iter().all(|k| matches!(k, Key::Char(c) if c.is_ascii_digit()));
        let ours = matches!(key, Key::Enter | Key::Char('-' | 'R' | 'a' | 'A' | 'r' | 'd' | 'y' | 'p' | 'c' | 'x' | 'J' | 'K' | 'o' | 'O')) || (tree && key == Key::Backspace);
        if !gh && !(counted && ours) {
            return false;
        }
        let n = self.pending.iter().filter_map(|k| if let Key::Char(c) = k { c.to_digit(10) } else { None }).fold(0usize, |a, d| a.saturating_mul(10).saturating_add(d as usize));
        self.pending.clear();
        self.want = Want::Update;
        let res = match key {
            _ if gh => {
                self.set.explorerdotfiles = !self.set.explorerdotfiles;
                self.refresh_listings(None);
                self.info(if self.set.explorerdotfiles { "dot files shown" } else { "dot files hidden" });
                Ok(())
            }
            Key::Enter | Key::Char('o') => self.open_entry(false),
            Key::Char('O') => self.open_entry(true),
            Key::Char('-') => self.explore_parent(),
            Key::Backspace => self.close_up(),
            Key::Char('R') => {
                self.refresh_listings(None);
                Ok(())
            }
            Key::Char('a' | 'A') => {
                let dir = self.here_dir(false);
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
        let (first, end) = (l.first(), l.first() + l.rows.len());
        let mut line = self.buf().cursor.line;
        if line < first || line >= end {
            self.beeped = true;
            return;
        }
        let path = |line: usize| l.row(line).expect("an entry").path.clone();
        let mut paths = vec![path(line)];
        for _ in 0..n {
            let next = if down { Some(line + 1).filter(|&x| x < end) } else { line.checked_sub(1).filter(|&x| x >= first) };
            let Some(next) = next else { break };
            line = next;
            paths.push(path(line));
        }
        let col = l.name_col(line);
        for p in paths {
            if !self.explorer.marks.contains(&p) {
                self.explorer.marks.push(p);
            }
        }
        self.bufm().cursor = Pos::new(line, col);
    }

    /// `<CR>`, `o`: open the file under the cursor; enter its directory
    /// (in a tree, open or close the folder in place; on the root's line,
    /// go up). `O`: the same in a new window above. From the `:Lexplore`
    /// window, files open in the window beside it and the tree stays.
    fn open_entry(&mut self, split: bool) -> Result<(), String> {
        let tree = self.in_tree();
        let Some((path, dir)) = self.entry_here() else {
            if tree && !split && self.buf().cursor.line == 0 {
                return self.explore_parent();
            }
            self.beeped = true;
            return Ok(());
        };
        if dir && !split {
            return if tree { self.toggle(path) } else { self.explore(&path, None) };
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

    /// Open or close a folder of the tree.
    fn toggle(&mut self, path: PathBuf) -> Result<(), String> {
        if !self.explorer.open.remove(&path) {
            if let Err(e) = self.explorer.entries(&path) {
                return Err(io_err(&path, e));
            }
            self.explorer.open.insert(path.clone());
        }
        self.relist(Some(&path))
    }

    /// `<BS>` in a tree: close the folder the entry under the cursor is in,
    /// the cursor on it. At the top level, the cursor goes to the root.
    fn close_up(&mut self) -> Result<(), String> {
        let Some(r) = self.listing().and_then(|l| l.row(self.buf().cursor.line)) else {
            self.beeped = true;
            return Ok(());
        };
        if r.depth == 0 {
            self.bufm().cursor = Pos::new(0, 0);
            return Ok(());
        }
        let up = r.path.parent().expect("under the root").to_path_buf();
        self.explorer.open.remove(&up);
        self.relist(Some(&up))
    }

    /// `-`: the parent directory, the cursor on the one left (in a tree,
    /// it stays open).
    fn explore_parent(&mut self) -> Result<(), String> {
        let (dir, tree) = self.listing().map(|l| (l.dir.clone(), l.tree)).expect("in a listing");
        let Some(up) = dir.parent() else {
            self.beeped = true;
            return Ok(());
        };
        if tree {
            self.explorer.open.insert(dir.clone());
        }
        self.explore(up, Some(&dir))
    }

    /// `p`: copy what `y` took into the directory under the cursor, or the
    /// one `a` makes files in. A name already there gets " copy" added.
    fn paste_entries(&mut self) -> Result<(), String> {
        if self.explorer.copied.is_empty() {
            return Err("nothing to paste: copy entries with y first".into());
        }
        let into = self.here_dir(true);
        let copied = self.explorer.copied.clone();
        if let Some(p) = copied.iter().find(|p| into.starts_with(p) && p.is_dir()) {
            return Err(format!("cannot copy {} into itself", shown(p)));
        }
        let mut n = 0;
        let mut res = Ok(());
        let mut last = None;
        for from in &copied {
            let to = free_name(&into, &name_of(from));
            if let Err(e) = copy_entry(from, &to) {
                res = Err(io_err(from, e));
                break;
            }
            n += 1;
            last = Some(to);
        }
        // In a tree, the folder pasted into opens.
        let focus = last.filter(|_| self.in_tree());
        self.refresh_listings(focus.as_deref());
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
        self.mode = Mode::Normal;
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
        // The cursor goes to what was made (in a flat listing, to `a` for
        // `a/b`; a tree opens the folders down to `b`).
        self.refresh_listings(Some(&path));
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
        // A renamed folder stays open.
        if self.explorer.open.remove(from) {
            self.explorer.open.insert(to.clone());
        }
        self.refresh_listings(Some(&to));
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
            fs::write(p.join("sub/deep/y.txt"), "y\n").unwrap();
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

    /// The text of a tree without its first line (the root's).
    fn tree(e: &Editor) -> String {
        lines(e).split_once('\n').map_or(String::new(), |(_, t)| t.to_string())
    }

    fn here(e: &Editor) -> String {
        e.buf().line_string(e.buf().cursor.line)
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
        assert!(e.set.explorerdotfiles);
        e.feed_str("gh");
        assert!(!e.set.explorerdotfiles);
        // 'explorerdotfiles' reads the open listings again.
        assert_eq!(e.exec_ex("set explorerdotfiles"), Ok(()));
        assert_eq!(lines(&e), "Adir/\nsub/\n.hidden\na.rs\nb.txt");
        assert_eq!(e.exec_ex("set noexplorerdotfiles"), Ok(()));
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt");
        // Into `sub/`, and back up with the cursor on it.
        e.feed_str("j<CR>");
        assert_eq!(lines(&e), "deep/\nx.txt");
        e.feed_str("-");
        assert_eq!(lines(&e), "Adir/\nsub/\na.rs\nb.txt");
        assert_eq!(e.buf().cursor.line, 1);
        // `-` and `<CR>` keep their Vim meaning elsewhere; so does `<BS>`
        // in a flat listing.
        e.feed_str("$<BS>");
        assert_eq!((lines(&e).as_str(), e.buf().cursor), ("Adir/\nsub/\na.rs\nb.txt", Pos::new(1, 2)));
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
        // A tree: the root, then the entries; the current file is shown.
        assert_eq!(lines(&e), format!("{}\n+ Adir/\n- sub/\n  + deep/\n    x.txt\n  a.rs\n  b.txt", shown(&t.0)));
        assert_eq!(e.buf().cursor, Pos::new(4, 4));
        let r = e.win_rect(e.win);
        assert_eq!((r.x, r.text_w(), r.h), (0, 30, e.win_rect(e.prev_win.unwrap()).h));
        // A file opens in the other window; the tree stays.
        e.feed_str("G<CR>");
        assert_eq!(lines(&e), "b");
        assert!(!e.explorer.side.contains(&e.win));
        assert_eq!(e.wins.len(), 2);
        // Typed again, it closes.
        e.run_ex("Lex");
        assert_eq!(e.wins.len(), 1);
        assert_eq!(lines(&e), "b");
        // `<Plug>(kiri-explore-here)`: on the file being edited (not under
        // the working directory: the root is its directory), the folders
        // opened before still open; it closes from inside. The same buffer
        // shows again.
        let n = e.bufs.len();
        e.run_ex("nmap <Space>n <Plug>(kiri-explore-here)");
        e.feed_str(" n");
        assert_eq!(e.wins.len(), 2);
        assert_eq!(e.bufs.len(), n);
        assert_eq!(tree(&e), "+ Adir/\n- sub/\n  + deep/\n    x.txt\n  a.rs\n  b.txt");
        assert_eq!(here(&e), "  b.txt");
        e.feed_str(" n");
        assert_eq!(e.wins.len(), 1);
        assert_eq!(lines(&e), "b");
    }

    #[test]
    fn each_tab_page_keeps_its_own_tree() {
        // #222: a tree opened and closed in another tab page does not
        // hide the tree of this one.
        let t = Tmp::new("lextab");
        let mut e = Editor::new();
        e.resize(100, 20);
        e.run_ex("nmap <Space>n <Plug>(kiri-explore-here)");
        e.open(&t.0.join("a.rs")).unwrap();
        e.run_ex(&format!("tabedit {}", t.0.join("sub/x.txt").display()));
        e.run_ex("tabfirst");
        e.feed_str(" n");
        let side = e.win;
        e.feed_str("<C-w>l");
        e.run_ex("tabnext 2");
        e.feed_str(" n");
        assert_eq!(e.wins.len(), 2);
        e.feed_str(" n");
        assert_eq!(e.wins.len(), 1);
        e.run_ex("tabfirst");
        // To the tree there, not a second one.
        e.feed_str(" n");
        assert_eq!((e.wins.len(), e.win), (2, side));
        assert_eq!(here(&e), "  a.rs");
        // And from it, it closes.
        e.feed_str(" n");
        assert_eq!(e.wins.len(), 1);
        assert_eq!(lines(&e), "fn a() {}");
        // `:Lexplore` in the other tab page still sees its own tree gone.
        e.run_ex("tabnext 2");
        e.run_ex(&format!("Lexplore {}", t.0.display()));
        assert_eq!(e.wins.len(), 2);
        e.run_ex("Lexplore");
        assert_eq!(e.wins.len(), 1);
    }

    #[test]
    fn tree_folders_open_and_close_in_place() {
        let t = Tmp::new("tree");
        let mut e = Editor::new();
        e.resize(100, 20);
        e.run_ex(&format!("Lexplore {}", t.0.join("sub").display()));
        assert_eq!(lines(&e), format!("{}\n+ deep/\n  x.txt", shown(&t.0.join("sub"))));
        // A new tree starts on its first entry, the cursor on the name.
        assert_eq!(e.buf().cursor, Pos::new(1, 2));
        e.feed_str("<CR>");
        assert_eq!(tree(&e), "- deep/\n    y.txt\n  x.txt");
        assert_eq!(e.buf().cursor, Pos::new(1, 2));
        // `j` puts the cursor on the name, not on the indent.
        e.feed_str("j");
        assert_eq!(e.buf().cursor, Pos::new(2, 4));
        e.feed_str("0");
        assert_eq!(e.buf().cursor, Pos::new(2, 4));
        e.feed_str("o");
        assert_eq!(e.buf().path.as_deref(), Some(t.0.join("sub/deep/y.txt").as_path()));
        e.feed_str("<C-w>h");
        assert_eq!(here(&e), "    y.txt");
        // `-`: the root goes up; the folders open stay open, the old root
        // too, the cursor on it.
        e.feed_str("-");
        assert_eq!(tree(&e), "+ Adir/\n- sub/\n  - deep/\n      y.txt\n    x.txt\n  a.rs\n  b.txt");
        assert_eq!(e.buf().cursor, Pos::new(2, 2));
        // `<BS>`: up one level at a time, closing each folder.
        e.feed_str("jj<BS>");
        assert_eq!(tree(&e), "+ Adir/\n- sub/\n  + deep/\n    x.txt\n  a.rs\n  b.txt");
        assert_eq!(e.buf().cursor, Pos::new(3, 4));
        e.feed_str("<BS>");
        assert_eq!(tree(&e), "+ Adir/\n+ sub/\n  a.rs\n  b.txt");
        assert_eq!(e.buf().cursor, Pos::new(2, 2));
        e.feed_str("<BS>");
        assert_eq!(e.buf().cursor, Pos::new(0, 0));
        // Opened again, `sub/` shows `deep/` as it was left. A folder read
        // once is not read again until `R`, which keeps the folders open;
        // a folder that went away is forgotten.
        e.feed_str("jj<CR>");
        assert_eq!(tree(&e), "+ Adir/\n- sub/\n  + deep/\n    x.txt\n  a.rs\n  b.txt");
        fs::write(t.0.join("sub/deep/z.txt"), "").unwrap();
        fs::create_dir(t.0.join("Adir/in")).unwrap();
        e.feed_str("j<CR>");
        assert_eq!(tree(&e), "+ Adir/\n- sub/\n  - deep/\n      y.txt\n    x.txt\n  a.rs\n  b.txt");
        e.feed_str("ggj<CR>j<CR>");
        assert_eq!(tree(&e), "- Adir/\n  - in/\n- sub/\n  - deep/\n      y.txt\n    x.txt\n  a.rs\n  b.txt");
        e.feed_str("R");
        assert_eq!(tree(&e), "- Adir/\n  - in/\n- sub/\n  - deep/\n      y.txt\n      z.txt\n    x.txt\n  a.rs\n  b.txt");
        assert_eq!(here(&e), "  - in/");
        fs::remove_dir_all(t.0.join("Adir")).unwrap();
        e.feed_str("R");
        assert!(!e.explorer.open.contains(&t.0.join("Adir/in")));
        e.run_ex("Lex");
        e.run_ex(&format!("Lex {}", t.0.display()));
        assert_eq!(tree(&e), "- sub/\n  - deep/\n      y.txt\n      z.txt\n    x.txt\n  a.rs\n  b.txt");
        // On the root's line, `<CR>` is `-`.
        e.feed_str("gg<CR>");
        assert_eq!(e.listing().unwrap().dir, t.0.parent().unwrap());
        assert_eq!(here(&e), format!("- {}/", name_of(&t.0)));
    }

    #[test]
    fn tree_acts_in_the_folder_of_the_entry() {
        let t = Tmp::new("treeops");
        let mut e = Editor::new();
        e.resize(100, 20);
        e.open(&t.0.join("sub/x.txt")).unwrap();
        e.run_ex(&format!("Lexplore {}", t.0.display()));
        assert_eq!(here(&e), "    x.txt");
        // On a file: in its folder.
        e.feed_str("anew.txt<CR>");
        assert!(t.0.join("sub/new.txt").is_file());
        assert_eq!(here(&e), "    new.txt");
        // On a closed folder: in it, and it opens.
        e.feed_str("gg/deep<CR>Ad3<CR>");
        assert!(t.0.join("sub/deep/d3").is_dir());
        assert_eq!(here(&e), "    + d3/");
        assert_eq!(tree(&e), "+ Adir/\n- sub/\n  - deep/\n    + d3/\n      y.txt\n    new.txt\n    x.txt\n  a.rs\n  b.txt");
        // Rename stays in the folder.
        e.feed_str("gg/new.txt<CR>r<C-u>n2.txt<CR>");
        assert!(t.0.join("sub/n2.txt").is_file());
        assert_eq!(here(&e), "    n2.txt");
        // Copy `a.rs` and paste on `y.txt`: into `deep/`.
        e.feed_str("gg/a.rs<CR>ygg/y.txt<CR>p");
        assert!(t.0.join("sub/deep/a.rs").is_file());
        assert_eq!(here(&e), "      a.rs");
        // Delete the one under the cursor.
        e.feed_str("dy");
        assert!(!t.0.join("sub/deep/a.rs").exists());
        // The root's line is not an entry.
        e.feed_str("ggr");
        assert!(e.beeped);
        assert!(e.explorer.ask.is_none());
    }

    #[test]
    fn the_root_of_a_tree() {
        let cwd = Path::new("/w");
        assert_eq!(tree_root(Some(Path::new("/w/a/b.txt")), cwd), cwd);
        assert_eq!(tree_root(Some(Path::new("/w")), cwd), cwd);
        assert_eq!(tree_root(Some(Path::new("/x/b.txt")), cwd), Path::new("/x"));
        assert_eq!(tree_root(None, cwd), cwd);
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
