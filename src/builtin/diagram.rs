//! Mermaid diagrams (#36). `:Diagram` draws the Mermaid source of the
//! buffer (file type `mermaid`) or of the ```` ```mermaid ```` block under
//! the cursor to an image with 'diagramprg', on a thread of its own (made
//! the first time), and opens the image: in a window of kiri when the
//! terminal draws pictures (Ghostty, `builtin::picture`), else with
//! 'openprg' (`builtin::open_external`). The images are kept in the cache
//! directory under a name made from the program and the source (for a file,
//! its path): a diagram drawn before opens at once, and a file drawn again
//! when it is written goes to the same image, so a viewer that reloads (and
//! the picture in kiri) follows. The Markdown preview shows a block drawn
//! before as a picture (`Editor::diagram_png`), and writing a Markdown file
//! that has a preview draws its blocks not drawn yet. 'diagramtext' draws
//! a diagram as text, for the preview (`Editor::diagram_text`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::editor::Editor;
use crate::popup::{Owner, Popup};

/// Where the default 'diagramprg' comes from.
const GET_MMDC: &str = "npm i -g @mermaid-js/mermaid-cli";

/// The shell's answer when there is no such program.
const NOT_FOUND: i32 = 127;

struct Job {
    cmd: String,
    img: PathBuf,
    /// Written once the image is drawn: the source it was drawn from.
    stamp: PathBuf,
    src: String,
    open: bool,
}

struct Done {
    img: PathBuf,
    src: String,
    open: bool,
    /// `Err(None)`: the program is not there.
    res: Result<(), Option<String>>,
}

/// A text drawing for the thread: its key, the program, the source, the
/// cache file.
type TextJob = (u64, String, String, PathBuf);

#[derive(Default)]
pub struct Diagrams {
    thread: Option<(Sender<Job>, Receiver<Done>)>,
    /// The files drawn in this session (canonical paths): writing one of
    /// them draws it again.
    files: Vec<PathBuf>,
    /// The text drawings asked for in this session, by key; None where the
    /// program failed (not run again until the source or the program
    /// changes).
    texts: RefCell<HashMap<u64, Option<Vec<String>>>>,
    /// With a screen, text drawings run on a thread of their own (made
    /// the first time): the keys sent to it and not drawn yet, and the
    /// number of drawings it has finished (the preview is made again when
    /// that changes; `Diagrams::text_gen`).
    texter: RefCell<Option<Sender<TextJob>>>,
    pending: RefCell<HashSet<u64>>,
    /// The keys the thread's program failed on (it writes no cache file):
    /// not sent again, like `texts`' None.
    failed: Arc<Mutex<HashSet<u64>>>,
    done: Arc<AtomicU64>,
    seen: Cell<u64>,
    /// The images drawn in this session (the preview is made again when
    /// that changes; `Diagrams::gen`).
    images: u64,
    /// The cache directory, when not the usual one (tests).
    pub dir: Option<PathBuf>,
}

impl Diagrams {
    /// How many text drawings the thread has finished: what the preview
    /// compares to know a mermaid block's drawing came.
    pub fn text_gen(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    /// How many drawings (text or images) have finished: what the preview
    /// compares to know a mermaid block's drawing came.
    pub fn gen(&self) -> u64 {
        self.text_gen() + self.images
    }

    fn cache(&self) -> PathBuf {
        self.dir.clone().unwrap_or_else(|| {
            std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
                .unwrap_or_else(|| PathBuf::from("."))
                .join("kiri")
                .join("diagrams")
        })
    }
}

/// FNV-1a of the program and what names the diagram.
fn key(prg: &str, what: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in prg.bytes().chain([0]).chain(what.bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', r"'\''"))
}

/// Whether the first word of `prg` is a program that can be run (a path,
/// or a name on `PATH`). Anything else is left to the shell.
fn found(prg: &str) -> bool {
    let Some(w) = prg.split_whitespace().next() else { return false };
    if w.contains(['=', '\'', '"', '$', '%']) {
        return true;
    }
    if w.contains('/') {
        return Path::new(w).is_file();
    }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(w).is_file()))
}

