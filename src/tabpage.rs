//! Tab pages: several window layouts, one of them on screen.
//!
//! The windows of the current tab page stay where the rest of the editor
//! expects them (`Editor::wins`, `win`, `layout`); the other tab pages wait
//! in `Editor::tabs`, whose entry for the current one is empty. Going to
//! another tab page swaps them.

use std::path::Path;

use crate::editor::Editor;
use crate::window::{Layout, Rect, View, Window};

/// The windows of a tab page that is not on screen.
pub struct Tab {
    pub wins: Vec<Window>,
    pub win: usize,
    pub prev_win: Option<usize>,
    pub layout: Layout,
}

impl Tab {
    /// The entry of the current tab page: its windows are in the editor.
    pub(crate) fn current() -> Tab {
        Tab { wins: Vec::new(), win: 0, prev_win: None, layout: Layout::new(0, 0, 0) }
    }
}

/// A path as the tab line shows it: directories cut to their first
/// character (`src/deep/c.md` is `s/d/c.md`).
fn shorten(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let n = parts.len();
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| if i + 1 == n { p.to_string() } else { p.chars().take(if p.starts_with('.') { 2 } else { 1 }).collect() })
        .collect::<Vec<_>>()
        .join("/")
}

impl Editor {
    /// Rows the tab line takes: one, when there is more than one tab page.
    pub fn tabline_rows(&self) -> usize {
        usize::from(self.tabs.len() > 1 && self.screen.1 >= 4)
    }

    /// Size of the area the windows share (the screen without the command
    /// line and the tab line).
    pub(crate) fn layout_size(&self) -> (usize, usize) {
        (self.screen.0, self.screen.1 - 1 - self.tabline_rows())
    }

    /// The windows of the current tab page with their places on screen.
    pub fn rects(&self) -> Vec<(usize, Rect)> {
        let y0 = self.tabline_rows();
        self.layout.rects().into_iter().map(|(id, r)| (id, Rect { y: r.y + y0, ..r })).collect()
    }

    /// Every window that is not the active one, in all tab pages.
    pub(crate) fn other_wins(&self) -> impl Iterator<Item = &Window> {
        self.wins.iter().filter(|w| w.id != self.win).chain(self.tabs.iter().flat_map(|t| t.wins.iter()))
    }

    /// Put the current tab page away (its entry in `tabs` must be empty).
    fn stash_tab(&mut self) {
        self.save_view();
        let layout = std::mem::replace(&mut self.layout, Layout::new(0, 0, 0));
        self.tabs[self.tab] = Tab { wins: std::mem::take(&mut self.wins), win: self.win, prev_win: self.prev_win.take(), layout };
    }

    /// Make tab page `i` (stashed) the current one.
    fn show_tab(&mut self, i: usize) {
        let t = std::mem::replace(&mut self.tabs[i], Tab::current());
        (self.wins, self.win, self.prev_win, self.layout) = (t.wins, t.win, t.prev_win, t.layout);
        self.tab = i;
        self.load_view();
        self.relayout();
    }

    /// Fit the current layout to the screen (the tab line may have come or
    /// gone, or the terminal changed while this tab page was away).
    pub(crate) fn relayout(&mut self) {
        let (w, h) = self.layout_size();
        self.layout.resize(w, h);
        self.sync_layout();
    }

    /// Go to tab page `i` (from 0).
    pub fn goto_tab(&mut self, i: usize) {
        if i != self.tab && i < self.tabs.len() {
            self.stash_tab();
            self.show_tab(i);
        }
    }

    /// `gt` / `:tabnext`: the next tab page, or number `count` (from 1).
    pub(crate) fn tab_next(&mut self, count: Option<usize>) {
        match count {
            None => self.goto_tab((self.tab + 1) % self.tabs.len()),
            Some(n) if (1..=self.tabs.len()).contains(&n) => self.goto_tab(n - 1),
            Some(_) => self.beeped = true,
        }
    }

