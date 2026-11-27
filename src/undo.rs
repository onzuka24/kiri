//! The undo tree and its file ('undofile').
//!
//! Every node holds the buffer *after* one change (a rope clone is O(1), so
//! this costs memory only for what changed); the root holds the text before
//! the first change. `u` goes to the parent, `CTRL-R` to the child last
//! come from, and `g-` / `g+` / `:undo N` / `:earlier` / `:later` walk the
//! tree to the state with a given sequence number, like Vim.
//!
//! The undo file stores, per node, only the difference from its parent (the
//! replaced range with its old and new text). Loading starts from the text
//! of the file just read, which must hash to what was saved, and rebuilds
//! every node's text by applying the differences along the tree.

use std::cell::OnceCell;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ropey::Rope;

use crate::buffer::{Pos, Snapshot};

/// More nodes than this and the oldest part of the tree is dropped.
const MAX_NODES: usize = 10_000;
pub(crate) const MAGIC: &[u8; 9] = b"KIRIUNDO\x01";

/// The replaced range between a parent's text and a node's.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Diff {
    start: usize,
    removed: String,
    inserted: String,
}

pub struct Node {
    /// The buffer after this change; `snap.cursor` is the cursor before it.
    pub snap: Snapshot,
    pub parent: Option<usize>,
    /// Number of the change (0: the original text).
    pub seq: u64,
    /// When it was made (seconds since the epoch).
    pub time: u64,
    /// The child `CTRL-R` goes to.
    redo: Option<usize>,
    /// Number of the file write that saved this state (0: not written).
    save_nr: u64,
    diff: OnceCell<Diff>,
}

#[derive(Default)]
pub struct UndoTree {
    nodes: Vec<Node>,
    cur: usize,
    last_seq: u64,
    save_count: u64,
}