/// Run `cmd` with `sh`, `input` on its standard input: its standard output,
/// or why it failed (`None`: no such program).
fn sh(cmd: &str, input: Option<&str>) -> Result<String, Option<String>> {
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Some(e.to_string()))?;
    let writer = input.map(|s| {
        let (mut w, s) = (child.stdin.take().expect("piped"), s.to_string());
        std::thread::spawn(move || {
            let _ = w.write_all(s.as_bytes());
        })
    });
    let out = child.wait_with_output().map_err(|e| Some(e.to_string()))?;
    if let Some(w) = writer {
        let _ = w.join();
    }
    match out.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Some(NOT_FOUND) => Err(None),
        code => {
            let err = String::from_utf8_lossy(&out.stderr);
            let line = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            Err(Some(if line.is_empty() { format!("exit {}", code.unwrap_or(-1)) } else { line }))
        }
    }
}

fn draw(job: &Job) -> Result<(), Option<String>> {
    sh(&job.cmd, None)?;
    if !job.img.is_file() {
        return Err(Some(format!("no image at {}", job.img.display())));
    }
    fs::write(&job.stamp, &job.src).map_err(|e| Some(e.to_string()))
}

fn start(wake: Option<crate::editor::Waker>) -> (Sender<Job>, Receiver<Done>) {
    let (jobs, rx) = mpsc::channel::<Job>();
    let (tx, done) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            let res = draw(&job);
            if tx.send(Done { img: job.img, src: job.src, open: job.open, res }).is_err() {
                break;
            }
            if let Some(w) = &wake {
                w();
            }
        }
    });
    (jobs, done)
}

/// The fenced blocks of `lines`: the line of the opening fence, the line of
/// the closing one (the body is between them), and whether it is a
/// ```` ```mermaid ```` block. A block not closed runs to the end.
fn fences(lines: &[String]) -> Vec<(usize, usize, bool)> {
    let mut v = Vec::new();
    // (first line, fence character, fence length, is mermaid)
    let mut open: Option<(usize, char, usize, bool)> = None;
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim_start_matches(' ');
        let fence = (l.len() - t.len() <= 3).then(|| t.chars().next()).flatten().filter(|&c| c == '`' || c == '~');
        let run = fence.map_or(0, |c| t.chars().take_while(|&x| x == c).count());
        match open {
            None if run >= 3 => {
                let info = t[run..].trim();
                open = Some((i, fence.unwrap(), run, info.split_whitespace().next() == Some("mermaid")));
            }
            Some((start, c, n, mermaid)) if fence == Some(c) && run >= n && t[run..].trim().is_empty() => {
                v.push((start, i, mermaid));
                open = None;
            }
            _ => {}
        }
    }
    if let Some((start, _, _, mermaid)) = open {
        v.push((start, lines.len(), mermaid));
    }
    v
}

/// The lines of the ```` ```mermaid ```` block that line `at` is in (its
/// fences too), without the fences.
pub fn block_at(lines: &[String], at: usize) -> Option<Vec<String>> {
    let &(start, end, mermaid) = fences(lines).iter().find(|f| f.0 <= at && at <= f.1)?;
    mermaid.then(|| lines[start + 1..end].to_vec())
}

/// The bodies of the ```` ```mermaid ```` blocks of `lines`.
fn blocks(lines: &[String]) -> Vec<Vec<String>> {
    fences(lines).into_iter().filter(|f| f.2).map(|(start, end, _)| lines[start + 1..end].to_vec()).collect()
}

/// The source of a block, as it is drawn: each line with its newline (the
/// Markdown preview makes it the same way, to find the same image).
pub fn source<S: AsRef<str>>(lines: &[S]) -> String {
    lines.iter().map(|l| format!("{}\n", l.as_ref())).collect()
}