    /// `gT` / `:tabprevious`: `count` tab pages back, wrapping around.
    pub(crate) fn tab_prev(&mut self, count: Option<usize>) {
        let n = self.tabs.len();
        self.goto_tab((self.tab + n - count.unwrap_or(1) % n) % n);
    }

    /// A new tab page at position `at` (from 0) with one window on an empty
    /// buffer, or on `file`.
    pub(crate) fn tab_new(&mut self, at: usize, file: Option<&Path>) -> Result<(), String> {
        let jumps = self.jumplist().clone();
        self.stash_tab();
        self.bufs.push(self.empty_buffer());
        let bi = self.bufs.len() - 1;
        self.open_tab(at, Window { id: self.next_win, buf: bi, view: View::of(&self.bufs[bi]), jumps, alt: None, opt: self.set.win.clone(), scb_pos: 0, folds: Default::default() });
        self.next_win += 1;
        match file {
            Some(p) => self.open(p),
            None => Ok(()),
        }
    }

    /// A new tab page after this one showing buffer `bi` (`-p`).
    pub fn tab_for_buffer(&mut self, bi: usize) {
        let jumps = self.jumplist().clone();
        self.stash_tab();
        self.open_tab(self.tab + 1, Window { id: self.next_win, buf: bi, view: View::of(&self.bufs[bi]), jumps, alt: None, opt: self.set.win.clone(), scb_pos: 0, folds: Default::default() });
        self.next_win += 1;
    }

    /// Insert a tab page at `at` holding `w` alone, and show it. The tab
    /// page that was current must be stashed.
    fn open_tab(&mut self, at: usize, w: Window) {
        let at = at.min(self.tabs.len());
        self.tabs.insert(at, Tab::current());
        self.tab = at;
        (self.win, self.prev_win) = (w.id, None);
        self.wins = vec![w];
        let (width, height) = self.layout_size();
        self.layout = Layout::new(self.win, width, height);
        self.load_view();
        self.sync_layout();
    }

    /// `CTRL-W T` / `:tab {cmd}`: move the active window to a new tab page
    /// after this one.
    pub(crate) fn window_to_tab(&mut self) -> Result<(), String> {
        if self.wins.len() == 1 {
            return Err("E1: Already only one window".into());
        }
        self.save_view();
        let id = self.win;
        let i = self.wins.iter().position(|w| w.id == id).expect("the active window exists");
        let w = self.wins.remove(i);
        let order = self.layout.ids();
        let pos = order.iter().position(|&x| x == id).unwrap_or(0);
        self.layout.remove(id, &crate::window::fixed_sizes(&self.wins));
        // Focus in the tab page left behind: as when a window is closed.
        let fallback = if pos > 0 { order[pos - 1] } else { order[1] };
        self.win = self.prev_win.take().filter(|p| self.wins.iter().any(|w| w.id == *p)).unwrap_or(fallback);
        self.load_view();
        self.stash_tab();
        self.open_tab(self.tab + 1, w);
        Ok(())
    }

    /// `:tabclose`: close tab page `i` with its windows (the buffers stay).
    /// The one that follows it becomes current.
    pub(crate) fn tab_close(&mut self, i: usize) -> Result<(), String> {
        if self.tabs.len() == 1 {
            return Err("E784: Cannot close last tab page".into());
        }
        if i == self.tab {
            self.save_view();
            self.tabs.remove(i);
            self.show_tab(i.min(self.tabs.len() - 1));
        } else {
            self.tabs.remove(i);
            self.tab -= usize::from(i < self.tab);
            self.relayout();
        }
        Ok(())
    }

    /// `:tabonly`: close all other tab pages.
    pub(crate) fn tab_only(&mut self) {
        let cur = std::mem::replace(&mut self.tabs[self.tab], Tab::current());
        self.tabs = vec![cur];
        self.tab = 0;
        self.relayout();
    }