/// One step along the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Undo,
    /// Redo to this node (`None`: the child last come from).
    Redo(Option<usize>),
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl UndoTree {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Number of states kept.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Sequence number of the current state and of the newest one.
    pub fn seq(&self) -> (u64, u64) {
        (self.nodes.get(self.cur).map_or(0, |n| n.seq), self.last_seq)
    }

    /// Steps of `u` needed to reach the oldest state.
    pub fn depth(&self) -> usize {
        let mut n = 0;
        let mut i = self.cur;
        while let Some(p) = self.nodes.get(i).and_then(|x| x.parent) {
            i = p;
            n += 1;
        }
        n
    }

    pub fn node(&self, i: usize) -> &Node {
        &self.nodes[i]
    }

    pub fn current(&self) -> Option<&Node> {
        self.nodes.get(self.cur)
    }

    fn add(&mut self, snap: Snapshot, parent: Option<usize>) -> usize {
        let seq = if parent.is_some() {
            self.last_seq += 1;
            self.last_seq
        } else {
            self.last_seq
        };
        self.nodes.push(Node { snap, parent, seq, time: now(), redo: None, save_nr: 0, diff: OnceCell::new() });
        let i = self.nodes.len() - 1;
        if let Some(p) = parent {
            self.nodes[p].redo = Some(i);
        }
        i
    }

    /// Record a change from `before` to `after` (both as `Buffer::snapshot`
    /// gives them: `before.cursor` is the cursor before the change).
    pub fn push(&mut self, before: Snapshot, mut after: Snapshot) {
        if self.nodes.is_empty() {
            self.cur = self.add(before.clone(), None);
        } else if self.nodes[self.cur].snap.version == after.version {
            return; // a `sync` already recorded it
        } else if self.nodes[self.cur].snap.version != before.version && !self.came_from(before.version) {
            // The buffer changed without a record: make that a step too, so
            // that every node stays the text it claims to be.
            self.cur = self.add(before.clone(), Some(self.cur));
        }
        after.cursor = before.cursor;
        after.marks = before.marks;
        self.cur = self.add(after, Some(self.cur));
        if self.nodes.len() > MAX_NODES + MAX_NODES / 10 {
            self.prune();
        }
    }

    /// Whether the current state descends from the one with this version:
    /// then a `sync` in the middle of a command (`:s/a/b/ | w`) already
    /// recorded the way from `before` to here, and the rest of the change
    /// goes below it.
    fn came_from(&self, version: u64) -> bool {
        let mut i = self.nodes[self.cur].parent;
        while let Some(p) = i {
            if self.nodes[p].snap.version == version {
                return true;
            }
            i = self.nodes[p].parent;
        }
        false
    }

    /// If the buffer is not the current state (a change that was not
    /// pushed), make what it holds now a state.
    pub fn sync(&mut self, now: Snapshot) {
        if self.nodes.get(self.cur).is_some_and(|n| n.snap.version != now.version) {
            self.cur = self.add(now, Some(self.cur));
        }
    }

    /// The change `CTRL-R` would redo (after `u`: the one just undone).
    pub fn next_redo(&self) -> Option<&Node> {
        self.current().and_then(|n| n.redo).map(|i| &self.nodes[i])
    }

    /// Take one step; returns the state to restore (its `cursor` is the
    /// cursor before the change undone or redone, its `marks` the marks to
    /// put back). `marks` are the lowercase marks now: the change keeps
    /// them for the way back (Vim's `uh_namedm`).
    pub fn step(&mut self, step: Step, marks: Vec<(char, Pos)>) -> Option<Snapshot> {
        let cur = self.nodes.get(self.cur)?;
        match step {
            Step::Undo => {
                let p = cur.parent?;
                let cursor = cur.snap.cursor;
                let back = std::mem::replace(&mut self.nodes[self.cur].snap.marks, marks);
                self.nodes[p].redo = Some(self.cur);
                self.cur = p;
                Some(Snapshot { cursor, marks: back, ..self.nodes[p].snap.clone() })
            }
            Step::Redo(to) => {
                let c = to.or(cur.redo)?;
                if self.nodes.get(c)?.parent != Some(self.cur) {
                    return None;
                }
                let back = std::mem::replace(&mut self.nodes[c].snap.marks, marks);
                self.nodes[self.cur].redo = Some(c);
                self.cur = c;
                Some(Snapshot { marks: back, ..self.nodes[c].snap.clone() })
            }
        }
    }

    /// The steps from the current state to the one numbered `seq`.
    pub fn path_to(&self, seq: u64) -> Option<Vec<Step>> {
        let target = self.nodes.iter().position(|n| n.seq == seq)?;
        let ancestors = |mut i: usize| {
            let mut v = vec![i];
            while let Some(p) = self.nodes[i].parent {
                v.push(p);
                i = p;
            }
            v
        };
        let (up, down) = (ancestors(self.cur), ancestors(target));
        // The first node of `up` that is also above the target.
        let k = up.iter().position(|i| down.contains(i))?;
        let j = down.iter().position(|i| *i == up[k])?;
        let mut steps = vec![Step::Undo; k];
        steps.extend(down[..j].iter().rev().map(|&i| Step::Redo(Some(i))));
        Some(steps)
    }

    /// The state `count` changes earlier (negative) or later in time.
    pub fn seq_by_count(&self, count: i64) -> u64 {
        let (cur, last) = self.seq();
        let oldest = self.nodes.first().map_or(0, |n| n.seq);
        let want = (cur as i64).saturating_add(count).clamp(oldest as i64, last as i64) as u64;
        // Pruning and unrecorded changes leave no gaps, but be safe.
        self.nodes.iter().map(|n| n.seq).filter(|&s| if count < 0 { s <= want } else { s >= want }).min_by_key(|&s| s.abs_diff(want)).unwrap_or(cur)
    }

    /// The newest state made no later than `secs` after (or before, when
    /// negative) the current one.
    pub fn seq_by_time(&self, secs: i64) -> u64 {
        let Some(cur) = self.current() else { return 0 };
        let target = (cur.time as i64).saturating_add(secs);
        let found = self.nodes.iter().filter(|n| n.time as i64 <= target).map(|n| n.seq).max();
        match found {
            Some(s) if secs < 0 || s >= cur.seq => s,
            Some(_) => cur.seq,
            None => self.nodes[0].seq,
        }
    }

    /// The state `count` file writes earlier (negative) or later, like Vim:
    /// with changes since the last write, `:earlier 1f` goes to that write.
    pub fn seq_by_write(&self, count: i64) -> u64 {
        let Some(cur) = self.current() else { return 0 };
        // The last write at or above the current state.
        let mut at = 0;
        let mut i = Some(self.cur);
        while let Some(n) = i.map(|i| &self.nodes[i]) {
            at = at.max(n.save_nr);
            i = n.parent;
        }
        let target = (at as i64).saturating_add(count).saturating_add(i64::from(count < 0 && cur.save_nr == 0));
        if target <= 0 {
            return self.nodes[0].seq;
        }
        if target as u64 > self.save_count {
            return self.last_seq;
        }
        self.nodes.iter().filter(|n| n.save_nr != 0 && n.save_nr <= target as u64).max_by_key(|n| n.save_nr).map_or(self.nodes[0].seq, |n| n.seq)
    }

    /// The current state was written to its file.
    pub fn mark_saved(&mut self) {
        self.save_count += 1;
        if let Some(n) = self.nodes.get_mut(self.cur) {
            n.save_nr = self.save_count;
        }
    }

    /// Drop the oldest states: a node on the way from the root to the
    /// current state becomes the root, far enough down to get under
    /// `MAX_NODES`; branches that leave the path above it go too.
    fn prune(&mut self) {
        let mut path = vec![self.cur];
        while let Some(p) = self.nodes[*path.last().expect("not empty")].parent {
            path.push(p);
        }
        path.reverse();
        let down = (self.nodes.len().saturating_sub(MAX_NODES)).min(path.len() - 1);
        if down == 0 {
            return;
        }
        let root = path[down];
        // Parents come before their children: one pass marks the subtree.
        let mut keep = vec![false; self.nodes.len()];
        keep[root] = true;
        for i in root + 1..self.nodes.len() {
            keep[i] = self.nodes[i].parent.is_some_and(|p| keep[p]);
        }
        let mut map = vec![usize::MAX; self.nodes.len()];
        for (n, i) in (0..self.nodes.len()).filter(|&i| keep[i]).enumerate() {
            map[i] = n;
        }
        let old = std::mem::take(&mut self.nodes);
        for (i, mut node) in old.into_iter().enumerate().filter(|(i, _)| keep[*i]) {
            node.parent = if i == root { None } else { node.parent.map(|p| map[p]) };
            node.redo = node.redo.filter(|r| keep[*r]).map(|r| map[r]);
            if i == root {
                node.diff = OnceCell::new();
            }
            self.nodes.push(node);
        }
        self.cur = map[self.cur];
    }
}

