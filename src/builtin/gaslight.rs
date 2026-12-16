//! Gaslight (#39): telling the person that a file open in the editor was
//! changed outside it (by an agent, `git checkout`, another editor), and
//! showing what changed.
//!
//! Vim's part: the modification time and size of a file are kept when it is
//! read or written, and looked at again (one `stat`) when its buffer is
//! shown, when the terminal gets the focus back and on `:checktime`. A
//! changed file is read again ('autoread') or warned about (W11, W12, W13),
//! and writing over it asks first. kiri's part: `:Gaslight` shows the
//! changes in diff mode, and the messages that are not Vim's follow
//! 'humor'.

use std::path::Path;
use std::time::SystemTime;

use ropey::Rope;

use crate::buffer::Buffer;
use crate::editor::{CmdKind, Editor, Mode};
use crate::key::Key;

/// When the file was last changed and how large it is: Vim looks at the
/// same two.
pub type Stamp = (SystemTime, u64);

/// What a buffer knows of its file.
#[derive(Clone)]
pub struct Disk {
    /// As read or written (Vim's `b_mtime_read`): writing over a file that
    /// is no longer so asks first.
    read: Option<Stamp>,
    /// As last looked at (Vim's `b_mtime`): a check that finds the same
    /// says nothing again.
    seen: Option<Stamp>,
    /// As last looked at for a request of the RPC (#234): the agents are
    /// told of a change once, and the person too, each on their own.
    told: Option<Stamp>,
    /// The text as read or written (a Rope copy shares what has not
    /// changed since): what `:Gaslight` compares the file with.
    text: Rope,
}

impl Disk {
    pub fn new(stamp: Option<Stamp>, text: Rope) -> Disk {
        Disk { read: stamp, seen: stamp, told: stamp, text }
    }
}

/// Whether buffer `b`'s file is no longer what the buffer read or wrote
/// (one stat): changed outside, and not taken in yet (`:BrainFog`, #40).
pub fn changed_outside(b: &Buffer) -> bool {
    match (&b.path, &b.disk) {
        (Some(p), Some(d)) => stamp(p) != d.read,
        _ => false,
    }
}

/// Whether kiri has noticed (on a check: the focus back, the buffer
/// shown, `:checktime`) that buffer `b`'s file changed outside, and has
/// not read it again since: what `changed_outside` finds, as of the last
/// check, without looking at the disk (`:Toggles`, #43).
pub fn noticed(b: &Buffer) -> bool {
    b.disk.as_ref().is_some_and(|d| d.seen != d.read)
}

/// The stamp of `path`; None if there is no such file.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The write question waiting for its answer.
#[derive(Default)]
pub struct Gaslight {
    /// The Ex command to run again on `y`.
    ask: Option<String>,
    /// That command is being run again: write without asking.
    yes: bool,
}

/// Vim's words for writing over a file that changed since it was read: the
/// question with a screen, the error without one (an agent can `:w!`).
pub const CHANGED: &str = "WARNING: The file has been changed since reading it!!!";

impl Gaslight {
    /// The question on the command line, while it is asked.
    pub fn prompt(&self) -> Option<&'static str> {
        self.ask.as_ref().map(|_| "WARNING: The file has been changed since reading it!!! Do you really want to write to it (y/n)?")
    }
}

/// Buffer `b` was read from or written to its file.
pub(crate) fn written(b: &mut Buffer) {
    if let Some(p) = &b.path {
        b.disk = Some(Disk::new(stamp(p), b.text.clone()));
    }
}

/// Before buffer `i` is written over its own file: `CHANGED` if the file
/// changed since it was read (as Vim, not when it was new then or is gone
/// now), unless the person said yes.
pub(crate) fn may_write(ed: &Editor, i: usize) -> Result<(), String> {
    let b = &ed.bufs[i];
    let (Some(p), Some(d)) = (&b.path, &b.disk) else { return Ok(()) };
    match stamp(p) {
        Some(now) if !ed.gaslight.yes && d.read.is_some_and(|r| r != now) => Err(CHANGED.into()),
        _ => Ok(()),
    }
}

