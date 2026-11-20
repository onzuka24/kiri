//! The jump list (`CTRL-O` / `CTRL-I`, `:jumps`): where the cursor was
//! before each jump, across files. Each window has its own, as in Vim; a
//! window made by a split starts with a copy. The rules below were checked
//! against Neovim 0.12 ('jumpoptions' "clean", its default).

use std::path::PathBuf;

use crate::buffer::Pos;
use crate::editor::Editor;

/// One place in the list: a buffer (its `Buffer::id`) and a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jump {
    pub buf: usize,
    pub pos: Pos,
}

/// Vim keeps the newest 100.
const MAX: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpList {
    pub list: Vec<Jump>,
    /// The entry `CTRL-O` / `CTRL-I` are at; `list.len()` when at the end
    /// (no `CTRL-O` since the last jump).
    pub idx: usize,
}

impl JumpList {
    /// A jump is made from `j`: it goes at the end, and the list is at
    /// its end again (entries after the old place stay).
    pub fn push(&mut self, j: Jump) {
        self.list.push(j);
        if self.list.len() > MAX {
            self.list.remove(0);
        }
        self.idx = self.list.len();
    }

    /// Tidy the list as Neovim does before using or showing it: of the
    /// entries on one line of one buffer only the newest stays, entries of
    /// buffers that are gone (`alive` false) go, and when the list is at
    /// its end, a last entry on the cursor's line (`here`) goes too (it
    /// would be a jump to where the cursor is).
    pub fn clean(&mut self, here: Jump, alive: impl Fn(usize) -> bool) {
        let mut out: Vec<Jump> = Vec::with_capacity(self.list.len());
        let at_end = self.idx >= self.list.len();
        let mut idx = self.idx;
        for (i, j) in self.list.iter().enumerate() {
            if i == self.idx {
                idx = out.len();
            }
            let later = self.list[i + 1..].iter().any(|k| k.buf == j.buf && k.pos.line == j.pos.line);
            if !later && alive(j.buf) {
                out.push(*j);
            }
        }
        self.list = out;
        self.idx = if at_end { self.list.len() } else { idx.min(self.list.len()) };
        if self.idx == self.list.len() && self.list.last().is_some_and(|j| j.buf == here.buf && j.pos.line == here.pos.line) {
            self.list.pop();
            self.idx = self.list.len();
        }
    }

    /// `count` entries back (negative, `CTRL-O`) or forward (`CTRL-I`)
    /// from the cursor at `here`. At the end of the list, `here` goes in
    /// first, so that `CTRL-I` can come back to it. `None` when the list
    /// does not reach that far.
    pub fn step(&mut self, count: isize, here: Jump, alive: impl Fn(usize) -> bool) -> Option<Jump> {
        self.clean(here, alive);
        let to = self.idx as isize + count;
        if to < 0 || to >= self.list.len() as isize {
            return None;
        }
        if self.idx == self.list.len() {
            self.push(here);
            self.idx -= 1;
            if self.idx as isize + count < 0 {
                return None;
            }
        }
        self.idx = (self.idx as isize + count) as usize;
        Some(self.list[self.idx])
    }

    /// Every entry of buffer `buf`, to move along with its text.
    pub fn of_buffer(&mut self, buf: usize) -> impl Iterator<Item = &mut Jump> {
        self.list.iter_mut().filter(move |j| j.buf == buf)
    }
}

/// A file mark (`A`-`Z`): kept by the editor, not the buffer. The path
/// opens the file again when its buffer was deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMark {
    pub buf: usize,
    pub path: Option<PathBuf>,
    pub pos: Pos,
}

impl Editor {
    /// Where the cursor is, as a jump list entry.
    pub(crate) fn here(&self) -> Jump {
        Jump { buf: self.buf().id, pos: self.buf().cursor }
    }