// ---- the undo file -------------------------------------------------------

/// FNV-1a over the text and the "no lines" flag: stable across builds
/// (unlike `DefaultHasher`).
pub fn text_hash(text: &Rope, empty: bool) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for c in text.chunks() {
        feed(c.as_bytes());
    }
    feed(&[u8::from(empty)]);
    h
}

/// Bytes the two texts share at the start, and (of the rest) at the end.
fn common(a: &Rope, b: &Rope) -> (usize, usize) {
    let (mut fa, mut fb) = (a.chunks(), b.chunks());
    let (mut ba, mut bb) = (a.chunks_at_byte(a.len_bytes()).0, b.chunks_at_byte(b.len_bytes()).0);
    common_parts(
        a.len_bytes().min(b.len_bytes()),
        || fa.next().map(str::as_bytes),
        || fb.next().map(str::as_bytes),
        || ba.prev().map(str::as_bytes),
        || bb.prev().map(str::as_bytes),
    )
}

/// `common` on two texts given as their chunks, `next_*` from the start and
/// `prev_*` from the end; `shorter` is the length of the shorter text. The
/// two texts are cut into chunks in different places, so neither loop may
/// take a chunk of one for a chunk of the other (#156: the test
/// `common_however_cut` tries every way of cutting small texts).
fn common_parts<'a>(
    shorter: usize,
    mut next_a: impl FnMut() -> Option<&'a [u8]>,
    mut next_b: impl FnMut() -> Option<&'a [u8]>,
    mut prev_a: impl FnMut() -> Option<&'a [u8]>,
    mut prev_b: impl FnMut() -> Option<&'a [u8]>,
) -> (usize, usize) {
    let mut prefix = 0;
    {
        let (mut sa, mut sb): (&[u8], &[u8]) = (&[], &[]);
        loop {
            if sa.is_empty() {
                sa = next_a().unwrap_or(&[]);
            }
            if sb.is_empty() {
                sb = next_b().unwrap_or(&[]);
            }
            if sa.is_empty() || sb.is_empty() {
                break;
            }
            let n = sa.len().min(sb.len());
            match sa[..n].iter().zip(&sb[..n]).position(|(x, y)| x != y) {
                Some(i) => {
                    prefix += i;
                    break;
                }
                None => {
                    prefix += n;
                    sa = &sa[n..];
                    sb = &sb[n..];
                }
            }
        }
    }
    let limit = shorter - prefix;
    let mut suffix = 0;
    {
        let (mut sa, mut sb): (&[u8], &[u8]) = (&[], &[]);
        while suffix < limit {
            if sa.is_empty() {
                sa = prev_a().unwrap_or(&[]);
            }
            if sb.is_empty() {
                sb = prev_b().unwrap_or(&[]);
            }
            if sa.is_empty() || sb.is_empty() {
                break;
            }
            let n = sa.len().min(sb.len()).min(limit - suffix);
            let (ta, tb) = (&sa[sa.len() - n..], &sb[sb.len() - n..]);
            match ta.iter().rev().zip(tb.iter().rev()).position(|(x, y)| x != y) {
                Some(i) => {
                    suffix += i;
                    break;
                }
                None => {
                    suffix += n;
                    sa = &sa[..sa.len() - n];
                    sb = &sb[..sb.len() - n];
                }
            }
        }
    }
    (prefix, suffix)
}