    /// `:tabmove`: put the current tab page after tab page `after` (0: first).
    pub(crate) fn tab_move(&mut self, after: usize) {
        let t = self.tabs.remove(self.tab);
        // `after` counts the tab pages as they were, this one included.
        let at = (after - usize::from(after > self.tab)).min(self.tabs.len());
        self.tabs.insert(at, t);
        self.tab = at;
    }

    /// Label of tab page `i` for the tab line: how many windows (if more
    /// than one), `+` if a buffer in them is modified, the active window's
    /// buffer.
    pub fn tab_label(&self, i: usize) -> String {
        let (wins, cur): (Vec<usize>, usize) = if i == self.tab {
            (self.wins.iter().map(|w| if w.id == self.win { self.cur } else { w.buf }).collect(), self.cur)
        } else {
            let t = &self.tabs[i];
            (t.wins.iter().map(|w| w.buf).collect(), t.wins.iter().find(|w| w.id == t.win).map_or(0, |w| w.buf))
        };
        let mut s = String::new();
        if wins.len() > 1 {
            s.push_str(&wins.len().to_string());
        }
        if wins.iter().any(|&b| self.bufs[b].modified()) {
            s.push('+');
        }
        if !s.is_empty() {
            s.push(' ');
        }
        s + &shorten(&self.bufs[cur].display_name())
    }

    /// The tab page number a command's count means (`:0tabnew`, `:-tabnew`,
    /// `:$tabnew`, `:+2tabnext`): from 0 (before the first) to the number
    /// of tab pages. Without one, `default`.
    pub(crate) fn tab_count(&self, count: &str, default: usize) -> Result<usize, String> {
        let (n, cur) = (self.tabs.len() as isize, self.tab as isize + 1);
        let num = |s: &str, d: isize| if s.is_empty() { Ok(d) } else { s.parse::<isize>().map_err(|_| format!("E474: Invalid argument: {count}")) };
        let v = match count.chars().next() {
            None => return Ok(default),
            Some('$') if count.len() == 1 => n,
            Some('.') if count.len() == 1 => cur,
            Some('+') => cur + num(&count[1..], 1)?,
            Some('-') => cur - num(&count[1..], 1)?,
            Some(_) => num(count, 0)?,
        };
        if (0..=n).contains(&v) {
            Ok(v as usize)
        } else {
            Err("E16: Invalid range".into())
        }
    }