    /// The active window's jump list.
    pub(crate) fn jumplist(&mut self) -> &mut JumpList {
        let i = self.win_idx(self.win);
        &mut self.wins[i].jumps
    }

    /// A jump is made from `p` in the current buffer (Vim's `setpcmark`):
    /// it becomes the `''` mark and goes on the jump list. Not inside
    /// `:g`, which makes one for all its lines.
    pub(crate) fn set_pcmark_at(&mut self, p: Pos) {
        if self.jumps_off > 0 {
            return;
        }
        let b = self.bufm();
        b.marks.insert('\'', p);
        b.changes.get_or_insert_with(Vec::new);
        let j = Jump { buf: b.id, pos: p };
        self.jumplist().push(j);
    }

    pub(crate) fn set_pcmark(&mut self) {
        let p = self.buf().cursor;
        self.set_pcmark_at(p);
    }

    /// `CTRL-O` (`count` < 0) / `CTRL-I`: along the jump list, into
    /// another file if the entry is in one. False if it does not reach.
    pub(crate) fn jump_along(&mut self, count: isize) -> bool {
        // The entries must have followed the edits made so far.
        self.sync_other_views();
        let here = self.here();
        let ids: Vec<usize> = self.bufs.iter().map(|b| b.id).collect();
        let alive = |b: usize| ids.contains(&b);
        let jl = self.jumplist();
        jl.clean(here, alive);
        let pushing = jl.idx == jl.list.len();
        let Some(j) = jl.step(count, here, alive) else { return false };
        if pushing {
            self.bufm().marks.insert('\'', here.pos);
        }
        if j.buf != here.buf {
            let i = self.bufs.iter().position(|b| b.id == j.buf).expect("cleaned of gone buffers");
            self.show_buffer(i);
        }
        let b = self.bufm();
        let l = j.pos.line.min(b.last_line());
        b.cursor = Pos::new(l, j.pos.col.min(b.line_len(l).saturating_sub(1)));
        true
    }

    /// The alternate file's buffer (`#`), if it is still there.
    pub(crate) fn alt_buffer(&self) -> Result<usize, String> {
        let id = self.wins[self.win_idx(self.win)].alt.ok_or("E23: No alternate file")?;
        self.bufs.iter().position(|b| b.id == id).ok_or_else(|| "E23: No alternate file".into())
    }

    /// `:jumps`: the list, the entry it is at marked with `>`.
    pub(crate) fn list_jumps(&mut self) {
        self.sync_other_views();
        let here = self.here();
        let ids: Vec<usize> = self.bufs.iter().map(|b| b.id).collect();
        self.jumplist().clean(here, |b| ids.contains(&b));
        let jl = self.jumplist().clone();
        let mut out = vec![" jump line  col file/text".to_string()];
        for (i, j) in jl.list.iter().enumerate() {
            let n = i.abs_diff(jl.idx);
            let text = match self.bufs.iter().find(|b| b.id == j.buf) {
                Some(b) if b.id == here.buf => b.line_string(j.pos.line.min(b.last_line())).trim_start().to_string(),
                Some(b) => b.display_name(),
                None => String::new(),
            };
            out.push(format!("{} {n:>2} {:>5} {:>4} {text}", if i == jl.idx { '>' } else { ' ' }, j.pos.line + 1, j.pos.col));
        }
        if jl.idx == jl.list.len() {
            out.push(">".into());
        }
        self.info(out.join("\n") + "\nPress ENTER to continue");
    }

