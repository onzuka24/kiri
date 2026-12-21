//! Popups (#33): a box drawn over the windows, with a list to narrow down
//! by typing. While one is open it takes the typed keys: letters narrow
//! the list, `CTRL-N` / `CTRL-P` (and the arrows) choose, `<CR>` takes the
//! chosen item, `<Esc>` closes. Who opened it (`Owner`) decides what
//! taking an item does. Nothing of this costs anything while no popup is
//! open.

use crate::editor::{Editor, Want};
use crate::key::Key;

/// Who opened the popup, and so what `<CR>` on an item does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Only shows its lines: `<CR>` closes it.
    Info,
    /// The files under a directory (`builtin::finder`, #33).
    #[cfg(feature = "finder")]
    Files(std::path::PathBuf),
    /// The buffers, by `Buffer::id` in the order of the items.
    #[cfg(feature = "finder")]
    Buffers(Vec<usize>),
    /// Topics of the help, in its index (`builtin::help`, #94).
    #[cfg(feature = "help")]
    Help(Vec<usize>),
    /// The switches (`builtin::toggles`, #43), in the order of its table.
    #[cfg(feature = "toggles")]
    Toggles,
    /// The AI agents to start (`builtin::grid`, #245): the command of each
    /// item.
    #[cfg(feature = "ghostty")]
    Agents(Vec<String>),
    /// The cell of the Ghostty grid to start the command in: the label of
    /// each item.
    #[cfg(feature = "ghostty")]
    AgentCell(String, Vec<String>),
    /// A language server's hover (`builtin::lsp`, #143): any key but those
    /// that move in it closes it, and does what it does.
    #[cfg(feature = "lsp")]
    Hover,
    /// Code actions, from the server with this key.
    #[cfg(feature = "lsp")]
    LspActions(usize, Vec<serde_json::Value>),
    /// The symbols of a buffer (`Buffer::id`), where each starts.
    #[cfg(feature = "lsp")]
    LspSymbols(usize, crate::builtin::lsp::Enc, Vec<(usize, usize)>),
}

#[derive(Clone, Debug)]
pub struct Popup {
    pub title: String,
    pub owner: Owner,
    /// Every item, as shown.
    pub items: Vec<String>,
    /// What has been typed to narrow the list down.
    pub query: String,
    /// The items that match the query, best first (indices into `items`).
    pub shown: Vec<usize>,
    /// The chosen one, in `shown`.
    pub sel: usize,
    /// More items are still coming (a list made on another thread).
    pub loading: bool,
    /// An item too long for the box keeps its end (a path its file name);
    /// false, its start.
    pub tail: bool,
}

impl Popup {
    pub fn new(title: &str, owner: Owner, items: Vec<String>) -> Popup {
        let mut p = Popup { title: title.into(), owner, items, query: String::new(), shown: Vec::new(), sel: 0, loading: false, tail: true };
        p.narrow();
        p
    }

    /// Items came (from a thread making the list): they join the list,
    /// narrowed by what is typed, and the choice stays on the same item.
    pub fn add(&mut self, more: Vec<String>) {
        let chosen = self.shown.get(self.sel).copied();
        self.items.extend(more);
        self.narrow();
        if let Some(i) = chosen.and_then(|c| self.shown.iter().position(|&s| s == c)) {
            self.sel = i;
        }
    }

    /// The items that match the query, best first; the choice goes to the
    /// first.
    pub(crate) fn narrow(&mut self) {
        if self.query.is_empty() {
            self.shown = (0..self.items.len()).collect();
        } else {
            let mut scored: Vec<(i64, usize)> = self.items.iter().enumerate().filter_map(|(i, t)| fuzzy(&self.query, t).map(|s| (s, i))).collect();
            // Best score first; then shorter, then as listed.
            scored.sort_by_key(|&(s, i)| (std::cmp::Reverse(s), self.items[i].len(), i));
            self.shown = scored.into_iter().map(|(_, i)| i).collect();
        }
        self.sel = 0;
    }

    /// The chosen item's index in `items`.
    pub fn chosen(&self) -> Option<usize> {
        self.shown.get(self.sel).copied()
    }

}

