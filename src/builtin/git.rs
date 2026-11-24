//! Git commands (#15), in place of vim-fugitive. `:Git {args}` (`:G`) runs
//! the external `git` at the top of the repository of the current file:
//! one line of output is a message, more open in a scratch buffer in a
//! split. `:Gread` takes the file back from the index, `:Gwrite` writes it
//! and stages it. `:Git blame` shows who last changed each line in a
//! window on the left that scrolls with the file's ('scrollbind'). Nothing
//! runs until one of them is typed.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::buffer::{Buffer, Pos};
use crate::editor::Editor;

/// A window of `:Git blame`: its buffer says who last changed each line
/// of the file in another window.
pub struct Blame {
    /// The blame buffer (`Buffer::id`) and its window.
    buf: usize,
    win: usize,
    /// The window of the file.
    file_win: usize,
    /// The top of the repository, where `git show` runs.
    top: PathBuf,
    /// The commit of each line; empty for a line not committed yet.
    commits: Vec<String>,
}

const NOT_COMMITTED: &str = "Not Committed Yet";

/// Run the Ex command `name` if it is one of the Git commands.
pub fn ex(ed: &mut Editor, name: &str, arg: &str) -> Option<Result<(), String>> {
    Some(match name {
        "Git" | "G" => git(ed, arg),
        "Gread" => read(ed),
        "Gwrite" => write(ed),
        "Gdiffsplit" => diffsplit(ed, arg, false),
        "Gvdiffsplit" => diffsplit(ed, arg, true),
        _ => return None,
    })
}

fn git(ed: &mut Editor, arg: &str) -> Result<(), String> {
    if arg.is_empty() {
        ed.info("Git: give the arguments of git, as in :Git log -5 (no status screen yet)");
        return Ok(());
    }
    let top = top(ed)?;
    let mut args = split_args(arg);
    for a in &mut args {
        if a == "%" {
            *a = file(ed)?.display().to_string();
        }
    }
    if args.first().is_some_and(|a| a == "blame") {
        return blame(ed, &top, &args[1..]);
    }
    let out = run(&top, &args)?;
    let out = out.trim_end();
    match out.lines().count() {
        0 => {}
        1 => ed.info(out),
        _ => output(ed, out, &format!("git {arg}"))?,
    }
    Ok(())
}

/// Output of more than one line: a scratch buffer in a split above.
fn output(ed: &mut Editor, out: &str, name: &str) -> Result<(), String> {
    let mut b = Buffer::from_text(out);
    // A diff gets the colours of one; `git log`, `git show` and the rest those of git.
    let diff = out.starts_with("diff ") || out.starts_with("--- ");
    b.set_filetype(if diff { "diff" } else { "git" });
    b.scratch_name = Some(format!("[{name}]"));
    let b = ed.adopt(b);
    ed.bufs.push(b);
    if let Err(e) = ed.split_window(false, Some(ed.bufs.len() - 1), None) {
        ed.bufs.pop();
        return Err(e);
    }
    Ok(())
}