    /// Set file mark `c` at the cursor.
    pub(crate) fn set_file_mark(&mut self, c: char) {
        let b = self.bufm();
        b.changes.get_or_insert_with(Vec::new);
        let fm = FileMark { buf: b.id, path: b.path.as_ref().map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone())), pos: b.cursor };
        self.file_marks.insert(c, fm);
    }

    /// File mark `c` when it is in the current buffer.
    pub(crate) fn file_mark_here(&self, c: char) -> Option<Pos> {
        self.file_marks.get(&c).filter(|m| m.buf == self.buf().id).map(|m| m.pos)
    }

    /// Whether file mark `c` is set, in another file than this one.
    pub(crate) fn file_mark_elsewhere(&self, c: char) -> bool {
        self.file_marks.get(&c).is_some_and(|m| m.buf != self.buf().id)
    }

    /// `'A` / `` `A `` to a file mark in another file: a jump, into that
    /// file (opened again if its buffer is gone).
    pub(crate) fn goto_file_mark(&mut self, c: char, linewise: bool) -> Result<(), String> {
        let fm = self.file_marks.get(&c).cloned().ok_or("E20: Mark not set")?;
        let i = match self.bufs.iter().position(|b| b.id == fm.buf) {
            Some(i) => i,
            None => {
                let path = fm.path.clone().ok_or("E20: Mark not set")?;
                self.open(&path)?;
                // `open` made the jump already.
                let id = self.buf().id;
                if let Some(m) = self.file_marks.get_mut(&c) {
                    m.buf = id;
                }
                return self.land(fm.pos, linewise);
            }
        };
        self.set_pcmark();
        self.show_buffer(i);
        self.land(fm.pos, linewise)
    }

    fn land(&mut self, p: Pos, linewise: bool) -> Result<(), String> {
        let b = self.bufm();
        let l = p.line.min(b.last_line());
        let col = if linewise { b.first_non_blank(l) } else { p.col.min(b.line_len(l).saturating_sub(1)) };
        b.cursor = Pos::new(l, col);
        Ok(())
    }

    /// Move the jump lists and file marks of buffer `id` along with change
    /// `c` (from `sync_other_views`).
    pub(crate) fn shift_jumps(&mut self, id: usize, c: &crate::buffer::Change) {
        let wins = self.wins.iter_mut().chain(self.tabs.iter_mut().flat_map(|t| t.wins.iter_mut()));
        for w in wins {
            for j in w.jumps.of_buffer(id) {
                j.pos = c.shift_mark(j.pos, false).unwrap_or(j.pos);
            }
        }
        for m in self.file_marks.values_mut().filter(|m| m.buf == id) {
            m.pos = c.shift_mark(m.pos, false).unwrap_or(m.pos);
        }
    }

    /// The buffers whose edits must be recorded for the jump lists and the
    /// file marks.
    pub(crate) fn jump_buffers(&self) -> Vec<usize> {
        let wins = self.wins.iter().chain(self.tabs.iter().flat_map(|t| t.wins.iter()));
        let mut ids: Vec<usize> = wins.flat_map(|w| w.jumps.list.iter().map(|j| j.buf)).chain(self.file_marks.values().map(|m| m.buf)).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(line: usize, col: usize) -> Jump {
        Jump { buf: 1, pos: Pos::new(line, col) }
    }

    fn lines(l: &JumpList) -> Vec<usize> {
        l.list.iter().map(|j| j.pos.line + 1).collect()
    }

    #[test]
    fn back_and_forth() {
        // `5GG3G` (from lines 1, 5, 10), then CTRL-O from line 3.
        let alive = |_| true;
        let mut l = JumpList::default();
        for n in [0, 4, 9] {
            l.push(j(n, 0));
        }
        assert_eq!(l.step(-1, j(2, 0), alive), Some(j(9, 0)));
        assert_eq!((lines(&l), l.idx), (vec![1, 5, 10, 3], 2));
        assert_eq!(l.step(-1, j(9, 0), alive), Some(j(4, 0)));
        assert_eq!(l.step(1, j(4, 0), alive), Some(j(9, 0)));
        // Too far: nothing moves.
        assert_eq!(l.step(9, j(9, 0), alive), None);
        assert_eq!(l.idx, 2);
        // A jump now goes at the end; the older entry of its line goes.
        l.push(j(9, 0));
        l.clean(j(6, 0), alive);
        assert_eq!((lines(&l), l.idx), (vec![1, 5, 3, 10], 4));
        // `3<C-o>` at the end of [1, 5, 10] from line 3: to line 1.
        let mut l = JumpList::default();
        for n in [0, 4, 9] {
            l.push(j(n, 0));
        }
        assert_eq!(l.step(-3, j(2, 0), alive), Some(j(0, 0)));
        assert_eq!(l.step(-1, j(0, 0), alive), None);
        // An empty list goes nowhere.
        assert_eq!(JumpList::default().step(-1, j(0, 0), alive), None);
    }

    /// Two files: CTRL-O / CTRL-I, file marks, `:jumps`, `:marks`, and a
    /// file mark whose buffer was deleted.
    #[test]
    fn across_files() {
        let dir = std::env::temp_dir().join(format!("kiri-jumps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "a1\na2\na3\na4\n").unwrap();
        std::fs::write(&b, "b1\nb2\n").unwrap();
        let mut e = Editor::new();
        e.open(&a).unwrap();
        let name = |e: &Editor| e.buf().path.as_ref().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        e.feed_str("3GmA");
        e.exec_ex(&format!("e {}", b.display())).unwrap();
        e.feed_str("2G");
        // Back into a.txt, at the line it was left from; and forward again.
        e.feed_str("<C-o><C-o>");
        assert_eq!((name(&e), e.buf().cursor.line), ("a.txt".into(), 2));
        e.feed_str("<Tab>");
        assert_eq!((name(&e), e.buf().cursor.line), ("b.txt".into(), 0));
        e.exec_ex("jumps").unwrap();
        let shown = e.msg.clone().unwrap().0;
        let an = a.display();
        assert_eq!(shown, format!(" jump line  col file/text\n   2     1    0 {an}\n   1     3    0 {an}\n>  0     1    0 b1\n   1     2    0 b2\nPress ENTER to continue"));
        // `:marks` names the file of a file mark in another file.
        e.exec_ex("marks A").unwrap();
        assert_eq!(e.msg.clone().unwrap().0, format!("mark line  col file/text\n A      3    0 {}\nPress ENTER to continue", a.display()));
        // The alternate file is a.txt.
        e.feed_str("<C-^>");
        assert_eq!(name(&e), "a.txt");
        // The buffer of a.txt goes; `'A` opens the file again.
        e.feed_str("<C-^>");
        let ai = e.bufs.iter().position(|x| x.path.as_deref() == Some(a.as_path())).unwrap();
        e.delete_buffer(ai);
        assert_eq!(name(&e), "b.txt");
        e.feed_str("'A");
        assert_eq!((name(&e), e.buf().cursor.line), ("a.txt".into(), 2));
        // An operator cannot reach into another file.
        e.exec_ex(&format!("e {}", b.display())).unwrap();
        e.feed_str("d'A");
        assert_eq!((name(&e), e.buf().line_count()), ("b.txt".into(), 2));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_alternate_file() {
        let mut e = Editor::new();
        assert_eq!(e.exec_ex("e #"), Err("E23: No alternate file".into()));
    }

    #[test]
    fn clean() {
        let mut l = JumpList::default();
        for n in [0, 4, 9, 4] {
            l.push(j(n, 0));
        }
        // The last entry is on the cursor's line: it goes as well.
        l.clean(j(4, 3), |_| true);
        assert_eq!((lines(&l), l.idx), (vec![1, 10], 2));
        // Entries of a buffer that is gone go.
        l.push(Jump { buf: 2, pos: Pos::new(0, 0) });
        l.clean(j(7, 0), |b| b != 2);
        assert_eq!(lines(&l), vec![1, 10]);
        // At most 100 entries, the oldest go.
        let mut l = JumpList::default();
        for n in 0..150 {
            l.push(j(n, 0));
        }
        assert_eq!((l.list.len(), l.list[0].pos.line), (100, 50));
    }
}