impl Editor {
    /// `:Diagram`: draw the diagram of the buffer or of the block under the
    /// cursor, and open it.
    pub fn diagram(&mut self) -> Result<(), String> {
        let b = self.buf();
        if b.opt.filetype == "mermaid" {
            let src = format!("{}\n", b.text);
            let file = b.path.as_ref().map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
            if let Some(f) = &file {
                if !self.diagrams.files.contains(f) {
                    self.diagrams.files.push(f.clone());
                }
            }
            return self.draw_diagram(src, file.as_deref(), true);
        }
        let lines: Vec<String> = (0..b.text.len_lines()).map(|i| b.line_string(i)).collect();
        let Some(block) = block_at(&lines, b.cursor.line) else { return Err("no Mermaid diagram here (a .mmd file, or a ```mermaid block)".into()) };
        self.draw_diagram(source(&block), None, true)
    }

    /// The files of a drawing of `src` (of `file`, when it is one): the
    /// source given to 'diagramprg', the image, and the stamp written once
    /// it is drawn.
    fn diagram_files(&self, src: &str, file: Option<&Path>) -> (PathBuf, PathBuf, PathBuf) {
        let k = key(&self.set.diagramprg, &file.map_or_else(|| src.to_string(), |f| f.display().to_string()));
        let dir = self.diagrams.cache();
        let at = |ext: &str| dir.join(format!("{k:016x}.{ext}"));
        (at("mmd"), at("png"), at("drawn"))
    }

    /// The image a block's `src` was drawn to, when it is there and was
    /// drawn from this source: what the Markdown preview shows as a picture.
    pub fn diagram_png(&self, src: &str) -> Option<PathBuf> {
        let (_, img, stamp) = self.diagram_files(src, None);
        (img.is_file() && fs::read_to_string(&stamp).is_ok_and(|s| s == src)).then_some(img)
    }

    /// Open image `img`: when the terminal draws pictures, in a window of
    /// kiri (split on the right, the cursor staying where it is; nothing
    /// when a window shows it already), else with 'openprg'.
    fn diagram_open(&mut self, img: &Path) -> Result<(), String> {
        #[cfg(feature = "image")]
        if crate::builtin::picture::enabled(self) {
            let i = self.open_background(img)?;
            if self.bufs[i].image.is_some() {
                let ids: Vec<usize> = self.wins.iter().map(|w| w.id).collect();
                if !ids.into_iter().any(|w| self.win_state(w).0 == i) {
                    let win = self.win;
                    let spr = std::mem::replace(&mut self.set.splitright, true);
                    let res = self.split_window(true, Some(i), None);
                    self.set.splitright = spr;
                    res?;
                    self.goto_win(win);
                }
                return Ok(());
            }
        }
        crate::builtin::open_external(&self.set.openprg, img)
    }

    /// Draw `src` (the source of `file`, if it is one) and, with `open`,
    /// open the image. Drawn before: opened at once. Without a screen
    /// (`--embed`, tests) it waits for the drawing.
    pub fn draw_diagram(&mut self, src: String, file: Option<&Path>, open: bool) -> Result<(), String> {
        let prg = self.set.diagramprg.clone();
        let (input, img, stamp) = self.diagram_files(&src, file);
        let dir = img.parent().map(Path::to_path_buf).unwrap_or_default();
        if img.is_file() && fs::read_to_string(&stamp).is_ok_and(|s| s == src) {
            if open {
                self.diagram_open(&img)?;
            }
            return Ok(());
        }
        if !found(&prg) {
            self.diagram_missing(&src);
            return Ok(());
        }
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let _ = fs::remove_file(&stamp);
        fs::write(&input, &src).map_err(|e| format!("{}: {e}", input.display()))?;
        let cmd = prg.replace("%i", &quote(&input)).replace("%o", &quote(&img));
        let wake = self.waker.clone();
        let (jobs, _) = self.diagrams.thread.get_or_insert_with(|| start(wake));
        let _ = jobs.send(Job { cmd, img, stamp, src, open });
        if self.waker.is_none() {
            if let Some(d) = self.diagrams.thread.as_ref().and_then(|(_, done)| done.recv().ok()) {
                self.diagram_done(d);
            }
        } else if open {
            self.info("drawing…");
        }
        Ok(())
    }

