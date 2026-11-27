//! Finding files and buffers by part of their names (#33), in a popup.
//! `<Plug>(kiri-find-files)` (`:Files`): the files under the working
//! directory, read once when it opens, on a thread of their own so that a
//! large tree never stops the typing; `.gitignore` files are read (the
//! usual patterns), `.git` is left out. `<Plug>(kiri-find-buffers)`
//! (`:Buffers`): the buffers.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::editor::{Editor, Waker};
use crate::popup::{Owner, Popup};

/// Past this many files the list stops growing.
const MAX_FILES: usize = 200_000;
/// Files are sent to the editor in batches of this many.
const BATCH: usize = 2_000;

/// What the thread making the list sends.
pub enum Batch {
    Files(Vec<String>),
    Done,
}

/// The list being made, while the files popup is open.
#[derive(Default)]
pub struct Finder {
    rx: Option<Receiver<Batch>>,
}

/// One line of a `.gitignore`.
#[derive(Clone, Debug)]
struct Rule {
    /// The directory of the `.gitignore`, relative to the root ("" or
    /// "dir/").
    base: String,
    pat: Vec<char>,
    negate: bool,
    dir_only: bool,
    /// Has a `/` before its end: matched against the path from `base`,
    /// not against the name alone.
    anchored: bool,
}

fn parse_rules(text: &str, base: &str) -> Vec<Rule> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut l = line.trim_end();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let negate = l.starts_with('!');
        if negate {
            l = &l[1..];
        }
        let l = l.strip_prefix('\\').unwrap_or(l);
        let dir_only = l.ends_with('/');
        let l = l.trim_end_matches('/');
        let anchored = l.contains('/');
        let l = l.strip_prefix('/').unwrap_or(l);
        if !l.is_empty() {
            out.push(Rule { base: base.to_string(), pat: l.chars().collect(), negate, dir_only, anchored });
        }
    }
    out
}

/// Whether `rel` (a path from the root, no leading `/`) is ignored: the
/// last rule that matches decides.
fn ignored(rules: &[Rule], rel: &str, is_dir: bool) -> bool {
    let mut out = false;
    for r in rules {
        if r.dir_only && !is_dir {
            continue;
        }
        let Some(sub) = rel.strip_prefix(r.base.as_str()) else { continue };
        let text: Vec<char> = if r.anchored { sub.chars().collect() } else { sub.rsplit('/').next().unwrap_or(sub).chars().collect() };
        if glob(&r.pat, &text) {
            out = !r.negate;
        }
    }
    out
}

/// Git's patterns: `*` and `?` stop at `/`, `**` does not, `[...]` is a
/// class (`!` or `^` to negate, `a-z` ranges).
fn glob(p: &[char], t: &[char]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some('*') if p.get(1) == Some(&'*') => {
            let rest = if p.get(2) == Some(&'/') { &p[3..] } else { &p[2..] };
            (0..=t.len()).any(|i| glob(rest, &t[i..]))
        }
        Some('*') => {
            for i in 0..=t.len() {
                if glob(&p[1..], &t[i..]) {
                    return true;
                }
                if i < t.len() && t[i] == '/' {
                    break;
                }
            }
            false
        }
        Some('?') => !t.is_empty() && t[0] != '/' && glob(&p[1..], &t[1..]),
        Some('[') => {
            let Some(end) = p.iter().skip(2).position(|&c| c == ']').map(|e| e + 2) else { return !t.is_empty() && t[0] == '[' && glob(&p[1..], &t[1..]) };
            let Some(&c) = t.first() else { return false };
            let class = &p[1..end];
            let (neg, class) = match class.first() {
                Some('!' | '^') => (true, &class[1..]),
                _ => (false, class),
            };
            let mut hit = false;
            let mut i = 0;
            while i < class.len() {
                if i + 2 < class.len() && class[i + 1] == '-' {
                    hit |= class[i] <= c && c <= class[i + 2];
                    i += 3;
                } else {
                    hit |= class[i] == c;
                    i += 1;
                }
            }
            hit != neg && c != '/' && glob(&p[end + 1..], &t[1..])
        }
        Some(&c) => t.first() == Some(&c) && glob(&p[1..], &t[1..]),
    }
}