fn diff(from: &Rope, to: &Rope) -> Diff {
    let (prefix, suffix) = common(from, to);
    // Cut on char boundaries: the shared bytes may end inside a char.
    let start = from.byte_to_char(prefix);
    let end_of = |r: &Rope| {
        let byte = r.len_bytes() - suffix;
        let c = r.byte_to_char(byte);
        if r.char_to_byte(c) < byte {
            c + 1
        } else {
            c
        }
    };
    let (ea, eb) = (end_of(from).max(start), end_of(to).max(start));
    Diff { start, removed: from.slice(start..ea).to_string(), inserted: to.slice(start..eb).to_string() }
}

fn put_u64(w: &mut impl Write, v: u64) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}

fn put_str(w: &mut impl Write, s: &str) -> io::Result<()> {
    put_u64(w, s.len() as u64)?;
    w.write_all(s.as_bytes())
}

fn get_u64(r: &mut impl Read) -> Option<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b).ok()?;
    Some(u64::from_le_bytes(b))
}

fn get_str(r: &mut impl Read, max: u64) -> Option<String> {
    let n = get_u64(r)?;
    if n > max {
        return None;
    }
    // Not `vec![0; n]`: a broken length must not ask for the memory.
    let mut b = Vec::new();
    r.by_ref().take(n).read_to_end(&mut b).ok()?;
    if b.len() as u64 != n {
        return None;
    }
    String::from_utf8(b).ok()
}

const NONE: u64 = u64::MAX;