    /// Buffer `i` was written: a Mermaid file drawn before is drawn again
    /// (with a screen only: what is automatic is for the person, #52).
    pub(crate) fn diagram_written(&mut self, i: usize) {
        if self.has_screen && self.bufs[i].opt.filetype == "markdown" {
            self.diagram_blocks(i);
            return;
        }
        let b = &self.bufs[i];
        if !self.has_screen || b.opt.filetype != "mermaid" {
            return;
        }
        let Some(f) = b.path.as_ref().and_then(|p| fs::canonicalize(p).ok()).filter(|f| self.diagrams.files.contains(f)) else { return };
        let src = format!("{}\n", b.text);
        if let Err(e) = self.draw_diagram(src, Some(&f), false) {
            self.msg = Some((format!("diagram: {e}"), true));
        }
    }

    /// Markdown buffer `i` was written and a preview shows it with
    /// pictures: its Mermaid blocks not drawn yet are drawn, for the
    /// preview to show. Not on each key: 'diagramprg' is slow.
    fn diagram_blocks(&mut self, i: usize) {
        #[cfg(all(feature = "image", feature = "preview"))]
        {
            if !crate::builtin::picture::enabled(self) || !crate::builtin::preview::shows(self, self.bufs[i].id) || !found(&self.set.diagramprg) {
                return;
            }
            let b = &self.bufs[i];
            let lines: Vec<String> = (0..b.text.len_lines()).map(|l| b.line_string(l)).collect();
            for src in blocks(&lines).iter().map(|v| source(v)) {
                if self.diagram_png(&src).is_some() {
                    continue;
                }
                if let Err(e) = self.draw_diagram(src, None, false) {
                    self.msg = Some((format!("diagram: {e}"), true));
                    return;
                }
            }
        }
        #[cfg(not(all(feature = "image", feature = "preview")))]
        let _ = (i, blocks);
    }

    /// Take the drawings that are done (the screen's loop calls it when
    /// woken).
    pub(crate) fn diagram_take(&mut self) {
        let done: Vec<Done> = match &self.diagrams.thread {
            Some((_, rx)) => rx.try_iter().collect(),
            None => return,
        };
        for d in done {
            self.diagram_done(d);
        }
    }

    fn diagram_done(&mut self, d: Done) {
        self.diagrams.images += 1;
        match d.res {
            Ok(()) => {
                // An image buffer of it shows the new size.
                #[cfg(feature = "image")]
                for b in self.bufs.iter_mut().filter(|b| b.path.as_deref() == Some(d.img.as_path())) {
                    crate::builtin::image::reload(b);
                }
                if d.open {
                    match self.diagram_open(&d.img) {
                        Ok(()) => self.info(format!("diagram: {}", d.img.display())),
                        Err(e) => self.msg = Some((e, true)),
                    }
                }
            }
            Err(None) => self.diagram_missing(&d.src),
            Err(Some(e)) => self.msg = Some((format!("diagram: {e}"), true)),
        }
    }

    /// There is no 'diagramprg': the source in a popup, and how to get the
    /// program. Not an error.
    fn diagram_missing(&mut self, src: &str) {
        let prg = self.set.diagramprg.split_whitespace().next().unwrap_or("").to_string();
        self.open_popup(Popup::new("Mermaid", Owner::Info, src.lines().map(String::from).collect()));
        self.info(if prg == "mmdc" { format!("mmdc is not installed: {GET_MMDC} (or set 'diagramprg')") } else { format!("'diagramprg': {prg} is not installed") });
    }