/// List the files under `root` (paths relative to it, directories in name
/// order), sending them in batches; stops when nobody listens any more.
fn walk(root: &Path, tx: &Sender<Batch>, wake: Option<&Waker>) {
    let mut stack: Vec<(String, Vec<Rule>)> = vec![(String::new(), Vec::new())];
    let mut batch = Vec::new();
    let mut count = 0;
    while let Some((dir, mut rules)) = stack.pop() {
        if let Ok(text) = fs::read_to_string(root.join(&dir).join(".gitignore")) {
            rules.extend(parse_rules(&text, &dir));
        }
        let Ok(rd) = fs::read_dir(root.join(&dir)) else { continue };
        let mut entries: Vec<(String, bool)> = rd.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
        entries.sort();
        let mut subdirs = Vec::new();
        for (name, is_dir) in entries {
            if name == ".git" {
                continue;
            }
            let rel = format!("{dir}{name}");
            if ignored(&rules, &rel, is_dir) {
                continue;
            }
            if is_dir {
                subdirs.push(format!("{rel}/"));
            } else {
                batch.push(rel);
                count += 1;
                if batch.len() >= BATCH {
                    if tx.send(Batch::Files(std::mem::take(&mut batch))).is_err() {
                        return;
                    }
                    if let Some(w) = wake {
                        w();
                    }
                }
                if count >= MAX_FILES {
                    stack.clear();
                    subdirs.clear();
                    break;
                }
            }
        }
        // Depth first, in name order.
        for d in subdirs.into_iter().rev() {
            stack.push((d, rules.clone()));
        }
    }
    let _ = tx.send(Batch::Files(batch));
    let _ = tx.send(Batch::Done);
    if let Some(w) = wake {
        w();
    }
}

impl Editor {
    /// `<Plug>(kiri-find-files)` / `:Files`: the files under `root`.
    pub fn find_files(&mut self, root: &Path) {
        let (tx, rx) = mpsc::channel();
        let (root2, wake) = (root.to_path_buf(), self.waker.clone());
        std::thread::spawn(move || walk(&root2, &tx, wake.as_ref()));
        self.finder.rx = Some(rx);
        let mut p = Popup::new("Files", Owner::Files(root.to_path_buf()), Vec::new());
        p.loading = true;
        self.open_popup(p);
        self.finder_take();
    }

    /// `<Plug>(kiri-find-buffers)` / `:Buffers`: the buffers, the current
    /// one last (the one to go to is most likely another).
    pub fn find_buffers(&mut self) {
        let mut order: Vec<usize> = (0..self.bufs.len()).filter(|&i| i != self.cur).collect();
        order.push(self.cur);
        let names = order.iter().map(|&i| self.bufs[i].display_name()).collect();
        let ids = order.iter().map(|&i| self.bufs[i].id).collect();
        self.open_popup(Popup::new("Buffers", Owner::Buffers(ids), names));
    }

    /// Take the files the thread has found so far (on each key, and when
    /// the thread wakes the screen's loop).
    pub(crate) fn finder_take(&mut self) {
        let Some(rx) = &self.finder.rx else { return };
        let files_open = matches!(self.popup.as_ref().map(|p| &p.owner), Some(Owner::Files(_)));
        if !files_open {
            // Closed: dropping the receiver stops the thread.
            self.finder.rx = None;
            return;
        }
        let mut more = Vec::new();
        let mut done = false;
        for b in rx.try_iter() {
            match b {
                Batch::Files(f) => more.extend(f),
                Batch::Done => done = true,
            }
        }
        if let Some(p) = self.popup.as_mut() {
            if !more.is_empty() {
                p.add(more);
            }
            if done {
                p.loading = false;
            }
        }
        if done {
            self.finder.rx = None;
        }
    }

    pub(crate) fn finder_open_file(&mut self, root: &Path, name: &str) {
        let path: PathBuf = root.join(name);
        if let Err(e) = self.open(&path) {
            self.error(e);
        }
    }