/// `text` failed with `CHANGED`: ask, if there is a person to ask. Not
/// for a command from the RPC (#231): its question would wait on the
/// person's screen, unasked by them, while the caller heard of success.
pub(crate) fn ask(ed: &mut Editor, text: &str) -> bool {
    if !ed.has_screen || ed.in_rpc {
        return false;
    }
    ed.gaslight.ask = Some(text.to_string());
    ed.enter_cmdline(CmdKind::Prompt, String::new());
    true
}

/// A key on the command line while the question is asked: `y` writes, `n`
/// (`Esc`, `CTRL-C`) does not, other keys wait for one of them (Vim).
pub(crate) fn prompt_key(ed: &mut Editor, key: Key) -> bool {
    if ed.gaslight.ask.is_none() {
        return false;
    }
    let yes = match key {
        Key::Char('y' | 'Y') => true,
        Key::Char('n' | 'N') | Key::Esc | Key::Ctrl('c') => false,
        _ => return true,
    };
    let cmd = ed.gaslight.ask.take().unwrap_or_default();
    ed.cmdline.clear();
    ed.mode = Mode::Normal;
    if yes {
        ed.gaslight.yes = true;
        ed.run_ex(&cmd);
        ed.gaslight.yes = false;
    }
    true
}

/// The current buffer was switched to.
pub(crate) fn entered(ed: &mut Editor) {
    if ed.has_screen && ed.set.gaslight {
        check(ed, ed.cur);
    }
}

/// The terminal got the focus back.
pub fn focus(ed: &mut Editor) {
    if ed.set.gaslight {
        (0..ed.bufs.len()).for_each(|i| check(ed, i));
    }
}

/// What a look at a buffer's file found.
enum Found {
    /// Nothing new: the same stamp as the last look, the file gone
    /// (Neovim says nothing), or touched but not changed.
    Nothing,
    /// The file is there now and was not when the buffer was opened.
    Made,
    /// Another text: the file as read now, and how many lines changed.
    Changed(Box<Buffer>, usize),
}

/// Look at the file of buffer `b` again (one stat when nothing changed):
/// for the person (`seen`), or for a request of the RPC (`told`, #234).
fn look(b: &mut Buffer, rpc: bool) -> Found {
    let (Some(path), Some(d)) = (b.path.clone(), b.disk.as_mut()) else { return Found::Nothing };
    let now = stamp(&path);
    let last = if rpc { &mut d.told } else { &mut d.seen };
    if now == *last {
        return Found::Nothing;
    }
    let was = std::mem::replace(last, now);
    if now.is_none() {
        return Found::Nothing;
    }
    if was.is_none() {
        return Found::Made;
    }
    let Ok((new, _)) = Buffer::open(&path) else { return Found::Nothing };
    if new.text == d.text {
        d.read = now;
        return Found::Nothing;
    }
    let n = changed(&d.text, &new.text);
    Found::Changed(Box::new(new), n)
}

/// Read buffer `i` again from `new`, its file (one undo step), and say so.
fn read_again(ed: &mut Editor, i: usize, new: Box<Buffer>, name: &str, n: &str) {
    ed.external_edit_in(i, move |b| b.read_again(*new));
    let s = ed.set.humor(format!("\"{name}\" shifted in the fog: read again ({n})"), format!("\"{name}\" changed on disk and was read again ({n})"));
    ed.info(s);
}

/// Look at the file of buffer `i` again. Changed, and the buffer has no
/// changes: read it again with 'autoread' (one undo step). Otherwise warn,
/// once, in Vim's words. A file that was only touched (the same text) is
/// not a change.
pub(crate) fn check(ed: &mut Editor, i: usize) {
    let name = ed.bufs[i].display_name();
    let modified = ed.bufs[i].modified();
    let (new, n) = match look(&mut ed.bufs[i], false) {
        Found::Nothing => return,
        Found::Made => {
            ed.msg = Some((format!("W13: Warning: File \"{name}\" has been created after editing started"), true));
            return;
        }
        Found::Changed(new, n) => (new, lines(n)),
    };
    if !modified && ed.set.autoread {
        read_again(ed, i, new, &name, &n);
        return;
    }
    let vim = if modified {
        format!("W12: Warning: File \"{name}\" has changed and the buffer was changed in Vim as well")
    } else {
        format!("W11: Warning: File \"{name}\" has changed since editing started")
    };
    let kiri = ed.set.humor(format!("your memory and the file disagree ({n}): :Gaslight shows how"), format!("the file changed on disk ({n}): :Gaslight shows the changes"));
    ed.msg = Some((format!("{vim}\n{kiri}\nPress ENTER to continue"), true));
}