    /// Send a text drawing to the thread, unless it is there already.
    fn diagram_text_later(&self, k: u64, prg: &str, src: &str, file: PathBuf) {
        let d = &self.diagrams;
        // Something finished since: what was waiting may be asked again.
        if d.seen.get() != d.text_gen() {
            d.seen.set(d.text_gen());
            d.pending.borrow_mut().clear();
        }
        if !d.pending.borrow_mut().insert(k) {
            return;
        }
        let mut tx = d.texter.borrow_mut();
        let tx = tx.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<TextJob>();
            let (done, failed, wake) = (d.done.clone(), d.failed.clone(), self.waker.clone());
            std::thread::spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    // Only the newest of what waits: typing makes many.
                    for j in rx.try_iter() {
                        job = j;
                    }
                    let (k, prg, src, file) = job;
                    if draw_text(&prg, &src, &file).is_none() {
                        if let Ok(mut f) = failed.lock() {
                            f.insert(k);
                        }
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                    if let Some(w) = &wake {
                        w();
                    }
                }
            });
            tx
        });
        let _ = tx.send((k, prg.to_string(), src.to_string(), file));
    }

    /// The lines of `src` drawn as text by 'diagramtext', for the Markdown
    /// preview: None when it is not set or fails (the preview then shows
    /// the source). Kept in the cache directory and for the session.
    pub fn diagram_text(&self, src: &str) -> Option<Vec<String>> {
        let prg = &self.set.diagramtext;
        if prg.trim().is_empty() {
            return None;
        }
        let k = key(prg, src);
        if let Some(v) = self.diagrams.texts.borrow().get(&k) {
            return v.clone();
        }
        let dir = self.diagrams.cache();
        let file = dir.join(format!("{k:016x}.txt"));
        let text = match fs::read_to_string(&file) {
            Ok(t) => Some(t),
            // With a screen, never make the typing wait for the program
            // (the preview is made again on each key): draw on the thread
            // and show the source until it is done.
            // A failure the thread had is kept as None below.
            Err(_) if self.waker.is_some() => {
                if !self.diagrams.failed.lock().is_ok_and(|f| f.contains(&k)) {
                    self.diagram_text_later(k, prg, src, file);
                    return None;
                }
                None
            }
            Err(_) => draw_text(prg, src, &file),
        };
        let lines = text.map(|t| t.lines().map(String::from).collect());
        self.diagrams.texts.borrow_mut().insert(k, lines.clone());
        lines
    }
}