    pub(crate) fn finder_open_buffer(&mut self, id: usize) {
        if let Some(i) = self.bufs.iter().position(|b| b.id == id) {
            self.switch_buffer(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ig(text: &str, rel: &str, dir: bool) -> bool {
        ignored(&parse_rules(text, ""), rel, dir)
    }

    #[test]
    fn gitignore() {
        assert!(ig("target", "target", true));
        assert!(ig("target", "a/target", true));
        assert!(ig("/target", "target", true));
        assert!(!ig("/target", "a/target", true));
        assert!(ig("build/", "build", true));
        assert!(!ig("build/", "build", false));
        assert!(ig("*.log", "x/y/z.log", false));
        assert!(!ig("*.log\n!keep.log", "keep.log", false));
        assert!(ig("doc/*.txt", "doc/a.txt", false));
        assert!(!ig("doc/*.txt", "doc/x/a.txt", false));
        assert!(ig("doc/**/a.txt", "doc/x/y/a.txt", false));
        assert!(ig("**/foo", "a/b/foo", false));
        assert!(ig("f[0-9].c", "f7.c", false));
        assert!(!ig("f[!0-9].c", "f7.c", false));
        assert!(!ig("# comment\n\n", "# comment", false));
        // A nested .gitignore speaks for its own directory only.
        let r = parse_rules("*.tmp", "sub/");
        assert!(ignored(&r, "sub/a.tmp", false));
        assert!(!ignored(&r, "a.tmp", false));
    }

    #[test]
    fn files_popup() {
        let root = std::env::temp_dir().join(format!("kiri-finder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for f in ["src/main.rs", "src/editor.rs", "README.md", "target/debug/kiri", ".git/config", "notes.log", "sub/x.tmp", "sub/y.rs"] {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "x\n").unwrap();
        }
        fs::write(root.join(".gitignore"), "/target\n*.log\n").unwrap();
        fs::write(root.join("sub/.gitignore"), "*.tmp\n").unwrap();
        let mut e = Editor::new();
        e.find_files(&root);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while e.popup.as_ref().unwrap().loading && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
            e.finder_take();
        }
        let p = e.popup.as_ref().unwrap();
        assert_eq!(p.items, vec![".gitignore", "README.md", "src/editor.rs", "src/main.rs", "sub/.gitignore", "sub/y.rs"]);
        // Narrow, choose, open.
        e.feed_str("edi<CR>");
        assert!(e.popup.is_none());
        assert_eq!(e.buf().path.as_deref(), Some(root.join("src/editor.rs").as_path()));
        // Buffers: the current one last.
        e.find_buffers();
        assert_eq!(e.popup.as_ref().unwrap().items.last().unwrap(), &root.join("src/editor.rs").display().to_string());
        e.feed_str("<Esc>");
        fs::remove_dir_all(&root).unwrap();
    }

    /// The buffer chosen is scrolled to its cursor (#184). It comes with
    /// the cursor and `top` it had in a window of the whole width, where its
    /// lines did not wrap; in a third of the width each takes 3 rows, and
    /// nothing scrolled after `<CR>` in the popup.
    #[test]
    fn chosen_buffer_scrolls() {
        let mut e = Editor::new();
        e.bufs[0] = crate::buffer::Buffer::from_text(&(0..8).map(|i| format!("{i} {}", "x".repeat(30))).collect::<Vec<_>>().join("\n"));
        e.resize(40, 12);
        e.feed_str("G");
        assert_eq!((e.buf().cursor.line, e.buf().top), (7, 0));
        e.feed_str(":enew<CR>:vs<CR>:vs<CR>");
        e.find_buffers();
        e.feed_str("<CR>");
        assert_eq!((e.cur, e.buf().cursor.line), (0, 7));
        // The lines from `top` to the cursor's fit in the window.
        let w = e.width;
        let rows: usize = (e.buf().top..=7).map(|l| crate::wrap::rows(e.buf(), l, w, 8)).sum();
        assert!(rows <= e.text_height, "top {}: {rows} rows in a window of {}x{}", e.buf().top, w, e.text_height);
    }
}