/// `:Git blame [options]`: a narrow window on the left of the file's, with
/// the commit, the author and the date of each line, the two scrolling
/// together ('scrollbind'). The buffer is blamed, not the file on disk, so
/// that lines changed and not written yet line up too.
fn blame(ed: &mut Editor, top: &Path, extra: &[String]) -> Result<(), String> {
    let path = file(ed)?;
    let b = ed.buf();
    let nl = if b.crlf { "\r\n" } else { "\n" };
    let mut text = b.text.to_string().replace('\n', nl);
    if !b.empty {
        text.push_str(nl);
    }
    let mut args: Vec<String> = ["blame", "--porcelain", "--contents", "-"].map(String::from).into();
    args.extend(extra.iter().cloned());
    args.extend(["--".to_string(), path.display().to_string()]);
    let (rows, commits) = annotate(&parse_porcelain(&run_with(top, &args, Some(text))?));
    let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let (file_win, line) = (ed.win, ed.buf().cursor.line);
    let mut b = Buffer::from_text(&rows.join("\n"));
    b.set_filetype("fugitiveblame");
    b.scratch_name = Some(format!("[git blame {name}]"));
    let mut b = ed.adopt(b);
    b.cursor = Pos::new(line.min(b.last_line()), 0);
    // (The new window has the global options and no folds yet.)
    let fdc = crate::fold::column_width(&ed.set.win, &Default::default());
    let width = rows.iter().map(|r| r.width()).max().unwrap_or(0).max(1) + crate::window::gutter_width(&b, &ed.set, fdc);
    let id = b.id;
    ed.bufs.push(b);
    // On the left, whatever 'splitright' says.
    let spr = std::mem::replace(&mut ed.set.splitright, false);
    let res = ed.split_window(true, Some(ed.bufs.len() - 1), Some(width));
    ed.set.splitright = spr;
    if let Err(e) = res {
        ed.bufs.pop();
        return Err(e);
    }
    // Both start on the file's top line, and stay together.
    let fi = ed.win_idx(file_win);
    ed.bufm().top = ed.wins[fi].view.top;
    ed.scroll_to_cursor();
    let top_line = ed.buf().top;
    ed.wins[fi].view.top = top_line;
    for w in [file_win, ed.win] {
        let i = ed.win_idx(w);
        ed.wins[i].opt.scrollbind = true;
        ed.wins[i].scb_pos = top_line as isize;
    }
    ed.blame.push(Blame { buf: id, win: ed.win, file_win, top: top.to_path_buf(), commits });
    Ok(())
}

/// `<CR>` in a blame window: the commit of the line, in a split of the
/// file's window. False when the buffer is not a blame.
pub(crate) fn blame_enter(ed: &mut Editor) -> bool {
    let id = ed.buf().id;
    let Some(bl) = ed.blame.iter().find(|b| b.buf == id) else { return false };
    let (top, file_win) = (bl.top.clone(), bl.file_win);
    let hash = bl.commits.get(ed.buf().cursor.line).cloned().unwrap_or_default();
    if hash.is_empty() {
        ed.info("Git: this line is not committed yet");
        return true;
    }
    let res = run(&top, &["show".into(), hash.clone()]).and_then(|out| {
        if ed.wins.iter().any(|w| w.id == file_win) {
            ed.goto_win(file_win);
        }
        output(ed, out.trim_end(), &format!("git show {}", &hash[..7]))
    });
    if let Err(e) = res {
        ed.error(e);
    }
    true
}

/// Window `id` was closed: the blame windows of its file go with it,
/// unless one would be the last window.
pub(crate) fn window_closed(ed: &mut Editor, id: usize) {
    if ed.blame.is_empty() {
        return;
    }
    let gone: Vec<usize> = ed.blame.iter().filter(|b| b.file_win == id).map(|b| b.win).collect();
    ed.blame.retain(|b| b.win != id && b.file_win != id);
    for w in gone {
        if ed.wins.len() > 1 && ed.wins.iter().any(|x| x.id == w) {
            let _ = ed.close_window(w);
        }
    }
}

/// One line of `git blame --porcelain`.
struct Line {
    hash: String,
    author: String,
    /// Seconds since 1970, and the author's time zone (`+0900`).
    time: i64,
    tz: String,
}

fn parse_porcelain(out: &str) -> Vec<Line> {
    // The author and the time come once, after the first line of a commit.
    let mut info: HashMap<&str, (&str, i64, &str)> = HashMap::new();
    let (mut order, mut cur) = (Vec::new(), "");
    for l in out.lines() {
        if l.starts_with('\t') {
            order.push(cur);
            continue;
        }
        let (k, v) = l.split_once(' ').unwrap_or((l, ""));
        if matches!(k.len(), 40 | 64) && k.bytes().all(|c| c.is_ascii_hexdigit()) {
            cur = k;
            info.entry(k).or_default();
        } else if let Some(e) = info.get_mut(cur) {
            match k {
                "author" => e.0 = v,
                "author-time" => e.1 = v.parse().unwrap_or(0),
                "author-tz" => e.2 = v,
                _ => {}
            }
        }
    }
    order
        .into_iter()
        .map(|h| {
            let (author, time, tz) = info.get(h).copied().unwrap_or_default();
            Line { hash: h.to_string(), author: author.to_string(), time, tz: tz.to_string() }
        })
        .collect()
}

