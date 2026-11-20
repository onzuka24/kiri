//! Deep fog (#75): several agents work in one session without minding the
//! order or each other's half-done work, and what they made is looked at
//! once, as a diff, when the fog clears.
//!
//! `:set deepfog` notes the text of every buffer (a Rope copy: it shares
//! what does not change). Edits from outside (RPC) are marked and drawn in
//! fog on a screen; nothing else changes, so edits still cannot be lost
//! (`expect`), files are not broken, and undo works as ever. `:set
//! nodeepfog` (or RPC `fog` with `clear`) gives the diff since then: as
//! data over RPC, and in a new tab page when there is a screen. It works
//! the same with no screen at all (`--embed`): only the drawing is gone.
//!
//! Sessions started separately work in one fog as equals (#88): each one
//! `join`s (the first brings the fog) and `leave`s when done, and the fog
//! that a `join` brought clears when the last one leaves; that one gets the
//! diff. Members are connections; who changed what is not recorded.

use std::collections::BTreeSet;

use crate::diff;
use crate::editor::Editor;

/// What changed in one buffer since the fog came.
pub struct FogFile {
    pub buffer: usize,
    pub name: String,
    pub added: usize,
    pub removed: usize,
}

/// A buffer's name in what the fog shows: relative to the working
/// directory when it is under it, as `git diff` names files. Agents open
/// files by absolute paths as often as by relative ones.
fn fog_name(b: &crate::buffer::Buffer) -> String {
    let cwd = std::env::current_dir().ok();
    match (&b.path, cwd) {
        (Some(p), Some(cwd)) if p.is_absolute() => p.strip_prefix(&cwd).map(|r| r.display().to_string()).unwrap_or_else(|_| p.display().to_string()),
        _ => b.display_name(),
    }
}

/// Who is in the fog (#88): the connections that joined and have not left
/// or gone. `members` is `None` until someone joins, so a fog nobody
/// joined shows `[fog]` and one everybody left shows `[fog 0]`.
#[derive(Default)]
pub struct Peers {
    pub members: Option<BTreeSet<usize>>,
    /// The fog was brought by a `join`: it clears when the last member
    /// leaves. One brought by `:set deepfog` or `enter` stays for whoever
    /// brought it.
    pub by_join: bool,
}

/// What `leave` did.
pub enum Left {
    /// Others are still in the fog.
    Others(usize),
    /// It was the last member; `true` if the fog cleared with it.
    Last(bool),
}

fn lines(text: &str, empty: bool) -> Vec<&str> {
    if empty {
        Vec::new()
    } else {
        text.split('\n').collect()
    }
}

impl Editor {
    /// The fog comes: note every buffer's text as it is now.
    pub(crate) fn fog_enter(&mut self) {
        for b in &mut self.bufs {
            b.fog_base = Some((b.text.clone(), b.empty));
            b.fog.clear();
        }
        self.fog_peers = Peers::default();
    }

    /// Connection `conn` joins the fog, bringing it if there is none (then
    /// the diff starts now). Returns whether it brought the fog, and the
    /// number of members.
    pub(crate) fn fog_join(&mut self, conn: usize) -> (bool, usize) {
        let brought = !self.set.deepfog;
        if brought {
            self.set.deepfog = true;
            self.fog_enter();
            self.fog_peers.by_join = true;
        }
        let members = self.fog_peers.members.get_or_insert_with(BTreeSet::new);
        members.insert(conn);
        (brought, members.len())
    }

    /// Connection `conn` leaves the fog. The last one out clears a fog that
    /// a `join` brought (the caller takes the diff from `fog_clear`, so this
    /// only says so); `Err` if it was not in the fog.
    pub(crate) fn fog_leave(&mut self, conn: usize) -> Result<Left, String> {
        let fog = self.set.deepfog;
        let Some(members) = self.fog_peers.members.as_mut().filter(|m| fog && m.contains(&conn)) else {
            return Err("not in the deep fog (join it first, or it has cleared)".into());
        };
        members.remove(&conn);
        Ok(if members.is_empty() { Left::Last(self.fog_peers.by_join) } else { Left::Others(members.len()) })
    }