/// How well `query` matches `text`, or None: its characters must come in
/// `text` in order (case does not matter unless the query has a capital,
/// as 'smartcase'). Runs of characters that follow each other count most
/// (each run three times its length squared), and a run that starts a word
/// (after `/`, `_`, `-`, `.`, a blank, or at the start) one more. Each place the
/// first character occurs is tried as the start, and the best kept.
pub fn fuzzy(query: &str, text: &str) -> Option<i64> {
    let fold = !query.chars().any(char::is_uppercase);
    let norm = |c: char| if fold { c.to_lowercase().next().unwrap_or(c) } else { c };
    let q: Vec<char> = query.chars().map(norm).collect();
    let raw: Vec<char> = text.chars().collect();
    let t: Vec<char> = raw.iter().map(|&c| norm(c)).collect();
    let boundary = |i: usize| i == 0 || matches!(raw[i - 1], '/' | '_' | '-' | '.' | ' ');
    let Some(&first) = q.first() else { return Some(0) };
    let mut best = None;
    for start in (0..t.len()).filter(|&i| t[i] == first) {
        let mut pos = vec![start];
        let mut j = start + 1;
        for &c in &q[1..] {
            while j < t.len() && t[j] != c {
                j += 1;
            }
            if j == t.len() {
                break;
            }
            pos.push(j);
            j += 1;
        }
        if pos.len() < q.len() {
            break; // a later start finds even less
        }
        let mut score = 0i64;
        let mut k = 0;
        while k < pos.len() {
            let s = k;
            while k + 1 < pos.len() && pos[k + 1] == pos[k] + 1 {
                k += 1;
            }
            let run = (k - s + 1) as i64;
            score += 3 * run * run + i64::from(boundary(pos[s]));
            k += 1;
        }
        best = best.max(Some(score));
    }
    best
}

impl Editor {
    /// Take what work on other threads has finished: the screen's loop
    /// calls it when `Editor::waker` woke it.
    pub fn take_background(&mut self) {
        #[cfg(feature = "quickfix")]
        self.lint_take();
        #[cfg(feature = "finder")]
        self.finder_take();
        #[cfg(feature = "diagram")]
        self.diagram_take();
        #[cfg(feature = "hub")]
        crate::builtin::hub::take(self);
        #[cfg(feature = "ghostty")]
        crate::builtin::ghostty::take(self);
        #[cfg(feature = "claude")]
        crate::builtin::claude::take(self);
        #[cfg(feature = "lsp")]
        crate::builtin::lsp::take(self);
    }

    /// Open `p` over the windows.
    pub fn open_popup(&mut self, p: Popup) {
        self.popup = Some(p);
    }

    /// A typed key while a popup is open.
    pub(crate) fn popup_key(&mut self, key: Key) {
        #[cfg(feature = "finder")]
        self.finder_take();
        let Some(p) = self.popup.as_mut() else { return };
        #[cfg(feature = "lsp")]
        if p.owner == Owner::Hover && !matches!(key, Key::Ctrl('n' | 'p') | Key::Down | Key::Up | Key::Tab) {
            self.popup = None;
            if !matches!(key, Key::Esc | Key::Enter | Key::Ctrl('c')) {
                self.handle_key(key);
            }
            return;
        }
        match key {
            Key::Esc | Key::Ctrl('c') => self.popup = None,
            Key::Enter | Key::Ctrl('m') | Key::Ctrl('j') => {
                let Some(p) = self.popup.take() else { return };
                let Some(i) = p.chosen() else { return };
                self.popup_take(p, i);
                // What was chosen may show another buffer in the window, or
                // move the cursor: the end of a command, as `exec_key` does
                // (#184: `:Buffers` showed a buffer at the cursor and `top`
                // it had in a wider window, the cursor wrapped out of view).
                // The column to keep is the buffer's own.
                self.want = Want::Keep;
                self.finish_key();
            }
            Key::Ctrl('n') | Key::Down | Key::Tab => {
                if p.sel + 1 < p.shown.len() {
                    p.sel += 1;
                }
            }
            Key::Ctrl('p') | Key::Up => p.sel = p.sel.saturating_sub(1),
            Key::Backspace | Key::Ctrl('h') => {
                if p.query.pop().is_some() {
                    p.narrow();
                }
            }
            Key::Ctrl('u') => {
                p.query.clear();
                p.narrow();
            }
            Key::Char(c) => {
                p.query.push(c);
                p.narrow();
            }
            _ => self.beeped = true,
        }
    }