    /// The Ex commands for tab pages. `count` is what was written before
    /// the command name (a tab page number, not a line range); `None` if
    /// `name` is not one of them.
    pub(crate) fn ex_tab(&mut self, count: &str, name: &str, arg: &str) -> Option<Result<(), String>> {
        let is = |full: &str, min: usize| name.len() >= min && full.starts_with(name);
        let cur = self.tab + 1;
        // A count may also come after the name (`:tabnext 3`, `:tabclose $`).
        let spec = if arg.is_empty() { count } else { arg };
        Some(if is("tabnew", 6) || is("tabedit", 4) {
            let file = (!arg.is_empty()).then(|| crate::ex::expand_tilde(arg));
            self.tab_count(count, cur).and_then(|at| self.tab_new(at, file.as_deref().map(Path::new)))
        } else if is("tabclose", 4) {
            match self.tab_count(spec, cur) {
                Ok(0) => Err("E16: Invalid range".into()),
                Ok(i) => self.tab_close(i - 1),
                Err(e) => Err(e),
            }
        } else if is("tabonly", 4) {
            self.tab_only();
            Ok(())
        } else if is("tabnext", 4) {
            match self.tab_count(spec, 0) {
                Ok(0) if spec.is_empty() => {
                    self.tab_next(None);
                    Ok(())
                }
                Ok(0) => Err("E16: Invalid range".into()),
                Ok(n) => {
                    self.goto_tab(n - 1);
                    Ok(())
                }
                Err(e) => Err(e),
            }
        } else if is("tabprevious", 4) || is("tabNext", 4) {
            let n = if spec.is_empty() { Some(1) } else { spec.parse::<usize>().ok().filter(|n| *n > 0) };
            n.map(|n| self.tab_prev(Some(n))).ok_or_else(|| "E16: Invalid range".to_string())
        } else if is("tabfirst", 6) || is("tabrewind", 4) {
            self.goto_tab(0);
            Ok(())
        } else if is("tablast", 4) {
            self.goto_tab(self.tabs.len() - 1);
            Ok(())
        } else if is("tabmove", 4) {
            // `+N` / `-N` move by that many places; a number is the tab
            // page to come after.
            let by = |s: &str| if s.is_empty() { Some(1) } else { s.parse::<usize>().ok() };
            let after = match spec.split_at(usize::from(spec.starts_with(['+', '-']))) {
                ("+", n) => by(n).map(|n| self.tab + 1 + n).filter(|a| *a <= self.tabs.len()).ok_or_else(|| "E16: Invalid range".to_string()),
                ("-", n) => by(n).and_then(|n| self.tab.checked_sub(n)).ok_or_else(|| "E16: Invalid range".to_string()),
                _ => self.tab_count(spec, self.tabs.len()),
            };
            after.map(|after| self.tab_move(after))
        } else if name == "tabs" {
            let rows: Vec<String> = (0..self.tabs.len()).map(|i| format!("{} {:>2} {}", if i == self.tab { '>' } else { ' ' }, i + 1, self.tab_label(i))).collect();
            self.info(rows.join("\n"));
            Ok(())
        } else if name == "tab" {
            // `:tab {cmd}`: the window `cmd` opens goes to a new tab page.
            let before = self.wins.len();
            self.exec_ex(arg).and_then(|()| if self.wins.len() > before { self.window_to_tab() } else { Ok(()) })
        } else {
            return None;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed() -> Editor {
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.bufs[0] = crate::buffer::Buffer::from_text("one\ntwo\nthree");
        e.bufs[0].set_path("a.txt".into());
        e.resize(40, 10);
        e
    }

    /// Current tab page (from 1) and the buffer names of all of them.
    fn tabs(e: &Editor) -> (usize, Vec<String>) {
        (e.tab + 1, (0..e.tabs.len()).map(|i| e.tab_label(i)).collect())
    }

    fn names(e: &Editor) -> String {
        tabs(e).1.join(" ")
    }

    #[test]
    fn new_close_and_move() {
        // The same steps as in Neovim (see the notes in CLAUDE.md).
        let mut e = ed();
        for c in ["tabnew", "tabnew", "tabnew"] {
            e.run_ex(c);
        }
        for (i, n) in ["b", "c", "d"].iter().enumerate() {
            e.goto_tab(i + 1);
            e.bufm().set_path((*n).into());
        }
        assert_eq!(tabs(&e), (4, vec!["a.txt".into(), "b".into(), "c".into(), "d".into()]));
        // Where a count puts the new tab page.
        e.run_ex("tabnext 2");
        e.run_ex("-tabnew");
        e.bufm().set_path("before".into());
        assert_eq!((e.tab + 1, names(&e)), (2, "a.txt before b c d".into()));
        e.run_ex("0tabnew");
        e.bufm().set_path("first".into());
        e.run_ex("$tabnew");
        e.bufm().set_path("last".into());
        e.run_ex("tabnext 3");
        e.run_ex("+tabnew");
        e.bufm().set_path("plus".into());
        assert_eq!((e.tab + 1, names(&e)), (5, "first a.txt before b plus c d last".into()));
        // Closing goes to the tab page that followed, or to the new last.
        e.run_ex("tabnext 3");
        e.run_ex("tabclose");
        assert_eq!((e.tab + 1, names(&e)), (3, "first a.txt b plus c d last".into()));
        e.run_ex("tablast");
        e.run_ex("tabclose");
        assert_eq!((e.tab + 1, names(&e)), (6, "first a.txt b plus c d".into()));
        e.run_ex("tabfirst");
        e.run_ex("tabc");
        assert_eq!((e.tab + 1, names(&e)), (1, "a.txt b plus c d".into()));
        // `gt` with and without a count, `gT` wrapping around.
        for (keys, at) in [("3gt", 3), ("gt", 4), ("2gT", 2), ("gT", 1), ("gT", 5), ("gt", 1), ("99gt", 1)] {
            e.feed_str(keys);
            assert_eq!(e.tab + 1, at, "{keys}");
        }
        e.run_ex("tabnext 2");
        for (cmd, at, order) in [("tabmove", 5, "a.txt plus c d b"), ("tabmove 0", 1, "b a.txt plus c d"), ("tabm 2", 2, "a.txt b plus c d"), ("tabmove -1", 1, "b a.txt plus c d")] {
            e.run_ex(cmd);
            assert_eq!((e.tab + 1, names(&e)), (at, order.into()), "{cmd}");
        }
        e.run_ex("tabonly");
        assert_eq!(tabs(&e), (1, vec!["b".into()]));
        assert_eq!(e.exec_ex("tabclose").unwrap_err(), "E784: Cannot close last tab page");
        assert_eq!(e.exec_ex("9tabnew").unwrap_err(), "E16: Invalid range");
        assert_eq!(e.bufs.len(), 8); // the buffers of closed tab pages stay
    }

    #[test]
    fn windows_belong_to_their_tab_page() {
        let mut e = ed();
        // A tab page keeps its windows and cursors while another is shown.
        e.feed_str("jl:vsplit<CR>G");
        e.run_ex("tabnew");
        assert_eq!((e.wins.len(), e.tabline_rows(), e.layout_size()), (1, 1, (40, 8)));
        e.feed_str("ix<Esc>");
        assert_eq!(e.tab_label(0), "2 a.txt");
        e.feed_str("gT");
        assert_eq!((e.wins.len(), e.buf().cursor.line, e.buf().text.to_string()), (2, 2, "one\ntwo\nthree".into()));
        e.feed_str("<C-w>w");
        assert_eq!(e.buf().cursor, crate::buffer::Pos::new(1, 1));
        // An edit moves the cursors of the same buffer in other tab pages.
        e.run_ex("tab split");
        assert_eq!((e.tab + 1, e.tabs.len(), e.wins.len()), (2, 3, 1));
        e.feed_str("ggdd");
        e.feed_str("gT");
        assert_eq!(e.buf().cursor.line, 0);
        assert_eq!(e.tab_label(0), "2+ a.txt");
        // `CTRL-W T` moves the window out; `:q` on the last window of a tab
        // page closes the tab page, and the editor only at the very end.
        e.feed_str("<C-w>T");
        assert_eq!((e.tab + 1, e.tabs.len(), e.wins.len(), e.tabs[0].wins.len()), (2, 4, 1, 1));
        e.feed_str("<C-w>T");
        assert!(e.msg.as_ref().is_some_and(|m| m.1));
        e.run_ex("q");
        e.run_ex("q");
        assert_eq!((e.tab + 1, e.tabs.len(), e.quit), (2, 2, false));
        e.run_ex("tabonly");
        assert_eq!((e.tabline_rows(), e.layout_size()), (0, (40, 9)));
        e.run_ex("q!");
        assert!(e.quit);
    }

    #[test]
    fn short_names() {
        assert_eq!(shorten("src/deep/c.md"), "s/d/c.md");
        assert_eq!(shorten("a.txt"), "a.txt");
        assert_eq!(shorten("/home/me/.config/kiri/kirirc"), "/h/m/.c/k/kirirc");
        assert_eq!(shorten("[No Name]"), "[No Name]");
    }
}