/// Before a request of the RPC uses buffer `i` (#234): an agent works on
/// what kiri holds, and nobody may be at the screen to let kiri look at the
/// disk (`git switch`, a pull, a formatter change files while the person is
/// away). As `check`, whatever 'gaslight' says (as `:checktime`), but
/// nothing is asked or warned at the screen: what the caller should know
/// comes back, once for each change of the file.
pub(crate) fn refresh(ed: &mut Editor, i: usize) -> Option<String> {
    let name = ed.bufs[i].display_name();
    let modified = ed.bufs[i].modified();
    let (new, n) = match look(&mut ed.bufs[i], true) {
        Found::Nothing => return None,
        Found::Made => return Some(format!("{name} was made on disk after kiri opened it: kiri keeps what it holds and did not read the file")),
        Found::Changed(new, n) => (new, lines(n)),
    };
    if !modified && ed.set.autoread {
        read_again(ed, i, new, &name, &n);
        return Some(format!("{name} changed on disk outside kiri ({n}) and was read again: what you read of it before is out of date"));
    }
    Some(if modified {
        format!("{name} changed on disk outside kiri ({n}), and kiri holds changes to it that are not saved: it was not read again, and saving it is refused until the person decides which to keep (:Gaslight shows both)")
    } else {
        format!("{name} changed on disk outside kiri ({n}) and was not read again ('noautoread')")
    })
}

fn lines(n: usize) -> String {
    format!("{n} line{}", if n == 1 { "" } else { "s" })
}

/// How many lines differ between `a` and `b` (a changed run counts its
/// longer side).
fn changed(a: &Rope, b: &Rope) -> usize {
    let split = |r: &Rope| r.lines().map(|l| l.to_string().trim_end_matches('\n').to_string()).collect::<Vec<_>>();
    crate::diff::diff(&split(a), &split(b)).iter().map(|c| (c.a1 - c.a0).max(c.b1 - c.b0)).sum()
}

/// `:Gaslight` and `:checktime`.
pub fn ex(ed: &mut Editor, name: &str, arg: &str) -> Option<Result<(), String>> {
    Some(match name {
        "Gaslight" => show(ed),
        _ if name.len() >= 6 && "checktime".starts_with(name) => checktime(ed, arg),
        _ => return None,
    })
}

/// `:checktime [N]`: every buffer, or buffer N (a number or a name, as
/// `:b` picks it).
fn checktime(ed: &mut Editor, arg: &str) -> Result<(), String> {
    if arg.is_empty() {
        (0..ed.bufs.len()).for_each(|i| check(ed, i));
        return Ok(());
    }
    match arg.parse::<usize>() {
        // As Neovim: no such buffer, nothing to say.
        Ok(n) => {
            if let Some(i) = n.checked_sub(1).filter(|&i| i < ed.bufs.len()) {
                check(ed, i)
            }
        }
        Err(_) => check(ed, ed.buffer_named(arg)?),
    }
    Ok(())
}