/// The rows of the blame window (short commit, author, date) and the
/// commit of each line (empty when not committed).
fn annotate(lines: &[Line]) -> (Vec<String>, Vec<String>) {
    let committed = |l: &Line| l.hash.bytes().any(|c| c != b'0');
    let name = |l: &Line| if committed(l) { cut(&l.author, 20) } else { NOT_COMMITTED.to_string() };
    let w = lines.iter().map(|l| name(l).width()).max().unwrap_or(0);
    lines
        .iter()
        .map(|l| {
            let n = name(l);
            let (date, hash) = if committed(l) { (date(l.time, &l.tz), l.hash.clone()) } else { (String::new(), String::new()) };
            let row = format!("{} {n}{} {date}", &l.hash[..7.min(l.hash.len())], " ".repeat(w - n.width()));
            (row.trim_end().to_string(), hash)
        })
        .unzip()
}

/// `s` cut to `max` cells.
fn cut(s: &str, max: usize) -> String {
    let mut w = 0;
    s.chars().take_while(|c| {
        w += c.width().unwrap_or(0);
        w <= max
    }).collect()
}

/// `time` (seconds since 1970) as the date where the author was (`tz`,
/// as `+0900`).
fn date(time: i64, tz: &str) -> String {
    let n: i64 = tz.get(1..).and_then(|d| d.parse().ok()).unwrap_or(0);
    let off = (n / 100 * 60 + n % 100) * 60 * if tz.starts_with('-') { -1 } else { 1 };
    // Days to a date of the Gregorian calendar (Howard Hinnant's `civil_from_days`).
    let z = (time + off).div_euclid(86_400) + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `:Gread`: the file as it is in the index, as one undo step.
fn read(ed: &mut Editor) -> Result<(), String> {
    let path = file(ed)?;
    top(ed)?;
    let (dir, name) = (path.parent().unwrap_or(Path::new("/")), path.file_name().unwrap_or_default());
    let text = run(dir, &["show".into(), format!(":./{}", name.to_string_lossy())])?;
    ed.bufm().set_text(&text);
    ed.clamp_cursor();
    Ok(())
}

/// `:Gdiffsplit [rev]` (`:Gvdiffsplit`: side by side): the file as it is in
/// the index, or in `rev`, in a scratch buffer above (on the left), in diff
/// mode against the buffer.
fn diffsplit(ed: &mut Editor, rev: &str, vertical: bool) -> Result<(), String> {
    let path = file(ed)?;
    top(ed)?;
    let (dir, name) = (path.parent().unwrap_or(Path::new("/")), path.file_name().unwrap_or_default().to_string_lossy());
    let text = run(dir, &["show".into(), format!("{rev}:./{name}")])?;
    let ft = ed.buf().opt.filetype.clone();
    let mut b = ed.adopt(Buffer::from_text(&text));
    b.set_filetype(&ft);
    b.scratch_name = Some(format!("[git {rev}:{name}]"));
    ed.bufs.push(b);
    let (old, cur) = (ed.bufs.len() - 1, ed.cur);
    if let Err(e) = crate::builtin::diffview::open(ed, old, cur, vertical) {
        ed.bufs.pop();
        return Err(e);
    }
    Ok(())
}

/// `:Gwrite`: write the buffer, then stage it.
fn write(ed: &mut Editor) -> Result<(), String> {
    // Outside a repository, nothing is written.
    let top = top(ed)?;
    ed.exec_ex("write")?;
    let path = file(ed)?;
    run(&top, &["add".into(), "--".into(), path.display().to_string()])?;
    if let Some((m, false)) = &mut ed.msg {
        m.push_str(" and staged");
    }
    Ok(())
}

/// The current file, as an absolute path without symbolic links (git
/// names the top of the repository that way).
fn file(ed: &Editor) -> Result<PathBuf, String> {
    let p = ed.buf().path.as_deref().ok_or("Git: this buffer has no file")?;
    let p = std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf());
    Ok(std::fs::canonicalize(&p).unwrap_or(p))
}

