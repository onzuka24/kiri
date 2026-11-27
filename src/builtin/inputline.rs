//! The input line (#91): a small
//! window across the top whose buffer is what is being written, edited
//! with all of kiri's keys. `<CR>`, in Normal or Insert mode, hands the
//! whole buffer to its owner and empties it (`u` brings it back); `<C-p>`
//! and `<C-n>` go through what was sent. In the pass-through mode every
//! typed key goes to the owner as it is, until `<C-\><C-n>`.
//!
//! A new owner adds itself to `Owner`; this module knows nothing else of
//! where the text goes.

use crate::buffer::Pos;
use crate::editor::{Editor, Mode};
use crate::key::Key;
use crate::window::{View, WinOpts, Window};

/// Who gets what is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The Ghostty split (#91, `builtin::ghostty`).
    Ghostty,
}

impl Owner {
    fn name(self) -> &'static str {
        match self {
            Owner::Ghostty => "ghostty",
        }
    }

    fn send(self, ed: &mut Editor, text: &str) -> Result<(), String> {
        match self {
            Owner::Ghostty => crate::builtin::ghostty::run(ed, text),
        }
    }

    fn send_key(self, ed: &mut Editor, key: Key) {
        match self {
            Owner::Ghostty => crate::builtin::ghostty::send_key(ed, key),
        }
    }

    /// The input line is not shown any more.
    fn closed(self, ed: &mut Editor) {
        match self {
            Owner::Ghostty => crate::builtin::ghostty::close(ed),
        }
    }

    /// The Normal mode mappings of the input line, `(lhs, rhs)`.
    fn keys(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Owner::Ghostty => crate::builtin::ghostty::INPUT_KEYS,
        }
    }
}

/// The file type of the input line: `FileType` autocommands in the kirirc
/// can map keys there (`nmap <buffer>`, #129).
pub const FILETYPE: &str = "kiriinput";

/// The current buffer is a new input line of `owner`: its mappings, as
/// `:nnoremap <buffer>` so that `:nunmap <buffer>` removes them, then its
/// type and the `FileType` autocommands, which may change them.
fn made(ed: &mut Editor, owner: Owner) {
    for (lhs, rhs) in owner.keys() {
        ed.exec_ex(&format!("nnoremap <buffer> {lhs} {rhs}")).expect("the input line's mappings are valid");
    }
    ed.bufm().set_filetype(FILETYPE);
    ed.fire(crate::autocmd::Event::FileType, FILETYPE);
}

/// The input line, and the pass-through mode.
#[derive(Default)]
pub struct InputLine {
    /// The buffer (`Buffer::id`) of the input line, and its owner.
    line: Option<(usize, Owner)>,
    /// What was sent, the oldest first.
    history: Vec<String>,
    /// Where `<C-p>` has got to in `history`, and what was written before.
    back: Option<(usize, String)>,
    /// The pass-through mode, and to whom.
    pub passthrough: Option<Owner>,
    /// `<C-\>` came last in the pass-through mode.
    escape: bool,
    /// A window showed the input line when the last key was done.
    shown: bool,
}

/// The lines of text of the window.
const HEIGHT: usize = 3;
/// What `history` keeps.
const HISTORY: usize = 100;

/// Open the input line of `owner` across the top of the tab page, or go to
/// it.
pub fn open(ed: &mut Editor, owner: Owner) -> Result<(), String> {
    let found = ed.input_line.line.and_then(|(id, _)| ed.bufs.iter().position(|b| b.id == id));
    let new = found.is_none();
    let bi = match found {
        Some(bi) => bi,
        None => {
            let mut b = ed.empty_buffer();
            b.scratch_name = Some(format!("[{} input]", owner.name()));
            ed.bufs.push(b);
            ed.bufs.len() - 1
        }
    };
    ed.input_line.line = Some((ed.bufs[bi].id, owner));
    if ed.cur == bi {
        return Ok(());
    }
    let active = ed.win;
    if let Some(id) = ed.wins.iter().find(|w| w.id != active && w.buf == bi).map(|w| w.id) {
        ed.goto_win(id);
        return Ok(());
    }
    let id = ed.next_win;
    ed.layout.split_edge(id, false, false, HEIGHT + 1)?;
    ed.next_win += 1;
    ed.save_view();
    let w = &ed.wins[ed.win_idx(ed.win)];
    let (jumps, alt) = (w.jumps.clone(), w.alt);
    // Its height stays when the other windows are made equal (#175).
    let opt = WinOpts { winfixheight: true, ..ed.set.win.clone() };
    ed.wins.push(Window { id, buf: bi, view: View::of(&ed.bufs[bi]), jumps, alt, opt, scb_pos: 0, folds: Default::default() });
    ed.prev_win = Some(ed.win);
    ed.win = id;
    ed.load_view();
    if new {
        made(ed, owner);
    }
    ed.sync_layout();
    Ok(())
}

/// Make the current buffer the input line of `owner`, named `name`: the
/// kiri of a cell's input line in the Ghostty grid (#103), its one window.
pub fn here(ed: &mut Editor, owner: Owner, name: String) {
    let cur = ed.cur;
    ed.bufs[cur].scratch_name = Some(name);
    ed.input_line.line = Some((ed.bufs[cur].id, owner));
    made(ed, owner);
}

