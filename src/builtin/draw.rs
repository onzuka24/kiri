//! `:Draw` (#261): a drawing by hand, to give to the AI. It runs 'drawprg'
//! (by default `kiri-draw`, built from `draw/` of kiri's repository) with
//! the sketch directory, `.kiri/sketch/` of kiri's working directory, as its
//! last argument (as 'openprg' gets its path), made first. A drawing
//! program keeps to one thing: it saves its pictures there, where the MCP
//! bridge's `kiri_sketch` finds the latest for the AI. kiri does not wait
//! for it, and it goes on when kiri ends (a process group of its own, so
//! that the terminal's hangup does not end it). `kiri-hub draw` runs
//! `:Draw` in the kiri of the window in front.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::editor::Editor;

/// How to get the default 'drawprg'.
const GET: &str = "build it with draw/build.sh in kiri's repository";

/// Where the sketches of a kiri working in `cwd` go.
pub fn dir(cwd: &Path) -> PathBuf {
    cwd.join(".kiri").join("sketch")
}

/// `:Draw`.
pub fn ex(ed: &mut Editor, name: &str, arg: &str) -> Option<Result<(), String>> {
    (name == "Draw").then(|| if arg.trim().is_empty() { open(ed) } else { Err("Draw: takes no argument".into()) })
}

/// Run 'drawprg' on the sketch directory of kiri's working directory.
pub fn open(ed: &mut Editor) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| format!("Draw: {e}"))?;
    run(&ed.set.drawprg, &dir(&cwd))?;
    ed.info("drawing: the pictures saved go to .kiri/sketch/ (kiri_sketch gives the latest to the AI)");
    Ok(())
}

/// `prg` with `dir` (made first) as its last argument, not waited for.
fn run(prg: &str, dir: &Path) -> Result<(), String> {
    let mut words = prg.split_whitespace();
    let Some(cmd) = words.next() else { return Err("Draw: 'drawprg' is empty".into()) };
    std::fs::create_dir_all(dir).map_err(|e| format!("Draw: {}: {e}", dir.display()))?;
    let null = Stdio::null;
    let mut child = Command::new(cmd)
        .args(words)
        .arg(dir)
        .stdin(null())
        .stdout(null())
        .stderr(null())
        .process_group(0)
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("'drawprg': {cmd} is not installed ({GET})"),
            _ => format!("'drawprg': {cmd}: {e}"),
        })?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kiri-draw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The program gets its words and the sketch directory, made first;
    /// kiri does not wait for it.
    #[test]
    fn runs_the_program_on_the_sketch_directory() {
        let d = tmp("run");
        let (out, script) = (d.join("out"), d.join("draw"));
        std::fs::write(&script, format!("#!/bin/sh\n[ -d \"$2\" ] && printf '%s|%s' \"$1\" \"$2\" > '{0}.tmp' && mv '{0}.tmp' '{0}'\n", out.display())).unwrap();
        let sketch = dir(&d.join("my project"));
        assert_eq!(sketch, d.join("my project/.kiri/sketch"));
        assert_eq!(run(&format!("sh {} -x", script.display()), &sketch), Ok(()));
        let t = std::time::Instant::now();
        while !out.exists() && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&out).unwrap(), format!("-x|{}", sketch.display()));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn says_what_is_wrong() {
        let d = tmp("wrong");
        assert_eq!(run(" ", &d), Err("Draw: 'drawprg' is empty".into()));
        let e = run("kiri-no-such-draw --x", &d).unwrap_err();
        assert!(e.starts_with("'drawprg': kiri-no-such-draw is not installed"), "{e}");
        let mut ed = Editor::new();
        assert_eq!(ed.exec_ex("Draw here"), Err("Draw: takes no argument".into()));
        ed.set.drawprg = String::new();
        assert_eq!(ed.exec_ex("Draw"), Err("Draw: 'drawprg' is empty".into()));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
