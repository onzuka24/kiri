//! `:Hub` (#182): the hub's window from kiri. It runs 'hubprg' (by default
//! `kiri-hub`, which `cargo install` puts next to kiri), which starts the
//! hub of this kiri, or finds it running, and opens its window in the
//! browser. kiri listens first (`:Listen`, #108), for the hub to follow this
//! kiri. In Ghostty the program runs in a split of its own (`exec`, its log
//! there: the split closes when the hub ends, and the hub ends with this
//! kiri); elsewhere in the background (`--background`), on a thread of its
//! own, and what it said comes back as a message. Nothing runs before
//! `:Hub`: kiri knows nothing of the hub but the command to run (#7).

use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use crate::editor::Editor;

/// How to get the default 'hubprg'.
const GET: &str = "it comes with kiri: cargo install --path <kiri's repository> --locked";

/// What the shell says when there is no such program.
const NOT_FOUND: i32 = 127;

#[derive(Default)]
pub struct Hub {
    /// What a run in the background said (its message, whether an error),
    /// once it is done.
    done: Option<Receiver<(String, bool)>>,
}

/// `:Hub`.
pub fn ex(ed: &mut Editor, name: &str, arg: &str) -> Option<Result<(), String>> {
    (name == "Hub").then(|| if arg.trim().is_empty() { open(ed) } else { Err("Hub: takes no argument".into()) })
}

/// Run 'hubprg': in a Ghostty split, or in the background.
pub fn open(ed: &mut Editor) -> Result<(), String> {
    let prg = ed.set.hubprg.trim().to_string();
    if prg.is_empty() {
        return Err("Hub: 'hubprg' is empty".into());
    }
    if ed.socket.is_none() && ed.listener.is_some() {
        ed.listen(None)?;
    }
    #[cfg(feature = "ghostty")]
    if let Ok(tty) = crate::builtin::ghostty::ready(ed) {
        use crate::builtin::{ghostty, grid::Step};
        let s = ghostty::split_run_script(&tty, ed.socket.as_deref(), &format!("exec {prg}"));
        ghostty::submit(ed, ghostty::Job::Grid(s, Step::Focus));
        ed.info(format!("the hub: {prg} in a Ghostty split"));
        return Ok(());
    }
    background(ed, &prg);
    Ok(())
}

/// `prg --background` on a thread of its own (with a screen), what it says
/// taken by `take`; without a screen it is waited for.
fn background(ed: &mut Editor, prg: &str) {
    let (tx, rx) = mpsc::channel();
    let (cmd, name) = (format!("{prg} --background"), prg.split_whitespace().next().unwrap_or_default().to_string());
    let wake = ed.waker.clone();
    let job = move || {
        let _ = tx.send(run(&cmd, &name));
        if let Some(w) = &wake {
            w();
        }
    };
    ed.hub.done = Some(rx);
    if ed.waker.is_some() {
        std::thread::spawn(job);
        ed.info("the hub: starting…");
    } else {
        job();
        take(ed);
    }
}

/// Run `cmd` with `sh`: its last line, and whether it failed.
fn run(cmd: &str, name: &str) -> (String, bool) {
    let out = match Command::new("sh").arg("-c").arg(cmd).stdin(Stdio::null()).output() {
        Ok(o) => o,
        Err(e) => return (format!("Hub: {e}"), true),
    };
    let last = |b: &[u8]| String::from_utf8_lossy(b).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default().trim().to_string();
    match out.status.code() {
        Some(0) => (last(&out.stdout), false),
        Some(NOT_FOUND) => (format!("'hubprg': {name} is not installed ({GET})"), true),
        code => {
            let e = last(&out.stderr);
            (if e.is_empty() { format!("Hub: {name} ended with {}", code.unwrap_or(-1)) } else { e }, true)
        }
    }
}