impl UndoTree {
    /// Write the tree for the buffer whose current text is `text`.
    pub fn write(&self, w: &mut impl Write, text: &Rope, empty: bool) -> io::Result<()> {
        w.write_all(MAGIC)?;
        put_u64(w, text_hash(text, empty))?;
        for v in [self.nodes.len() as u64, self.cur as u64, self.last_seq, self.save_count] {
            put_u64(w, v)?;
        }
        for n in &self.nodes {
            let opt = |o: Option<usize>| o.map_or(NONE, |v| v as u64);
            for v in [opt(n.parent), n.seq, n.time, n.save_nr, opt(n.redo), n.snap.cursor.line as u64, n.snap.cursor.col as u64, u64::from(n.snap.empty)] {
                put_u64(w, v)?;
            }
            if let Some(p) = n.parent {
                let d = n.diff.get_or_init(|| diff(&self.nodes[p].snap.text, &n.snap.text));
                put_u64(w, d.start as u64)?;
                put_str(w, &d.removed)?;
                put_str(w, &d.inserted)?;
            }
        }
        Ok(())
    }

    /// Read a tree written by `write` for a buffer that now holds `text` at
    /// version `version`. `None` if the file is for another text or broken.
    pub fn read(r: &mut impl Read, text: &Rope, empty: bool, version: u64, mut fresh_version: impl FnMut() -> u64) -> Option<UndoTree> {
        let mut magic = [0u8; 9];
        r.read_exact(&mut magic).ok()?;
        if &magic != MAGIC || get_u64(r)? != text_hash(text, empty) {
            return None;
        }
        let (count, cur, last_seq, save_count) = (get_u64(r)? as usize, get_u64(r)? as usize, get_u64(r)?, get_u64(r)?);
        if cur >= count || count > MAX_NODES * 2 {
            return None;
        }
        struct Raw {
            parent: Option<usize>,
            seq: u64,
            time: u64,
            save_nr: u64,
            redo: Option<usize>,
            cursor: Pos,
            empty: bool,
            diff: Option<Diff>,
        }
        // No string can be longer than the texts involved allow; a generous
        // bound keeps a broken file from asking for all memory.
        let max = 1 << 32;
        let mut raws = Vec::with_capacity(count);
        for i in 0..count {
            let opt = |v: u64| (v != NONE).then_some(v as usize);
            let (parent, seq, time, save_nr, redo) = (opt(get_u64(r)?), get_u64(r)?, get_u64(r)?, get_u64(r)?, opt(get_u64(r)?));
            let cursor = Pos::new(get_u64(r)? as usize, get_u64(r)? as usize);
            let node_empty = get_u64(r)? != 0;
            // Parents come first, and only node 0 is a root.
            if parent.is_some_and(|p| p >= i) || parent.is_none() != (i == 0) || redo.is_some_and(|c| c >= count) {
                return None;
            }
            let diff = match parent {
                Some(_) => Some(Diff { start: get_u64(r)? as usize, removed: get_str(r, max)?, inserted: get_str(r, max)? }),
                None => None,
            };
            raws.push(Raw { parent, seq, time, save_nr, redo, cursor, empty: node_empty, diff });
        }
        // Texts: from the current node up to the root, then down everywhere.
        let mut texts: Vec<Option<Rope>> = vec![None; count];
        texts[cur] = Some(text.clone());
        let mut i = cur;
        while let Some(p) = raws[i].parent {
            let d = raws[i].diff.as_ref()?;
            let mut t = texts[i].clone()?;
            let end = d.start + d.inserted.chars().count();
            if end > t.len_chars() || t.slice(d.start..end) != d.inserted.as_str() {
                return None;
            }
            t.remove(d.start..end);
            t.insert(d.start, &d.removed);
            texts[p] = Some(t);
            i = p;
        }
        for i in 1..count {
            if texts[i].is_some() {
                continue;
            }
            let d = raws[i].diff.as_ref()?;
            let mut t = texts[raws[i].parent?].clone()?;
            let end = d.start + d.removed.chars().count();
            if end > t.len_chars() || t.slice(d.start..end) != d.removed.as_str() {
                return None;
            }
            t.remove(d.start..end);
            t.insert(d.start, &d.inserted);
            texts[i] = Some(t);
        }
        let nodes = raws
            .into_iter()
            .zip(texts)
            .enumerate()
            .map(|(i, (raw, text))| {
                let diff = OnceCell::new();
                if let Some(d) = raw.diff {
                    let _ = diff.set(d);
                }
                Some(Node {
                    snap: Snapshot { text: text?, cursor: raw.cursor, version: if i == cur { version } else { fresh_version() }, empty: raw.empty, fog: Vec::new(), marks: Vec::new() },
                    parent: raw.parent,
                    seq: raw.seq,
                    time: raw.time,
                    redo: raw.redo,
                    save_nr: raw.save_nr,
                    diff,
                })
            })
            .collect::<Option<Vec<Node>>>()?;
        Some(UndoTree { nodes, cur, last_seq, save_count })
    }
}

