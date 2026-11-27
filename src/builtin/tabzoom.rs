//! The Ghostty splits hidden away from their tab page (#119, the feature
//! `tabzoom`, not in the default build).
//!
//! The splits (`:Ghostty`'s and the grid's, #103) belong to the tab page
//! they were opened in: in any other, kiri's terminal is zoomed to the
//! whole Ghostty window (`toggle_split_zoom`), and back there it is not.
//! Only "is the current tab page the owner" is looked at, when a key or an
//! Ex command is done (`follow_tab`), not each way of going to a tab page.
//! Left out of the default build (2026-11-27, the person found it awkward
//! to use): without it, the splits stay as they are in every tab page.

use crate::builtin::ghostty::{find, submit, Job};
use crate::builtin::grid::Step;
use crate::editor::Editor;

/// Whose the splits are and whether kiri's terminal is zoomed. Ghostty's
/// AppleScript cannot tell whether a terminal is zoomed, so this is what
/// kiri asked for; when the person zoomed by hand it is the other way,
/// which the size kiri's terminal gets shows (`resized`).
#[derive(Default)]
pub(crate) struct Zoom {
    /// A window of the tab page that owns the splits (tab pages have no id).
    /// When it closes, the current tab page becomes the owner.
    pub(crate) owner: Option<usize>,
    /// kiri's terminal is zoomed.
    pub(crate) on: bool,
    /// A toggle was sent and its resize not seen: zoomed after it, and the
    /// size before.
    sent: Option<(bool, (usize, usize))>,
}

/// Zoom kiri's terminal (on tty `tty`) to the whole window, or back: the
/// other splits are hidden meanwhile, and what runs in them goes on.
pub fn zoom_script(tty: &str) -> String {
    format!("tell application \"Ghostty\"\n{}\tperform action \"toggle_split_zoom\" on t\nend tell\n", find("tty", tty))
}

/// The tab page that has the window `id`.
fn tab_of(ed: &Editor, id: usize) -> Option<usize> {
    if ed.wins.iter().any(|w| w.id == id) {
        return Some(ed.tab);
    }
    ed.tabs.iter().position(|t| t.wins.iter().any(|w| w.id == id))
}

/// Toggle the zoom of kiri's terminal. `check`: see whether its size goes
/// the way asked (`resized`).
fn toggle(ed: &mut Editor, check: bool) {
    let Some(tty) = ed.ghostty.tty.clone() else { return };
    let z = &mut ed.ghostty.zoom;
    z.on = !z.on;
    z.sent = check.then_some((z.on, ed.screen));
    submit(ed, Job::Grid(zoom_script(&tty), Step::Zoom));
}

/// The current tab page owns the splits now, and they are shown: before a
/// split opens or the focus goes to one, from whatever tab page.
pub(crate) fn own(ed: &mut Editor) {
    ed.ghostty.zoom.owner = Some(ed.win);
    if ed.ghostty.zoom.on {
        toggle(ed, true);
    }
}

/// The splits are shown again, before they close.
pub(crate) fn unzoom(ed: &mut Editor) {
    if ed.ghostty.zoom.on {
        toggle(ed, false);
    }
}

/// At the end of a key or an Ex command (not inside `:normal`): kiri's
/// terminal zoomed when there are splits and the current tab page is not
/// theirs, else not. Nothing at all with no split and no zoom.
pub fn follow_tab(ed: &mut Editor) {
    let g = &ed.ghostty;
    // An input line's kiri: its tab page commands are the editing kiri's.
    if g.grid.peer.is_some() {
        return;
    }
    let shown = g.open || g.grid.table.is_some();
    if !shown && !g.zoom.on {
        return;
    }
    let away = shown
        && match g.zoom.owner.and_then(|id| tab_of(ed, id)) {
            Some(t) => t != ed.tab,
            None => {
                ed.ghostty.zoom.owner = Some(ed.win);
                false
            }
        };
    if away != ed.ghostty.zoom.on {
        toggle(ed, shown);
    }
}

/// kiri's terminal got a new size. After a toggle, it grows when zoomed and
/// shrinks when not; the other way, the person had zoomed or unzoomed by
/// hand (Ghostty's own key), and the toggle is sent once more.
pub fn resized(ed: &mut Editor) {
    let Some((on, (w, h))) = ed.ghostty.zoom.sent.take() else { return };
    let (nw, nh) = ed.screen;
    if (nw, nh) == (w, h) || (nw * nh > w * h) == on {
        return;
    }
    if let Some(tty) = ed.ghostty.tty.clone() {
        submit(ed, Job::Grid(zoom_script(&tty), Step::Zoom));
    }
}

/// On quit: the job that shows the splits again, before they close.
pub(crate) fn quit(ed: &mut Editor) -> Option<Job> {
    if !std::mem::take(&mut ed.ghostty.zoom.on) {
        return None;
    }
    ed.ghostty.tty.as_deref().map(|tty| Job::Grid(zoom_script(tty), Step::Zoom))
}