/// The owner of the input line, when it is the current buffer.
pub fn current(ed: &Editor) -> Option<Owner> {
    let (id, owner) = ed.input_line.line?;
    (ed.buf().id == id).then_some(owner)
}

/// Start the pass-through mode to `owner`.
pub fn pass_through(ed: &mut Editor, owner: Owner) {
    ed.input_line.passthrough = Some(owner);
    ed.input_line.escape = false;
    ed.msg = None;
}

/// What the last row says in the pass-through mode.
pub fn label(ed: &Editor) -> Option<&'static str> {
    ed.input_line.passthrough.map(|_| "-- PASS-THROUGH -- (<C-\\><C-n> to leave)")
}

/// A typed key, before the mappings: in the pass-through mode it goes to
/// the owner, but `<C-\><C-n>` ends the mode.
pub fn typed(ed: &mut Editor, key: Key) -> bool {
    let Some(owner) = ed.input_line.passthrough else { return false };
    // The terminal gives `<C-\>` as `<C-4>`.
    let bslash = matches!(key, Key::Ctrl('\\') | Key::Ctrl('4'));
    if std::mem::take(&mut ed.input_line.escape) {
        if key == Key::Ctrl('n') {
            ed.input_line.passthrough = None;
            return true;
        }
        owner.send_key(ed, Key::Ctrl('\\'));
    } else if bslash {
        ed.input_line.escape = true;
        return true;
    }
    owner.send_key(ed, key);
    true
}

/// A key about to run (after the mappings): `<CR>`, `<C-p>` and `<C-n>` in
/// the input line, in Normal mode with nothing pending and in Insert mode.
pub fn key(ed: &mut Editor, key: Key) -> bool {
    let Some((id, owner)) = ed.input_line.line else { return false };
    let Some(bi) = ed.bufs.iter().position(|b| b.id == id) else {
        ed.input_line.line = None;
        return false;
    };
    let here = match ed.mode {
        Mode::Normal => ed.pending.is_empty(),
        Mode::Insert | Mode::Replace => !ed.insert_ctrl_r,
        _ => false,
    };
    if ed.cur != bi || !here || ed.replaying {
        return false;
    }
    let il = &mut ed.input_line;
    match key {
        Key::Enter => {
            let text = ed.bufs[bi].text.to_string();
            set(ed, bi, "");
            let il = &mut ed.input_line;
            il.back = None;
            if !text.trim().is_empty() && il.history.last() != Some(&text) {
                il.history.push(text.clone());
                if il.history.len() > HISTORY {
                    il.history.remove(0);
                }
            }
            if let Err(e) = owner.send(ed, &text) {
                ed.error(e);
            }
        }
        Key::Ctrl('p') => {
            let i = il.back.as_ref().map_or(il.history.len(), |b| b.0);
            if i == 0 {
                ed.beeped = true;
                return true;
            }
            let draft = il.back.take().map_or_else(|| ed.bufs[bi].text.to_string(), |b| b.1);
            let text = il.history[i - 1].clone();
            il.back = Some((i - 1, draft));
            set(ed, bi, &text);
        }
        Key::Ctrl('n') => {
            let Some((i, draft)) = il.back.take() else {
                ed.beeped = true;
                return true;
            };
            let text = if i + 1 < il.history.len() {
                il.back = Some((i + 1, draft));
                il.history[i + 1].clone()
            } else {
                draft
            };
            set(ed, bi, &text);
        }
        _ => return false,
    }
    true
}

/// At the end of every key: the input line has no file to write, so it is
/// never "modified" (no `[+]`, and `:q` does not stop at it). When no
/// window shows it any more (`:q`, `<C-w>c`, `:only`, a tab page closed,
/// another buffer in its window), its owner hears of it: the Ghostty split
/// closes with it.
pub fn unmodified(ed: &mut Editor) {
    let Some((id, owner)) = ed.input_line.line else { return };
    let Some(bi) = ed.bufs.iter().position(|b| b.id == id) else { return };
    ed.bufs[bi].mark_saved();
    let active = ed.win;
    let cur = ed.cur;
    let shown = ed.wins.iter().any(|w| (if w.id == active { cur } else { w.buf }) == bi) || ed.tabs.iter().any(|t| t.wins.iter().any(|w| w.buf == bi));
    if std::mem::replace(&mut ed.input_line.shown, shown) && !shown {
        owner.closed(ed);
    }
}

/// Make the input line hold `text`, the cursor at its end, as an undo
/// step of its own (what is being typed stays one too).
fn set(ed: &mut Editor, bi: usize, text: &str) {
    let past = matches!(ed.mode, Mode::Insert | Mode::Replace);
    ed.external_edit_in(bi, |b| {
        b.set_text(text);
        let l = b.last_line();
        let len = b.line_len(l);
        b.cursor = Pos::new(l, if past { len } else { len.saturating_sub(1) });
    });
    ed.bufs[bi].mark_saved();
}