/// Where the undo file of `file` goes in `dir`: the full path with `/`
/// turned into `%`, as Vim does for an 'undodir' ending in `//`.
pub fn file_for(dir: &Path, file: &Path) -> PathBuf {
    let full = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    dir.join(full.to_string_lossy().replace('/', "%"))
}

/// Neovim's place for it, under kiri's name: `$XDG_STATE_HOME/kiri/undo`.
pub fn default_dir() -> PathBuf {
    state_dir().join("undo")
}

/// kiri's directory for state: `$XDG_STATE_HOME/kiri`, else
/// `~/.local/state/kiri`.
pub fn state_dir() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state")))
        .unwrap_or_else(|| PathBuf::from("."));
    state.join("kiri")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(text: &str, version: u64) -> Snapshot {
        Snapshot { text: Rope::from_str(text), cursor: Pos::default(), version, empty: false, fog: Vec::new(), marks: Vec::new() }
    }

    /// 0 -> 1 -> 2, then from 1: 3 -> 4 (as in the notes on Neovim).
    fn tree() -> UndoTree {
        let mut t = UndoTree::default();
        t.push(snap("abcdef", 10), snap("bcdef", 11));
        t.push(snap("bcdef", 11), snap("cdef", 12));
        t.step(Step::Undo, Vec::new());
        t.push(snap("bcdef", 11), snap("bcdef!", 13));
        t.push(snap("bcdef!", 13), snap("bcde!", 14));
        t
    }

    fn go(t: &mut UndoTree, seq: u64) -> String {
        let mut text = String::new();
        for s in t.path_to(seq).unwrap() {
            text = t.step(s, Vec::new()).unwrap().text.to_string();
        }
        text
    }

    #[test]
    fn branches_and_time_travel() {
        let mut t = tree();
        assert_eq!(t.seq(), (4, 4));
        assert_eq!(t.depth(), 3);
        // Chronological: 4 -> 3 -> 2 (the other branch) -> 1 -> 0.
        assert_eq!(go(&mut t, 3), "bcdef!");
        assert_eq!(go(&mut t, 2), "cdef");
        assert_eq!(t.seq_by_count(-1), 1);
        assert_eq!(go(&mut t, 1), "bcdef");
        // Redo follows the branch last come from.
        assert_eq!(t.step(Step::Redo(None), Vec::new()).unwrap().text.to_string(), "cdef");
        assert!(t.step(Step::Redo(None), Vec::new()).is_none());
        assert_eq!(go(&mut t, 0), "abcdef");
        assert!(t.step(Step::Undo, Vec::new()).is_none());
        assert_eq!(t.seq_by_count(-5), 0);
        assert_eq!(t.seq_by_count(9), 4);
        assert!(t.path_to(9).is_none());
        assert_eq!(go(&mut t, 4), "bcde!");
    }

    #[test]
    fn unrecorded_changes_become_a_step() {
        let mut t = UndoTree::default();
        t.push(snap("a", 1), snap("ab", 2));
        // The buffer went to "abX" (version 3) without a push.
        t.push(snap("abX", 3), snap("abXY", 4));
        assert_eq!(t.seq(), (3, 3));
        assert_eq!(t.step(Step::Undo, Vec::new()).unwrap().text.to_string(), "abX");
        assert_eq!(t.step(Step::Undo, Vec::new()).unwrap().text.to_string(), "ab");
    }

    #[test]
    fn a_state_recorded_in_the_middle_of_a_command() {
        // `:s/a/b/ | w | s/c/d/`: the write records "ab" before the command
        // ends, and the command then pushes its whole change.
        let mut t = UndoTree::default();
        t.push(snap("a", 1), snap("ab", 2));
        t.sync(snap("abX", 3));
        t.push(snap("ab", 2), snap("abXY", 4));
        assert_eq!(t.seq(), (3, 3));
        assert_eq!(t.step(Step::Undo, Vec::new()).unwrap().text.to_string(), "abX");
        assert_eq!(t.step(Step::Undo, Vec::new()).unwrap().text.to_string(), "ab");
        assert_eq!(t.step(Step::Undo, Vec::new()).unwrap().text.to_string(), "a");
        // Nothing more happened after the write: no second state.
        t.sync(snap("abXYZ", 5));
        t.push(snap("abXY", 4), snap("abXYZ", 5));
        assert_eq!(t.seq(), (4, 4));
    }

    #[test]
    fn by_time_and_by_write() {
        let mut t = tree();
        for (i, n) in t.nodes.iter_mut().enumerate() {
            n.time = 1000 + 10 * i as u64; // seq 0..4 at 1000, 1010, ...
        }
        assert_eq!(t.seq_by_time(-15), 2); // 1040 - 15: the newest by 1025
        assert_eq!(t.seq_by_time(-100), 0);
        assert_eq!(t.seq_by_time(100), 4);
        // Nothing written: to the original, and to the newest.
        assert_eq!(t.seq_by_write(-1), 0);
        assert_eq!(t.seq_by_write(1), 4);
        go(&mut t, 1);
        t.mark_saved(); // write 1 at state 1
        go(&mut t, 4);
        assert_eq!(t.seq_by_write(-1), 1, "changes since the write: back to it");
        t.mark_saved(); // write 2 at state 4
        assert_eq!(t.seq_by_write(-1), 1);
        assert_eq!(t.seq_by_write(-2), 0);
        go(&mut t, 1);
        assert_eq!(t.seq_by_write(1), 4);
    }

    #[test]
    fn file_round_trip() {
        let mut t = tree();
        go(&mut t, 2);
        t.mark_saved();
        let text = Rope::from_str("cdef");
        let mut bytes = Vec::new();
        t.write(&mut bytes, &text, false).unwrap();
        let mut v = 100;
        let mut back = UndoTree::read(&mut bytes.as_slice(), &text, false, 77, || {
            v += 1;
            v
        })
        .unwrap();
        assert_eq!(back.seq(), (2, 4));
        assert_eq!(back.current().unwrap().snap.version, 77);
        for (a, b) in t.nodes.iter().zip(&back.nodes) {
            assert_eq!((a.snap.text.to_string(), a.parent, a.seq, a.save_nr), (b.snap.text.to_string(), b.parent, b.seq, b.save_nr));
        }
        assert_eq!(go(&mut back, 4), "bcde!");
        // Another text, or a damaged file: no tree.
        assert!(UndoTree::read(&mut bytes.as_slice(), &Rope::from_str("cdeX"), false, 1, || 1).is_none());
        assert!(UndoTree::read(&mut &bytes[..bytes.len() - 3], &text, false, 1, || 1).is_none());
        assert!(UndoTree::read(&mut &b"junk"[..], &text, false, 1, || 1).is_none());
    }

    #[test]
    fn diffs_cut_on_char_boundaries() {
        // "あ" and "い" share their first two bytes; "é" / "è" their first.
        for (a, b) in [("xあy", "xいy"), ("é", "è"), ("ab", "abab"), ("abab", "ab"), ("", "x"), ("same", "same"), ("日本語", "日本人")] {
            let (ra, rb) = (Rope::from_str(a), Rope::from_str(b));
            let d = diff(&ra, &rb);
            let mut t = ra.clone();
            t.remove(d.start..d.start + d.removed.chars().count());
            t.insert(d.start, &d.inserted);
            assert_eq!(t.to_string(), b, "{a:?} -> {b:?}: {d:?}");
        }
    }

    /// `common` on every pair of texts of up to 4 bytes of two values, each
    /// cut into up to 3 chunks in every way (#156). Every input up to that
    /// size, as a model checker would; Kani took more than 5 minutes on 2
    /// bytes, this takes milliseconds. Without empty chunks (ropey gives
    /// none in a text that is not empty) it finds the longest common start
    /// and end; with them it may find less, but what it finds is common and
    /// the two do not overlap, so the diff still gives the text back.
    #[test]
    fn common_however_cut() {
        fn texts() -> Vec<Vec<u8>> {
            (0..=4).flat_map(|n| (0..1u32 << n).map(move |bits| (0..n).map(|i| (bits >> i & 1) as u8).collect())).collect()
        }
        // The chunks of `t` cut at `c0 <= c1`: `[0, c0)`, `[c0, c1)`, `[c1, len)`.
        fn cuts(t: &[u8]) -> Vec<[&[u8]; 3]> {
            let n = t.len();
            (0..=n).flat_map(|c0| (c0..=n).map(move |c1| [&t[..c0], &t[c0..c1], &t[c1..]])).collect()
        }
        fn parts(a: &[&[u8]; 3], b: &[&[u8]; 3], skip: bool, shorter: usize) -> (usize, usize) {
            let keep = |c: &&&[u8]| !(skip && c.is_empty());
            let (mut fa, mut fb) = (a.iter().filter(keep), b.iter().filter(keep));
            let (mut ba, mut bb) = (a.iter().rev().filter(keep), b.iter().rev().filter(keep));
            common_parts(shorter, || fa.next().copied(), || fb.next().copied(), || ba.next().copied(), || bb.next().copied())
        }
        let all = texts();
        let mut tried = 0;
        for a in &all {
            for b in &all {
                let shorter = a.len().min(b.len());
                let p = (0..shorter).take_while(|&i| a[i] == b[i]).count();
                let s = (0..shorter - p).take_while(|&i| a[a.len() - 1 - i] == b[b.len() - 1 - i]).count();
                for ca in cuts(a) {
                    for cb in cuts(b) {
                        assert_eq!(parts(&ca, &cb, true, shorter), (p, s), "{ca:?} {cb:?}");
                        let (q, t) = parts(&ca, &cb, false, shorter);
                        assert!(q + t <= shorter && a[..q] == b[..q] && a[a.len() - t..] == b[b.len() - t..], "{ca:?} {cb:?} with empty chunks");
                        tried += 1;
                    }
                }
            }
        }
        assert_eq!(tried, 351 * 351);
    }

    #[test]
    fn old_states_are_dropped() {
        let mut t = UndoTree::default();
        let n = MAX_NODES + MAX_NODES / 10 + 5;
        for i in 0..n as u64 {
            t.push(snap(&format!("v{i}"), i), snap(&format!("v{}", i + 1), i + 1));
        }
        assert!(t.nodes.len() <= MAX_NODES + MAX_NODES / 10);
        assert_eq!(t.seq().0, n as u64);
        assert_eq!(t.step(Step::Undo, Vec::new()).unwrap().text.to_string(), format!("v{}", n - 1));
        // The oldest state left is the new root.
        let oldest = t.nodes[0].seq;
        assert!(oldest > 0);
        assert_eq!(t.seq_by_count(-(n as i64)), oldest);
    }
}
