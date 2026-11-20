//! Git commands (#15), in place of vim-fugitive. `:Git {args}` (`:G`) runs
//! the external `git` at the top of the repository of the current file:
//! one line of output is a message, more open in a scratch buffer in a
//! split. `:Gread` takes the file back from the index, `:Gwrite` writes it
//! and stages it. Nothing runs until one of them is typed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::buffer::Buffer;
use crate::editor::Editor;

/// Run the Ex command `name` if it is one of the Git commands.
pub fn ex(ed: &mut Editor, name: &str, arg: &str) -> Option<Result<(), String>> {
    Some(match name {
        "Git" | "G" => git(ed, arg),
        "Gread" => read(ed),
        "Gwrite" => write(ed),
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
    let out = run(&top, &args)?;
    let out = out.trim_end();
    match out.lines().count() {
        0 => {}
        1 => ed.info(out),
        _ => {
            let mut b = Buffer::from_text(out);
            // A diff gets the colours of one; `git log`, `git show` and the rest those of git.
            let diff = out.starts_with("diff ") || out.starts_with("--- ");
            b.set_filetype(if diff { "diff" } else { "git" });
            b.scratch_name = Some(format!("[git {arg}]"));
            let b = ed.adopt(b);
            ed.bufs.push(b);
            if let Err(e) = ed.split_window(false, Some(ed.bufs.len() - 1), None) {
                ed.bufs.pop();
                return Err(e);
            }
        }
    }
    Ok(())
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
    let out = Command::new("git")
        .args(["--no-pager", "-c", "color.ui=never"])
        .args(args)
        .current_dir(dir)
        // The terminal is the editor's: git may not open an editor or ask
        // for a password in it (`commit` needs `-m`).
        .env("GIT_EDITOR", "false")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Git: cannot run git: {e}"))?;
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
    fn read_and_write() {
        let r = Repo::new("rw");
        let mut e = r.editor();
        std::fs::write(r.0.join("a.txt"), "staged\n").unwrap();
        r.git(&["add", "a.txt"]);
        e.feed_str(":Gread<CR>");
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
}