/// `:Gaslight`: what changed on disk since the file was read (the text then
/// against the file now), and the unsaved changes (the file against the
/// buffer, as Vim's `:DiffOrig`), each in diff mode in a tab page of its
/// own (diff mode compares two windows of a tab page).
fn show(ed: &mut Editor) -> Result<(), String> {
    let cur = ed.cur;
    let b = ed.buf();
    let path = b.path.clone().ok_or("Gaslight: this buffer has no file")?;
    let (mut now, _) = Buffer::open(&path).map_err(|e| format!("\"{}\": {e}", path.display()))?;
    let read = b.disk.as_ref().map_or_else(|| now.text.clone(), |d| d.text.clone());
    let (name, ft) = (b.display_name(), b.opt.filetype.clone());
    let (outside, unsaved) = (changed(&read, &now.text), changed(&now.text, &b.text));
    if outside + unsaved == 0 {
        let s = ed.set.humor(format!("no fog here: \"{name}\" is as you remember it"), format!("\"{name}\" has not changed on disk and has no unsaved changes"));
        ed.info(s);
        return Ok(());
    }
    now.path = None;
    now.disk = None;
    now.scratch_name = Some(format!("[on disk] {name}"));
    let disk = ed.bufs.len();
    let now = ed.adopt(now);
    ed.bufs.push(now);
    if outside > 0 {
        let mut was = ed.adopt(Buffer::from_text(&read.to_string()));
        was.set_filetype(&ft);
        was.scratch_name = Some(format!("[as read] {name}"));
        ed.bufs.push(was);
        ed.tab_for_buffer(disk);
        crate::builtin::diffview::open(ed, disk + 1, disk, true)?;
    }
    if unsaved > 0 {
        ed.tab_for_buffer(cur);
        crate::builtin::diffview::open(ed, disk, cur, true)?;
    }
    let (o, u) = (lines(outside), lines(unsaved));
    let s = match (outside > 0, unsaved > 0) {
        (true, true) => ed.set.humor(format!("{o} moved in the fog, {u} of yours unsaved (gT for the other)"), format!("{o} changed on disk, {u} unsaved (gT for the other)")),
        (true, false) => ed.set.humor(format!("{o} moved in the fog"), format!("{o} changed on disk")),
        _ => ed.set.humor(format!("{u} of yours unsaved, the file is as you read it"), format!("{u} unsaved, the file has not changed on disk")),
    };
    ed.info(s);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("kiri-gaslight-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// An editor with `text` in `name` under `d`, as if on a screen.
    fn editor(d: &Dir, name: &str, text: &str) -> (Editor, PathBuf) {
        let p = d.0.join(name);
        fs::write(&p, text).unwrap();
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.has_screen = true;
        e.open(&p).unwrap();
        (e, p)
    }

    fn msg(e: &Editor) -> String {
        e.msg.as_ref().map_or(String::new(), |m| m.0.clone())
    }

    #[test]
    fn autoread_and_warnings() {
        let d = Dir::new("check");
        let (mut e, p) = editor(&d, "a.txt", "one\ntwo\n");
        let name = p.display();
        // Nothing changed: nothing to say.
        e.feed_str(":checktime<CR>");
        assert_eq!(e.msg, None);
        // Read again, as one undo step. Until then it is a file changed
        // outside (`:BrainFog` lists it); after, it is not.
        fs::write(&p, "one\nTWO\nthree\n").unwrap();
        assert!(changed_outside(e.buf()));
        e.feed_str(":checktime<CR>");
        assert!(!changed_outside(e.buf()));
        assert_eq!((e.buf().text.to_string().as_str(), e.buf().modified()), ("one\nTWO\nthree", false));
        assert_eq!(msg(&e), format!("\"{name}\" shifted in the fog: read again (2 lines)"));
        e.feed_str("u");
        assert_eq!(e.buf().text.to_string(), "one\ntwo");
        e.feed_str("<C-r>:set nohumor<CR>");
        // Only touched: the same text is no change.
        fs::write(&p, "one\nTWO\nthree\n").unwrap();
        e.feed_str(":checktime<CR>");
        assert_eq!(e.msg, None);
        // Without 'autoread', W11, once.
        e.feed_str(":set noar<CR>");
        fs::write(&p, "1\n").unwrap();
        e.feed_str(":checktime<CR>");
        assert_eq!(msg(&e), format!("W11: Warning: File \"{name}\" has changed since editing started\nthe file changed on disk (3 lines): :Gaslight shows the changes\nPress ENTER to continue"));
        assert_eq!(e.buf().text.to_string(), "one\nTWO\nthree");
        // Warned about but not taken in: still changed outside.
        assert!(changed_outside(e.buf()));
        e.feed_str("<Esc>:checktime<CR>");
        assert_eq!(e.msg, None);
        // The buffer has changes: W12, 'autoread' or not.
        e.feed_str(":set ar<CR>x");
        fs::write(&p, "2\n").unwrap();
        e.feed_str(":checktime 1<CR>");
        assert!(msg(&e).starts_with(&format!("W12: Warning: File \"{name}\" has changed and the buffer was changed in Vim as well\n")), "{}", msg(&e));
        e.feed_str(":checktime 9<CR>");
        assert_eq!(e.msg, None);
        e.feed_str(":checktime nosuch<CR>");
        assert_eq!(msg(&e), "E94: No matching buffer for nosuch");
    }

    #[test]
    fn created_and_switched_to() {
        let d = Dir::new("switch");
        let (mut e, a) = editor(&d, "a.txt", "a\n");
        let b = d.0.join("b.txt");
        e.open(&b).unwrap();
        fs::write(&b, "made\n").unwrap();
        e.feed_str(":checktime<CR>");
        assert_eq!(msg(&e), format!("W13: Warning: File \"{}\" has been created after editing started", b.display()));
        // Going back to a buffer looks at its file.
        fs::write(&a, "A\n").unwrap();
        e.feed_str(":b1<CR>");
        assert_eq!(e.buf().text.to_string(), "A");
        // Not without a screen (agents), nor without 'gaslight'.
        fs::write(&a, "AA\n").unwrap();
        e.feed_str(":set nogaslight<CR>:b2<CR>:b1<CR>");
        assert_eq!(e.buf().text.to_string(), "A");
        e.has_screen = false;
        e.feed_str(":set gaslight<CR>:b2<CR>:b1<CR>");
        assert_eq!(e.buf().text.to_string(), "A");
    }

    #[test]
    fn writing_over_a_changed_file() {
        let d = Dir::new("write");
        let (mut e, p) = editor(&d, "a.txt", "one\n");
        fs::write(&p, "outside\n").unwrap();
        e.feed_str("x:w<CR>");
        assert_eq!(e.gaslight.prompt(), Some("WARNING: The file has been changed since reading it!!! Do you really want to write to it (y/n)?"));
        // Other keys wait; `n` writes nothing.
        e.feed_str("qn");
        assert_eq!((e.mode, fs::read_to_string(&p).unwrap().as_str()), (Mode::Normal, "outside\n"));
        e.feed_str(":wq<CR>y");
        assert_eq!((fs::read_to_string(&p).unwrap().as_str(), e.quit), ("ne\n", true));
        // Without a screen, an error; `:w!` writes.
        let (mut e, p) = editor(&d, "b.txt", "one\n");
        e.has_screen = false;
        fs::write(&p, "outside\n").unwrap();
        e.feed_str(":w<CR>");
        assert_eq!(e.msg, Some((CHANGED.to_string(), true)));
        e.feed_str(":w!<CR>");
        assert_eq!(fs::read_to_string(&p).unwrap(), "one\n");
        // Written: the file is as read again.
        e.feed_str("x:w<CR>");
        assert_eq!(fs::read_to_string(&p).unwrap(), "ne\n");
    }

    #[test]
    fn gaslight_view() {
        let d = Dir::new("view");
        let (mut e, p) = editor(&d, "a.rs", "one\ntwo\n");
        let name = p.display().to_string();
        e.feed_str(":Gaslight<CR>");
        assert_eq!(msg(&e), format!("no fog here: \"{name}\" is as you remember it"));
        e.feed_str(":set noar nohumor<CR>x");
        fs::write(&p, "one\nTWO\n").unwrap();
        e.feed_str(":Gaslight<CR>");
        assert_eq!(msg(&e), "1 line changed on disk, 2 lines unsaved (gT for the other)");
        // A tab page for each diff: the text as read against the file, and
        // the file against the buffer (the cursor in it).
        assert_eq!((e.tabs.len(), e.tab, e.bufs[e.cur].text.to_string().as_str()), (3, 2, "ne\ntwo"));
        let shown = |e: &Editor| {
            let mut v = e.wins.iter().map(|w| if w.id == e.win { e.buf() } else { &e.bufs[w.buf] }.display_name()).collect::<Vec<_>>();
            v.sort();
            v
        };
        assert_eq!(shown(&e), [name.clone(), format!("[on disk] {name}")]);
        assert!(e.wins.iter().all(|w| w.opt.diff));
        e.feed_str("gT");
        assert_eq!(shown(&e), [format!("[as read] {name}"), format!("[on disk] {name}")]);
        let read = e.bufs.iter().find(|b| b.scratch_name.as_deref() == Some(&format!("[as read] {name}"))).unwrap();
        assert_eq!((read.text.to_string().as_str(), read.opt.filetype.as_str(), read.modified()), ("one\ntwo", "rust", false));
    }
}