    /// Connection `conn` went without leaving (closed, crashed): it is no
    /// longer a member, but the fog stays even if it was the last, for
    /// nobody would get the diff. The person clears it, or the next session
    /// that joins carries on with it.
    pub(crate) fn fog_gone(&mut self, conn: usize) {
        if let Some(m) = &mut self.fog_peers.members {
            m.remove(&conn);
        }
    }

    /// Whether connection `conn` is in the fog now.
    pub fn in_fog(&self, conn: usize) -> bool {
        self.set.deepfog && self.fog_peers.members.as_ref().is_some_and(|m| m.contains(&conn))
    }

    /// The buffers that changed since the fog came, with lines added and
    /// removed.
    pub fn fog_files(&self) -> Vec<FogFile> {
        let mut out = Vec::new();
        for (i, b) in self.bufs.iter().enumerate() {
            let Some((base, empty)) = &b.fog_base else { continue };
            if *base == b.text && *empty == b.empty {
                continue;
            }
            let (old, new) = (base.to_string(), b.text.to_string());
            let (added, removed) = diff::stats(&diff::diff(&lines(&old, *empty), &lines(&new, b.empty)));
            out.push(FogFile { buffer: i, name: fog_name(b), added, removed });
        }
        out
    }

    /// Buffer `i`'s change since the fog came, in the unified format.
    pub fn fog_diff(&self, i: usize) -> String {
        let b = &self.bufs[i];
        let Some((base, empty)) = &b.fog_base else { return String::new() };
        let name = fog_name(b);
        diff::unified(&format!("a/{name}"), &format!("b/{name}"), &lines(&base.to_string(), *empty), &lines(&b.text.to_string(), b.empty), 3)
    }

    /// The fog clears. Returns what changed (the files, and the diff of
    /// them all); with a screen, the diff opens in a new tab page too.
    pub(crate) fn fog_clear(&mut self) -> (Vec<FogFile>, String) {
        let files = self.fog_files();
        let text: String = files.iter().map(|f| self.fog_diff(f.buffer)).collect();
        for b in &mut self.bufs {
            b.fog_base = None;
            b.fog.clear();
        }
        self.fog_peers = Peers::default();
        let (added, removed) = files.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
        if files.is_empty() {
            self.info("deep fog cleared: nothing changed");
        } else {
            self.info(format!("deep fog cleared: {} file(s) changed, +{added} -{removed}", files.len()));
            if self.has_screen {
                let mut b = self.empty_buffer();
                b.set_rope(ropey::Rope::from_str(text.trim_end_matches('\n')));
                b.empty = false;
                b.set_filetype("diff");
                b.scratch_name = Some("[deep fog]".into());
                b.mark_saved();
                self.bufs.push(b);
                let bi = self.bufs.len() - 1;
                self.tab_for_buffer(bi);
                self.info(format!("deep fog cleared: {} file(s) changed, +{added} -{removed}", files.len()));
            }
        }
        (files, text)
    }

    /// `deepfog` was set or reset: the fog comes or clears.
    pub(crate) fn fog_switched(&mut self, was: bool) {
        match (was, self.set.deepfog) {
            (false, true) => self.fog_enter(),
            (true, false) => {
                self.fog_clear();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;

    #[test]
    fn names_relative_to_the_working_directory() {
        let name = |p: std::path::PathBuf| {
            let mut b = Buffer::empty();
            b.path = Some(p);
            fog_name(&b)
        };
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(name(cwd.join("src").join("x.rs")), format!("src{}x.rs", std::path::MAIN_SEPARATOR));
        assert_eq!(name("src/x.rs".into()), "src/x.rs");
        let outside = std::env::temp_dir().join("elsewhere.txt");
        if !outside.starts_with(&cwd) {
            assert_eq!(name(outside.clone()), outside.display().to_string());
        }
        assert_eq!(fog_name(&Buffer::empty()), "[No Name]");
    }
}