/// The top of the repository of the current file, or of the working
/// directory when the buffer has no file.
fn top(ed: &Editor) -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let dir = match ed.buf().path.as_deref().map(|p| cwd.join(p)) {
        Some(p) => p.parent().filter(|d| d.is_dir()).map_or(cwd.clone(), Path::to_path_buf),
        None => cwd,
    };
    let out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Git: cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!("Git: {} is not in a Git repository", dir.display()));
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim_end_matches(['\n', '\r'])))
}

/// What `git {args}` printed in `dir`: its output, or what it said on
/// stderr when there is none (`checkout -b` tells it there). When it fails,
/// git's message is the error.
fn run(dir: &Path, args: &[String]) -> Result<String, String> {
    run_with(dir, args, None)
}

/// `run`, with `input` on git's standard input.
fn run_with(dir: &Path, args: &[String], input: Option<String>) -> Result<String, String> {
    let mut child = Command::new("git")
        .args(["--no-pager", "-c", "color.ui=never"])
        .args(args)
        .current_dir(dir)
        // The terminal is the editor's: git may not open an editor or ask
        // for a password in it (`commit` needs `-m`).
        .env("GIT_EDITOR", "false")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Git: cannot run git: {e}"))?;
    // Written from a thread of its own: git may answer before it has read it all.
    let writer = input.zip(child.stdin.take()).map(|(s, mut w)| std::thread::spawn(move || drop(w.write_all(s.as_bytes()))));
    let out = child.wait_with_output().map_err(|e| format!("Git: cannot run git: {e}"))?;
    if let Some(t) = writer {
        let _ = t.join();
    }
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        let msg = if stderr.trim().is_empty() { stdout } else { stderr };
        let msg = msg.trim_end();
        return Err(if msg.contains('\n') { format!("{msg}\nPress ENTER to continue") } else { msg.to_string() });
    }
    Ok(if stdout.trim().is_empty() { stderr } else { stdout }.into_owned())
}