/// Draw `src` as text with `prg` into the cache file `file`.
fn draw_text(prg: &str, src: &str, file: &Path) -> Option<String> {
    let out = sh(prg, Some(src)).ok().filter(|o| !o.trim().is_empty())?;
    if file.parent().is_some_and(|d| fs::create_dir_all(d).is_ok()) {
        let _ = fs::write(file, &out);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kiri-diagram-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// An editor whose 'openprg' writes the path it got to `dir/opened`.
    fn ed(dir: &Path) -> Editor {
        let mut e = Editor::new();
        e.diagrams.dir = Some(dir.join("cache"));
        let opener = dir.join("opener");
        fs::write(&opener, format!("printf %s \"$1\" > {}.tmp && mv {0}.tmp {0}\n", quote(&dir.join("opened")))).unwrap();
        e.set.openprg = format!("sh {}", opener.display());
        e.set.diagramprg = "cp %i %o".into();
        // Not drawn in the terminal running the tests (Ghostty).
        e.set.imageprotocol = "none".into();
        e
    }

    fn opened(dir: &Path) -> String {
        let f = dir.join("opened");
        let t = std::time::Instant::now();
        while !f.exists() && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let s = fs::read_to_string(&f).unwrap();
        fs::remove_file(&f).unwrap();
        s
    }

    #[test]
    fn blocks() {
        let lines: Vec<String> = ["# t", "```mermaid", "graph LR", "  a --> b", "```", "", "~~~~ rust", "```", "~~~~", "```mermaid", "x"].map(String::from).to_vec();
        assert_eq!(block_at(&lines, 0), None);
        for at in 1..=4 {
            assert_eq!(block_at(&lines, at), Some(vec!["graph LR".to_string(), "  a --> b".to_string()]), "{at}");
        }
        assert_eq!(block_at(&lines, 5), None);
        // A block of another language, with a fence of the other kind in it.
        assert_eq!(block_at(&lines, 7), None);
        // Not closed: to the end.
        assert_eq!(block_at(&lines, 10), Some(vec!["x".to_string()]));
    }

    /// A `.mmd` file: drawn on the thread (the screen's loop is woken),
    /// opened, opened at once the second time, drawn again on writing.
    #[test]
    fn file() {
        let dir = tmp("file");
        let src = dir.join("a.mmd");
        fs::write(&src, "graph LR\n  a --> b\n").unwrap();
        let mut e = ed(&dir);
        e.has_screen = true;
        let (tx, rx) = mpsc::channel();
        e.waker = Some(std::sync::Arc::new(move || {
            let _ = tx.send(());
        }));
        e.open(&src).unwrap();
        assert_eq!(e.buf().opt.filetype, "mermaid");
        assert_eq!(e.exec_ex("Diagram"), Ok(()));
        assert_eq!(e.msg.as_ref().map(|m| m.0.as_str()), Some("drawing…"));
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("woken");
        e.take_background();
        let img = PathBuf::from(opened(&dir));
        assert!(img.starts_with(dir.join("cache")) && img.extension().is_some_and(|x| x == "png"), "{}", img.display());
        assert_eq!(fs::read_to_string(&img).unwrap(), "graph LR\n  a --> b\n");
        // Drawn before: opened at once, nothing drawn.
        e.msg = None;
        assert_eq!(e.exec_ex("Diagram"), Ok(()));
        assert_eq!((opened(&dir), e.msg.is_none()), (img.display().to_string(), true));
        // Written: drawn again to the same image, not opened.
        e.feed_str("Gob --> c<Esc>");
        e.run_ex("w");
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("woken");
        e.take_background();
        assert_eq!(fs::read_to_string(&img).unwrap(), "graph LR\n  a --> b\n  b --> c\n");
        assert!(!dir.join("opened").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The block under the cursor in Markdown; without a screen the drawing
    /// is waited for.
    #[test]
    fn markdown_block() {
        let dir = tmp("md");
        let md = dir.join("a.md");
        fs::write(&md, "text\n```mermaid\npie\n```\n").unwrap();
        let mut e = ed(&dir);
        e.open(&md).unwrap();
        assert_eq!(e.exec_ex("Diagram"), Err("no Mermaid diagram here (a .mmd file, or a ```mermaid block)".into()));
        e.feed_str("jj");
        assert_eq!(e.exec_ex("Diagram"), Ok(()));
        let img = opened(&dir);
        assert_eq!(fs::read_to_string(&img).unwrap(), "pie\n");
        // A program that fails says why.
        e.set.diagramprg = "echo bad >&2; exit 3".into();
        e.feed_str("o  title x<Esc>");
        assert_eq!(e.exec_ex("Diagram"), Ok(()));
        assert_eq!(e.msg, Some(("diagram: bad".into(), true)));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// An editor that draws pictures, whose 'diagramprg' draws a 2×1 PNG,
    /// or a 4×3 one when the source has a "c".
    #[cfg(feature = "image")]
    fn pictures(dir: &Path) -> Editor {
        let mut e = ed(dir);
        e.has_screen = true;
        e.set.imageprotocol = "kitty".into();
        let png = |name: &str, w: u32, h: u32| {
            let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            b.extend([8, 6, 0, 0, 0]);
            fs::write(dir.join(name), b).unwrap();
        };
        png("small.png", 2, 1);
        png("big.png", 4, 3);
        let draw = dir.join("draw");
        fs::write(&draw, format!("if grep -q c \"$1\"; then cp {} \"$2\"; else cp {} \"$2\"; fi\n", quote(&dir.join("big.png")), quote(&dir.join("small.png")))).unwrap();
        e.set.diagramprg = format!("sh {} %i %o", draw.display());
        e
    }

    /// Where the terminal draws pictures: the image in a window of kiri on
    /// the right, the cursor staying in the source, not 'openprg'; drawn
    /// again on writing, its buffer tells the new size.
    #[cfg(feature = "image")]
    #[test]
    fn in_kiri() {
        let dir = tmp("kiri");
        let mut e = pictures(&dir);
        let src = dir.join("a.mmd");
        fs::write(&src, "graph LR\n").unwrap();
        e.open(&src).unwrap();
        assert_eq!(e.exec_ex("Diagram"), Ok(()));
        assert_eq!(e.wins.len(), 2);
        assert_eq!(e.buf().path.as_deref(), Some(src.as_path()));
        let size = |e: &Editor| e.bufs.iter().find_map(|b| b.image.as_ref()).and_then(|i| i.info.size);
        assert_eq!(size(&e), Some((2, 1)));
        let shown = |e: &Editor| e.wins.iter().filter(|w| e.bufs[e.win_state(w.id).0].image.is_some()).count();
        assert_eq!(shown(&e), 1);
        // Shown already: no other window.
        assert_eq!(e.exec_ex("Diagram"), Ok(()));
        assert_eq!(e.wins.len(), 2);
        e.feed_str("oc --> d<Esc>");
        e.run_ex("w");
        assert_eq!(size(&e), Some((4, 3)));
        let img = e.bufs.iter().find(|b| b.image.is_some()).unwrap();
        assert!(!img.modified() && img.text.to_string().contains("4×3 pixels"), "{}", img.text);
        assert!(!dir.join("opened").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Writing a Markdown file that a preview shows with pictures draws its
    /// blocks not drawn yet (without opening them), and the preview shows
    /// the picture; without a preview nothing is drawn.
    #[cfg(all(feature = "image", feature = "preview"))]
    #[test]
    fn markdown_preview() {
        let dir = tmp("preview");
        let mut e = pictures(&dir);
        let md = dir.join("a.md");
        fs::write(&md, "# t\n```mermaid\ngraph LR\n```\n").unwrap();
        e.open(&md).unwrap();
        assert_eq!(e.buf().opt.filetype, "markdown");
        e.run_ex("w");
        assert_eq!(e.diagram_png("graph LR\n"), None);
        assert_eq!(e.exec_ex("Preview"), Ok(()));
        e.run_ex("w");
        let png = e.diagram_png("graph LR\n").expect("drawn on writing");
        crate::builtin::preview::refresh(&mut e);
        let id = e.bufs.iter().find(|b| b.scratch_name.as_deref().is_some_and(|n| n.starts_with("[preview"))).unwrap().id;
        let pictures = &crate::builtin::preview::doc(&e, id).unwrap().pictures;
        assert_eq!(pictures.iter().map(|p| &p.1).collect::<Vec<_>>(), [&png]);
        assert_eq!(e.wins.len(), 2);
        assert!(!dir.join("opened").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// No 'diagramprg' program: the source, and how to get mmdc.
    #[test]
    fn missing_program() {
        let dir = tmp("missing");
        let mut e = ed(&dir);
        e.feed_str("igraph TD<Esc>");
        e.run_ex("set ft=mermaid");
        e.set.diagramprg = "/no/such/mmdc -i %i -o %o".into();
        assert_eq!(e.exec_ex("Diagram"), Ok(()));
        assert!(!e.beeped);
        assert_eq!(e.popup.as_ref().map(|p| p.items.clone()), Some(vec!["graph TD".to_string()]));
        assert_eq!(e.msg, Some(("'diagramprg': /no/such/mmdc is not installed".into(), false)));
        e.popup = None;
        // A name not on PATH, and what the shell says when it is not there.
        e.set.diagramprg = "kiri-no-such-mmdc %i %o".into();
        assert!(!found(&e.set.diagramprg));
        assert_eq!(sh("kiri-no-such-mmdc", None), Err(None));
        e.set.diagramprg = "mmdc -i %i -o %o".into();
        e.diagram_missing("graph TD\n");
        assert_eq!(e.msg, Some(("mmdc is not installed: npm i -g @mermaid-js/mermaid-cli (or set 'diagramprg')".into(), false)));
        assert!(!dir.join("opened").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 'diagramtext': the drawing as text, kept; None when unset or failing.
    #[test]
    fn text() {
        let dir = tmp("text");
        let mut e = ed(&dir);
        assert_eq!(e.diagram_text("graph LR\n"), None);
        e.set.diagramtext = "tr a-z A-Z".into();
        assert_eq!(e.diagram_text("graph LR\na --> b\n"), Some(vec!["GRAPH LR".to_string(), "A --> B".to_string()]));
        // Kept on disk: another session takes it from there.
        let mut f = ed(&dir);
        f.set.diagramtext = "tr a-z A-Z".into();
        let cached: Vec<_> = fs::read_dir(dir.join("cache")).unwrap().flatten().collect();
        assert_eq!(cached.len(), 1);
        fs::write(cached[0].path(), "from the cache\n").unwrap();
        assert_eq!(f.diagram_text("graph LR\na --> b\n"), Some(vec!["from the cache".to_string()]));
        e.set.diagramtext = "exit 1".into();
        assert_eq!(e.diagram_text("graph LR\n"), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// With a screen, the typing never waits for 'diagramtext': the first
    /// ask gives None at once and the drawing comes later, waking the
    /// screen's loop.
    #[test]
    fn text_later() {
        let dir = tmp("later");
        let mut e = ed(&dir);
        let woken = Arc::new(AtomicU64::new(0));
        let w = woken.clone();
        e.waker = Some(Arc::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        }));
        e.set.diagramtext = "sleep 0.3; tr a-z A-Z".into();
        let t = std::time::Instant::now();
        assert_eq!(e.diagram_text("graph TD\n"), None);
        assert_eq!(e.diagram_text("graph TD\n"), None);
        assert!(t.elapsed() < std::time::Duration::from_millis(200), "waited for the program");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while e.diagrams.text_gen() == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!((e.diagrams.text_gen(), woken.load(Ordering::Relaxed)), (1, 1));
        assert_eq!(e.diagram_text("graph TD\n"), Some(vec!["GRAPH TD".to_string()]));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A program that fails on the thread runs once: asking again (the
    /// preview is made again when it finishes) does not send it again.
    #[test]
    fn text_later_fails_once() {
        let dir = tmp("later-fails");
        let mut e = ed(&dir);
        e.waker = Some(Arc::new(|| {}));
        let runs = dir.join("runs");
        e.set.diagramtext = format!("echo x >> {}; exit 1", quote(&runs));
        let wait = |e: &Editor, n: u64| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while e.diagrams.text_gen() < n && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        assert_eq!(e.diagram_text("graph TD\n"), None);
        wait(&e, 1);
        for _ in 0..3 {
            assert_eq!(e.diagram_text("graph TD\n"), None);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(e.diagrams.text_gen(), 1);
        assert_eq!(fs::read_to_string(&runs).unwrap(), "x\n");
        fs::remove_dir_all(&dir).unwrap();
    }
}