/// What a run in the background said, once it is done (the screen's loop
/// calls it when woken).
pub fn take(ed: &mut Editor) {
    let Some(rx) = &ed.hub.done else { return };
    let Ok((m, error)) = rx.try_recv() else { return };
    ed.hub.done = None;
    if error {
        ed.msg = Some((m, true));
    } else {
        ed.info(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kiri-hub-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// An editor outside Ghostty whose 'hubprg' is `script`.
    fn ed(dir: &Path, script: &str) -> Editor {
        let prg = dir.join("hub");
        std::fs::write(&prg, script).unwrap();
        let mut e = Editor::new();
        #[cfg(feature = "ghostty")]
        {
            e.ghostty.term = Some("Apple_Terminal".into());
        }
        e.set.hubprg = format!("sh {}", prg.display());
        e
    }

    /// Outside Ghostty: `--background`, its last line the message (without
    /// a screen it is waited for); what fails says why.
    #[test]
    fn background() {
        let dir = tmp("bg");
        let mut e = ed(&dir, &format!("echo \"$@\" > {}/args\necho starting\necho 'kiri hub: the window is at http://127.0.0.1:1/?t=k'\n", dir.display()));
        assert_eq!(e.exec_ex("Hub"), Ok(()));
        assert_eq!(std::fs::read_to_string(dir.join("args")).unwrap(), "--background\n");
        assert_eq!(e.msg, Some(("kiri hub: the window is at http://127.0.0.1:1/?t=k".into(), false)));
        assert!(e.hub.done.is_none());

        let mut e = ed(&dir, "echo 'kiri-hub: mix (Elixir) is not found' >&2\nexit 1\n");
        assert_eq!(e.exec_ex("Hub"), Ok(()));
        assert_eq!(e.msg, Some(("kiri-hub: mix (Elixir) is not found".into(), true)));

        e.set.hubprg = "kiri-no-such-hub".into();
        assert_eq!(e.exec_ex("Hub"), Ok(()));
        assert!(e.msg.as_ref().is_some_and(|m| m.1 && m.0.starts_with("'hubprg': kiri-no-such-hub is not installed")), "{:?}", e.msg);

        assert_eq!(e.exec_ex("Hub x"), Err("Hub: takes no argument".into()));
        e.set.hubprg = " ".into();
        assert_eq!(e.exec_ex("Hub"), Err("Hub: 'hubprg' is empty".into()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// With a screen the program runs on a thread, and the screen's loop is
    /// woken when it is done.
    #[test]
    fn woken() {
        let dir = tmp("woken");
        let mut e = ed(&dir, "sleep 0.2\necho 'kiri hub: the window is at http://x'\n");
        let (tx, rx) = mpsc::channel();
        e.waker = Some(std::sync::Arc::new(move || {
            let _ = tx.send(());
        }));
        assert_eq!(e.exec_ex("Hub"), Ok(()));
        assert_eq!(e.msg, Some(("the hub: starting…".into(), false)));
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("woken");
        e.take_background();
        assert_eq!(e.msg, Some(("kiri hub: the window is at http://x".into(), false)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// In Ghostty: a split of its own, below kiri's terminal, with this
    /// kiri's socket in its environment and the program typed with `exec`.
    #[cfg(feature = "ghostty")]
    #[test]
    fn ghostty_split() {
        let s = crate::builtin::ghostty::split_run_script("/dev/ttys9", Some(Path::new("/t/k.sock")), "exec kiri-hub");
        assert!(s.contains("first terminal whose tty is \"/dev/ttys9\""), "{s}");
        assert!(s.contains("set made to split t direction down with configuration {environment variables:{\"KIRI_SOCKET=/t/k.sock\"}}"), "{s}");
        assert!(s.contains("\tinput text \"exec kiri-hub\" to made\n\tsend key \"enter\" to made\n"), "{s}");
        assert!(s.find("focus t").unwrap() < s.find("input text").unwrap(), "{s}");
    }
}