    /// `<CR>` on item `i` of popup `p` (closed by now).
    fn popup_take(&mut self, p: Popup, i: usize) {
        #[cfg(feature = "toggles")]
        if p.owner == Owner::Toggles {
            return crate::builtin::toggles::take(self, p, i);
        }
        match p.owner {
            Owner::Info => {}
            #[cfg(feature = "finder")]
            Owner::Files(root) => self.finder_open_file(&root, &p.items[i]),
            #[cfg(feature = "finder")]
            Owner::Buffers(ids) => self.finder_open_buffer(ids[i]),
            #[cfg(feature = "help")]
            Owner::Help(topics) => {
                if let Err(e) = crate::builtin::help::open_topic(self, topics[i]) {
                    self.error(e);
                }
            }
            #[cfg(feature = "toggles")]
            Owner::Toggles => {}
            #[cfg(feature = "ghostty")]
            Owner::Agents(cmds) => crate::builtin::grid::picked(self, cmds[i].clone()),
            #[cfg(feature = "ghostty")]
            Owner::AgentCell(cmd, cells) => self.enter_cmdline(crate::editor::CmdKind::Ex, format!("Agent {} {cmd}", cells[i])),
            #[cfg(feature = "lsp")]
            o @ (Owner::Hover | Owner::LspActions(..) | Owner::LspSymbols(..)) => return crate::builtin::lsp::chosen(self, o, i),
        }
        let _ = (p.items, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_order() {
        assert_eq!(fuzzy("xyz", "abc"), None);
        assert_eq!(fuzzy("bca", "abc"), None);
        // Runs count most: "edit" in a row beats the letters spread out.
        let files = ["src/editor.rs", "src/ex.rs", "examples/do_it.rs", "README.md"];
        let mut s: Vec<(i64, &str)> = files.iter().filter_map(|f| fuzzy("edit", f).map(|x| (x, *f))).collect();
        s.sort_by_key(|&(x, f)| (std::cmp::Reverse(x), f.len()));
        assert_eq!(s.iter().map(|x| x.1).collect::<Vec<_>>(), vec!["src/editor.rs", "examples/do_it.rs"]);
        // Case: none of it unless the query has a capital.
        assert!(fuzzy("readme", "README.md").is_some());
        assert!(fuzzy("Readme", "README.md").is_none());
        // The best start is found: "ap" in a row in "apple".
        assert!(fuzzy("main", "src/main.rs").unwrap() > fuzzy("main", "m/a/i/n.rs").unwrap());
        assert!(fuzzy("ap", "apple").unwrap() > fuzzy("ap", "a/b/pa").unwrap());
    }

    #[test]
    fn keys() {
        let mut e = Editor::new();
        e.open_popup(Popup::new("Pick", Owner::Info, ["apple", "banana", "cherry", "grape"].map(String::from).to_vec()));
        e.feed_str("<C-n><C-n>");
        assert_eq!(e.popup.as_ref().unwrap().chosen(), Some(2));
        e.feed_str("ap");
        let p = e.popup.as_ref().unwrap();
        assert_eq!((p.shown.clone(), p.sel), (vec![0, 3], 0));
        e.feed_str("<BS><BS>zz");
        assert!(e.popup.as_ref().unwrap().shown.is_empty());
        e.feed_str("<Esc>");
        assert!(e.popup.is_none());
        // While it is open, keys do not reach the buffer.
        e.open_popup(Popup::new("Pick", Owner::Info, vec!["x".into()]));
        e.feed_str("dd<CR>");
        assert!(e.popup.is_none());
        assert_eq!(e.buf().line_count(), 1);
    }
}