/// Split the arguments as a shell does: blanks part them, quotes and a
/// backslash keep them together.
fn split_args(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut any) = (Vec::new(), String::new(), false);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            ' ' | '\t' => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
                continue;
            }
            '\'' => cur.extend(it.by_ref().take_while(|&c| c != '\'')),
            '"' => {
                while let Some(c) = it.next() {
                    match c {
                        '"' => break,
                        '\\' => cur.extend(it.next()),
                        c => cur.push(c),
                    }
                }
            }
            '\\' => cur.extend(it.next()),
            c => cur.push(c),
        }
        any = true;
    }
    if any {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository in a temporary directory, with `a.txt` committed;
    /// removed when dropped.
    struct Repo(PathBuf);

    impl Repo {
        fn new(name: &str) -> Repo {
            let d = std::env::temp_dir().join(format!("kiri-git-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let r = Repo(std::fs::canonicalize(&d).unwrap());
            r.git(&["init", "-q"]);
            std::fs::write(r.0.join("a.txt"), "one\ntwo\n").unwrap();
            r.git(&["add", "a.txt"]);
            r.git(&["commit", "-q", "-m", "first"]);
            r
        }

        fn git(&self, args: &[&str]) -> String {
            let out = Command::new("git")
                .args(["-c", "user.name=kiri", "-c", "user.email=kiri@example.com", "-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&self.0)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        }

        fn editor(&self) -> Editor {
            let mut e = Editor::new();
            e.regs.no_clipboard = true;
            e.open(&self.0.join("a.txt")).unwrap();
            e
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn msg(e: &Editor) -> (String, bool) {
        e.msg.clone().unwrap_or_default()
    }

    #[test]
    fn arguments() {
        assert_eq!(split_args(r#" commit -m "a \"b\""  'c d' e\ f "" "#), ["commit", "-m", "a \"b\"", "c d", "e f", ""]);
        assert!(split_args("  ").is_empty());
    }

    #[test]
    fn messages_and_errors() {
        let r = Repo::new("msg");
        let mut e = r.editor();
        e.feed_str(":Git ls-files<CR>");
        assert_eq!(msg(&e), ("a.txt".into(), false));
        e.feed_str(":G nosuch<CR>");
        assert!(msg(&e).1 && msg(&e).0.contains("'nosuch' is not a git command"), "{:?}", msg(&e));
        e.feed_str(":Git<CR>");
        assert!(msg(&e).0.starts_with("Git: give the arguments"));
        // Nothing printed: the message stays as it was.
        e.feed_str(":Git add a.txt<CR>");
        assert_eq!(e.wins.len(), 1);
        // `%` is the current file; quotes keep an argument together.
        std::fs::write(r.0.join("a.txt"), "ONE\n").unwrap();
        e.feed_str(":Git add %<CR>:Git diff --cached --name-only<CR>");
        assert_eq!(msg(&e), ("a.txt".into(), false));
        e.feed_str(":Git log -1 --format=\"%s x\"<CR>");
        assert_eq!(msg(&e), ("first x".into(), false));
        // Outside a repository.
        let d = std::env::temp_dir().join(format!("kiri-git-none-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut e = Editor::new();
        e.bufs[0].path = Some(d.join("b.txt"));
        e.feed_str(":Git status<CR>");
        let _ = std::fs::remove_dir_all(&d);
        assert!(msg(&e).1 && msg(&e).0.ends_with("is not in a Git repository"), "{:?}", msg(&e));
    }

    #[test]
    fn output_in_a_split() {
        let r = Repo::new("split");
        let mut e = r.editor();
        std::fs::write(r.0.join("a.txt"), "one\n2\n").unwrap();
        e.feed_str(":Git diff<CR>");
        assert_eq!(e.wins.len(), 2);
        let b = e.buf();
        assert_eq!((b.display_name().as_str(), b.opt.filetype.as_str(), b.modified(), b.path.is_none()), ("[git diff]", "diff", false, true));
        assert!(b.text.to_string().starts_with("diff --git a/a.txt b/a.txt\n"));
        assert!(b.text.to_string().ends_with("-two\n+2"));
        e.feed_str(":q<CR>:Git log<CR>");
        assert_eq!((e.wins.len(), e.buf().opt.filetype.as_str()), (2, "git"));
        assert!(e.buf().text.to_string().starts_with("commit "));
    }

    #[test]
    fn diffsplit() {
        let r = Repo::new("diffsplit");
        std::fs::write(r.0.join("a.txt"), "one\nstaged\n").unwrap();
        r.git(&["add", "a.txt"]);
        let mut e = r.editor();
        e.feed_str(":s/one/ONE/<CR>:Gdiffsplit<CR>");
        // The index above, in diff mode with the buffer; the cursor stays.
        assert_eq!((e.wins.len(), e.buf().text.to_string().as_str()), (2, "ONE\nstaged"));
        let other = e.wins.iter().find(|w| w.id != e.win).unwrap();
        let b = &e.bufs[other.buf];
        assert_eq!((b.text.to_string().as_str(), b.display_name().as_str(), b.modified()), ("one\nstaged", "[git :a.txt]", false));
        assert!(e.wins.iter().all(|w| w.opt.diff && w.opt.scrollbind));
        e.feed_str("do");
        assert_eq!(e.buf().text.to_string(), "one\nstaged");
        e.feed_str(":only<CR>:Gvdiffsplit HEAD~0<CR>");
        let other = e.wins.iter().find(|w| w.id != e.win).unwrap();
        assert_eq!((e.wins.len(), e.bufs[other.buf].text.to_string().as_str()), (2, "one\ntwo"));
        e.feed_str(":Gdiffsplit nosuch<CR>");
        assert!(msg(&e).1, "{:?}", msg(&e));
    }

    #[test]
    fn read_and_write() {
        let r = Repo::new("rw");
        let mut e = r.editor();
        std::fs::write(r.0.join("a.txt"), "staged\n").unwrap();
        r.git(&["add", "a.txt"]);
        // The file as it was, read again (#39: `:Gwrite` does not ask).
        std::fs::write(r.0.join("a.txt"), "one\ntwo\n").unwrap();
        e.feed_str(":e!<CR>:Gread<CR>");
        assert_eq!((e.buf().text.to_string().as_str(), e.buf().modified()), ("staged", true));
        e.feed_str("u");
        assert_eq!(e.buf().text.to_string(), "one\ntwo");
        e.feed_str(":s/one/ONE/<CR>:Gwrite<CR>");
        assert!(!msg(&e).1 && msg(&e).0.ends_with("written and staged"), "{:?}", msg(&e));
        assert!(!e.buf().modified());
        assert_eq!(std::fs::read_to_string(r.0.join("a.txt")).unwrap(), "ONE\ntwo\n");
        assert!(r.git(&["diff", "--cached"]).contains("-one\n+ONE\n two\n"));
        // A buffer without a file.
        e.feed_str(":enew<CR>:Gread<CR>");
        assert_eq!(msg(&e), ("Git: this buffer has no file".into(), true));
    }

    #[test]
    fn dates() {
        assert_eq!(date(0, "+0000"), "1970-01-01");
        assert_eq!(date(1_700_000_000, "+0900"), "2023-11-15");
        assert_eq!(date(951_782_400, "-0100"), "2000-02-28");
        assert_eq!(date(951_782_400, "+0530"), "2000-02-29");
        assert_eq!(cut("山田太郎です", 7), "山田太");
    }

    #[test]
    fn blame_window() {
        let r = Repo::new("blame");
        let mut e = r.editor();
        let head = r.git(&["rev-parse", "HEAD"]);
        let date = r.git(&["log", "-1", "--format=%ad", "--date=short"]);
        // `:q` closes it as any window.
        e.feed_str(":Git blame<CR>:q<CR>");
        assert_eq!((e.wins.len(), e.buf().path.is_some()), (1, true));
        // A line not written yet is in it too.
        e.feed_str("Gothree<Esc>:G blame<CR>");
        assert_eq!(e.wins.len(), 2);
        let b = e.buf();
        assert_eq!((b.display_name().as_str(), b.opt.filetype.as_str(), b.modified(), b.path.is_none()), ("[git blame a.txt]", "fugitiveblame", false, true));
        let row = format!("{} kiri              {}", &head[..7], date.trim());
        assert_eq!(b.text.to_string(), format!("{row}\n{row}\n0000000 Not Committed Yet"));
        // On the left of the file's window, as wide as its lines, on the
        // same line; both scroll together.
        assert_eq!(b.cursor.line, 2);
        let (id, rect) = e.layout.rects()[0];
        assert_eq!((id, rect.x, rect.text_w()), (e.win, 0, row.len() + crate::window::gutter_width(b, &e.set, 0)));
        assert!(e.wins.iter().all(|w| w.opt.scrollbind));
        // `<CR>`: the commit of the line, in a split of the file's window.
        e.feed_str("<CR>");
        assert_eq!(msg(&e), ("Git: this line is not committed yet".into(), false));
        e.feed_str("gg<CR>");
        assert_eq!((e.wins.len(), e.buf().opt.filetype.as_str()), (3, "git"));
        assert!(e.buf().text.to_string().starts_with(&format!("commit {}", head.trim())));
        // Closing the file's window closes its blame.
        e.feed_str(":q<CR>");
        assert_eq!((e.wins.len(), e.buf().path.is_some()), (2, true));
        e.feed_str(":split<CR><C-w>j:q<CR>");
        assert_eq!((e.wins.len(), e.buf().path.is_some()), (1, true));
        // Outside a repository's files.
        e.feed_str(":enew<CR>:Git blame<CR>");
        assert_eq!(msg(&e), ("Git: this buffer has no file".into(), true));
    }
}
