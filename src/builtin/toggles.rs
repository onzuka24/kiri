//! The switches (#43): what can be turned on and off, in one table.
//! `<Plug>(kiri-toggles)` (`:Toggles`) lists them in a popup with their
//! state, `<CR>` turns the chosen one over and the popup stays open; the
//! RPC's `toggles` lists them and `toggle` turns one; a subscriber hears
//! `toggled` when one turns, by a key, a command or another connection
//! (`server::Hub::notify`).
//!
//! A row is an option of `:set` or a state a command brings and takes away
//! (`:Fog`); each says how its state is read and which command turns it,
//! so turning one from here does what typing the command does. Nothing of
//! this runs until it is asked for, but `Hub::notify` reading the states
//! after each batch of events (a few booleans, and the notices' counts).
//!
//! Beside the switches, the notices: what is waiting for the person (the
//! unsaved buffers, the files changed outside and not read again), each a
//! count and a command that shows them (`:BrainFog`, #40). The popup lists
//! the ones with a count first; the RPC gives them all.

use serde_json::{json, Value};

use crate::editor::Editor;
use crate::popup::{Owner, Popup};

/// What turns a switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A boolean option: `:set inv{name}`.
    Option,
    /// A command that turns it over.
    Command(&'static str),
}

pub struct Row {
    /// The name the RPC and the list use: the option's full name, or a
    /// word of its own for a command.
    pub name: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub on: fn(&Editor) -> bool,
}

macro_rules! opt {
    ($name:ident, $label:expr) => {
        Row { name: stringify!($name), label: $label, kind: Kind::Option, on: |e| e.set.$name }
    };
}

/// The switches, in the order listed. A feature left out of the build
/// takes its rows with it (its options are still taken by `:set`, but do
/// nothing).
pub const ROWS: &[Row] = &[
    #[cfg(feature = "fogofwar")]
    Row { name: "fog", label: "fog around the cursor", kind: Kind::Command("Fog"), on: |e| e.fogs.focus.is_some() },
    #[cfg(feature = "fogofwar")]
    Row { name: "fog-of-war", label: "fog over the lines not seen", kind: Kind::Command("FogOfWar"), on: |e| e.fogs.war },
    opt!(deepfog, "deep fog: one diff at the end"),
    #[cfg(feature = "preview")]
    Row { name: "preview", label: "Markdown preview of this window", kind: Kind::Command("Preview"), on: crate::builtin::preview::here },
    #[cfg(feature = "claude")]
    Row { name: "claudecode", label: "Claude Code can connect (/ide, :Claude)", kind: Kind::Command("ClaudeCode"), on: |e| crate::builtin::claude::port(e).is_some() },
    opt!(number, "line numbers"),
    opt!(relativenumber, "relative line numbers"),
    opt!(cursorline, "cursor line coloured"),
    opt!(list, "tabs and trailing blanks shown"),
    opt!(wrap, "long lines wrapped"),
    opt!(hlsearch, "search matches coloured"),
    opt!(ignorecase, "searches ignore case"),
    opt!(syntax, "syntax colours"),
    opt!(termguicolors, "24-bit colours"),
    opt!(ideographicspace, "full-width spaces shown"),
    opt!(showmarks, "marks beside the line numbers"),
    opt!(showagents, "agents on the status line"),
    opt!(autoread, "changed files read again"),
    #[cfg(feature = "gaslight")]
    opt!(gaslight, "files changed outside noticed"),
    #[cfg(feature = "brainfog")]
    opt!(brainfog, "files open where left"),
    #[cfg(feature = "quickfix")]
    opt!(lint, "'makeprg' run after each write"),
    #[cfg(feature = "lsp")]
    opt!(lsp, "language servers ('lspservers')"),
    #[cfg(feature = "ime")]
    opt!(imeauto, "input source back to ABC"),
    #[cfg(feature = "explorer")]
    opt!(explorerdotfiles, "dot files in listings"),
    opt!(humor, "playful messages"),
];

/// Something waiting for the person, counted.
pub struct Notice {
    /// Not a switch's name: the two share the `changed` of `toggled`.
    pub name: &'static str,
    pub label: &'static str,
    /// How many there are; cheap, as `Hub::notify` asks after each batch
    /// of events (no disk).
    pub count: fn(&Editor) -> usize,
    /// The Ex command that shows them.
    pub command: &'static str,
}

/// What shows the notices: the listing of `:BrainFog` has both, or else
/// `:ls` and `:Gaslight` (the current buffer's).
const SHOW: [&str; 2] = if cfg!(feature = "brainfog") { ["BrainFog", "BrainFog"] } else { ["ls", "Gaslight"] };

/// The notices, in the order listed.
pub const NOTICES: &[Notice] = &[
    // As `:BrainFog` counts them: buffers of files and new ones, not the
    // listings and views kiri makes.
    Notice { name: "unsaved", label: "buffers with changes not written", count: |e| e.bufs.iter().filter(|b| b.scratch_name.is_none() && b.modified()).count(), command: SHOW[0] },
    #[cfg(feature = "gaslight")]
    Notice { name: "outside", label: "files changed outside, not read again", count: |e| e.bufs.iter().filter(|b| crate::builtin::gaslight::noticed(b)).count(), command: SHOW[1] },
];

fn row(name: &str) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.name == name)
}

/// The switches and the notices as they are, to tell when they change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct States {
    /// A bit for each switch, in the order of `ROWS`.
    on: u64,
    /// Each notice's count, in the order of `NOTICES`.
    counts: [usize; NOTICES.len()],
}

pub fn states(ed: &Editor) -> States {
    States {
        on: ROWS.iter().enumerate().fold(0, |acc, (i, r)| acc | (u64::from((r.on)(ed)) << i)),
        counts: std::array::from_fn(|i| (NOTICES[i].count)(ed)),
    }
}

/// The notices and their counts, as the RPC gives them.
pub fn notices(ed: &Editor) -> Value {
    Value::Array(NOTICES.iter().map(|n| json!({"name": n.name, "label": n.label, "count": (n.count)(ed), "command": n.command})).collect())
}

/// The switches and their state, as the RPC gives them.
pub fn list(ed: &Editor) -> Value {
    let rows: Vec<Value> = ROWS
        .iter()
        .map(|r| {
            let (kind, command) = match r.kind {
                Kind::Option => ("option", format!("set {}!", r.name)),
                Kind::Command(c) => ("command", c.to_string()),
            };
            json!({"name": r.name, "label": r.label, "kind": kind, "command": command, "on": (r.on)(ed)})
        })
        .collect();
    Value::Array(rows)
}

/// The `toggled` notification: the switches and notices that differ
/// between `before` and `now` (from `states`), and all of them as they are
/// now.
pub fn toggled(ed: &Editor, before: States, now: States) -> String {
    let rows = ROWS.iter().enumerate().filter(|(i, _)| (before.on ^ now.on) >> i & 1 == 1).map(|(_, r)| r.name);
    let counts = NOTICES.iter().enumerate().filter(|(i, _)| before.counts[*i] != now.counts[*i]).map(|(_, n)| n.name);
    let changed: Vec<&str> = rows.chain(counts).collect();
    json!({"method": "toggled", "params": {"changed": changed, "toggles": list(ed), "notices": notices(ed)}}).to_string()
}

/// Turn switch `name` on or off (`Some`), or over (`None`). Its state
/// after, or an error: no such switch, or the command failed.
pub fn toggle(ed: &mut Editor, name: &str, on: Option<bool>) -> Result<bool, String> {
    let r = row(name).ok_or_else(|| format!("no such switch: {name}"))?;
    if on != Some((r.on)(ed)) {
        match r.kind {
            Kind::Option => ed.exec_ex(&format!("set inv{}", r.name))?,
            Kind::Command(c) => ed.exec_ex(c)?,
        }
    }
    Ok((r.on)(ed))
}

/// The RPC: `toggles` lists the switches, `toggle` turns one.
pub fn rpc(ed: &mut Editor, method: &str, p: &Value) -> Result<Value, (i64, String)> {
    if method == "toggles" {
        return Ok(json!({"toggles": list(ed), "notices": notices(ed)}));
    }
    let name = p.get("name").and_then(Value::as_str).ok_or((400, "missing param: name".to_string()))?;
    let on = match p.get("on") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or((400, "on: true, false, or none to turn it over".to_string()))?),
    };
    if row(name).is_none() {
        return Err((404, format!("no such switch: {name}")));
    }
    let on = toggle(ed, name, on).map_err(|e| (400, e))?;
    Ok(json!({"name": name, "on": on}))
}

/// The popup's lines: the notices with a count (`!`, the name, what and
/// how many), then the switches (a check mark, the name, what it is). The
/// name is the second word, which is how `take` knows the line.
fn items(ed: &Editor) -> Vec<String> {
    let w = ROWS.iter().map(|r| r.name).chain(NOTICES.iter().map(|n| n.name)).map(str::len).max().unwrap_or(0);
    let notices = NOTICES.iter().filter_map(|n| match (n.count)(ed) {
        0 => None,
        c => Some(format!("! {:<w$}  {}: {c}", n.name, n.label)),
    });
    notices.chain(ROWS.iter().map(|r| format!("{} {:<w$}  {}", if (r.on)(ed) { "✓" } else { " " }, r.name, r.label))).collect()
}

/// `:Toggles` and `<Plug>(kiri-toggles)`.
pub fn open(ed: &mut Editor) {
    let p = popup(ed);
    ed.open_popup(p);
}

fn popup(ed: &Editor) -> Popup {
    let mut p = Popup::new("Toggles", Owner::Toggles, items(ed));
    // Cut at the end: the mark and the name first.
    p.tail = false;
    p
}

/// `<CR>` on item `i` of the popup `p` (closed by now): a notice runs its
/// command, and the popup stays closed; a switch turns over, and the popup
/// opens again as it was, with the new marks.
pub fn take(ed: &mut Editor, p: Popup, i: usize) {
    // The mark is one character, a blank when off.
    let name = p.items[i].split_once(' ').and_then(|(_, s)| s.split_whitespace().next()).unwrap_or_default();
    if let Some(n) = NOTICES.iter().find(|n| n.name == name) {
        if let Err(e) = ed.exec_ex(n.command) {
            ed.error(e);
        }
        return;
    }
    if let Err(e) = toggle(ed, name, None) {
        ed.error(e);
    }
    let mut again = popup(ed);
    again.query = p.query;
    again.narrow();
    again.sel = p.sel.min(again.shown.len().saturating_sub(1));
    ed.open_popup(again);
}

/// `:Toggles`.
pub fn ex(ed: &mut Editor, name: &str, arg: &str) -> Option<Result<(), String>> {
    (name == "Toggles").then(|| {
        if !arg.is_empty() {
            return Err("Toggles: takes no argument".into());
        }
        open(ed);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::handle_line;

    fn call(ed: &mut Editor, method: &str, params: Value) -> Value {
        serde_json::from_str(&handle_line(ed, &json!({"id": 1, "method": method, "params": params}).to_string()).unwrap()).unwrap()
    }

    #[test]
    fn rows_fit_in_the_bits_and_have_one_name_each() {
        assert!(ROWS.len() <= 64);
        for (i, n) in NOTICES.iter().enumerate() {
            assert!(NOTICES[..i].iter().all(|o| o.name != n.name) && row(n.name).is_none(), "{}", n.name);
        }
        for (i, r) in ROWS.iter().enumerate() {
            assert!(ROWS[..i].iter().all(|o| o.name != r.name), "{}", r.name);
            if r.kind == Kind::Option {
                // An option of `:set`, and a boolean one.
                let mut s = crate::settings::Settings::default();
                assert!(crate::settings::Options::opt_is_bool(&mut s, r.name), "{}", r.name);
            }
        }
    }

    #[test]
    fn rpc_lists_and_turns() {
        let mut e = Editor::new();
        let r = call(&mut e, "toggles", json!({}));
        let rows = r["result"]["toggles"].as_array().unwrap();
        let num = rows.iter().find(|r| r["name"] == "number").unwrap();
        assert_eq!((num["on"].as_bool(), num["kind"].as_str()), (Some(true), Some("option")));
        let before = states(&e);
        // Over, then on twice (the second changes nothing), then off.
        assert_eq!(call(&mut e, "toggle", json!({"name": "number"}))["result"]["on"], false);
        assert!(!e.set.number);
        assert_ne!(states(&e), before);
        assert_eq!(call(&mut e, "toggle", json!({"name": "number", "on": true}))["result"]["on"], true);
        assert_eq!(call(&mut e, "toggle", json!({"name": "number", "on": true}))["result"]["on"], true);
        assert!(e.set.number);
        assert_eq!(states(&e), before);
        assert_eq!(call(&mut e, "toggle", json!({"name": "nosuch"}))["error"]["code"], 404);
        assert_eq!(call(&mut e, "toggle", json!({"name": "number", "on": "yes"}))["error"]["code"], 400);
        assert_eq!(call(&mut e, "toggle", json!({}))["error"]["code"], 400);
    }

    #[test]
    fn deep_fog_turns_as_set_does() {
        let mut e = Editor::new();
        toggle(&mut e, "deepfog", Some(true)).unwrap();
        assert!(e.set.deepfog);
        // `:set deepfog` remembers the buffers (`fog_enter`).
        assert!(e.buf().fog_base.is_some());
        toggle(&mut e, "deepfog", None).unwrap();
        assert!(!e.set.deepfog && e.buf().fog_base.is_none());
    }

    #[cfg(feature = "fogofwar")]
    #[test]
    fn commands_turn_too() {
        let mut e = Editor::new();
        assert_eq!(toggle(&mut e, "fog", None), Ok(true));
        assert!(e.fogs.focus.is_some());
        assert_eq!(toggle(&mut e, "fog", Some(true)), Ok(true));
        assert_eq!(toggle(&mut e, "fog", Some(false)), Ok(false));
        assert_eq!(toggle(&mut e, "fog-of-war", None), Ok(true));
        e.feed_str(":FogOfWar<CR>");
        assert_eq!(list(&e).as_array().unwrap().iter().find(|r| r["name"] == "fog-of-war").unwrap()["on"], false);
    }

    #[cfg(feature = "preview")]
    #[test]
    fn preview_of_this_window() {
        let mut e = Editor::new();
        e.resize(80, 20);
        assert_eq!(toggle(&mut e, "preview", Some(true)), Ok(true));
        assert_eq!(e.wins.len(), 2);
        // In the preview's window it is on too, and turns off from there.
        e.feed_str("<C-w>l");
        assert!(crate::builtin::preview::here(&e));
        assert_eq!(toggle(&mut e, "preview", None), Ok(false));
        assert_eq!(e.wins.len(), 1);
    }

    #[test]
    fn notification_names_what_turned() {
        let mut e = Editor::new();
        let before = states(&e);
        e.feed_str(":set nonu list<CR>");
        let n: Value = serde_json::from_str(&toggled(&e, before, states(&e))).unwrap();
        assert_eq!(n["method"], "toggled");
        assert_eq!(n["params"]["changed"], json!(["number", "list"]));
        assert!(n["params"]["toggles"].as_array().unwrap().len() == ROWS.len());
        assert!(n["params"]["notices"].as_array().unwrap().len() == NOTICES.len());
    }

    /// The unsaved buffers: counted (not kiri's own views), named in
    /// `toggled` when the count moves, first in the popup while there are
    /// any, and `<CR>` there shows them.
    #[test]
    fn unsaved_notice() {
        let mut e = Editor::new();
        e.resize(60, 20);
        let count = |e: &Editor, name: &str| notices(e).as_array().unwrap().iter().find(|n| n["name"] == name).unwrap()["count"].clone();
        assert_eq!(count(&e, "unsaved"), 0);
        let before = states(&e);
        e.feed_str("ione<Esc>");
        assert_eq!(count(&e, "unsaved"), 1);
        let n: Value = serde_json::from_str(&toggled(&e, before, states(&e))).unwrap();
        assert_eq!(n["params"]["changed"], json!(["unsaved"]));
        // A typed line goes on changing nothing.
        let before = states(&e);
        e.feed_str("atwo<Esc>");
        assert_eq!(states(&e), before);
        let r = call(&mut e, "toggles", json!({}));
        assert_eq!(r["result"]["notices"][0]["command"], SHOW[0]);
        e.feed_str(":Toggles<CR>");
        let p = e.popup.as_ref().unwrap();
        assert!(p.items[0].starts_with("! unsaved ") && p.items[0].ends_with("  buffers with changes not written: 1"), "{:?}", p.items);
        // Switches are still known by their name, off or on.
        e.feed_str("relativenu<CR>");
        assert!(e.set.relativenumber);
        e.feed_str("<Esc>:Toggles<CR><CR>");
        assert!(e.popup.is_none());
        #[cfg(feature = "brainfog")]
        assert!(e.bufs.iter().any(|b| b.scratch_name.as_deref() == Some("[brain fog]")));
        // Not counted: the listing that showed them.
        assert_eq!(count(&e, "unsaved"), 1);
    }

    /// A file changed outside counts once kiri has noticed it (a check),
    /// until it is read again.
    #[cfg(feature = "gaslight")]
    #[test]
    fn outside_notice() {
        let d = std::env::temp_dir().join(format!("kiri-toggles-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.txt");
        std::fs::write(&p, "one\n").unwrap();
        let mut e = Editor::new();
        e.open(&p).unwrap();
        let count = |e: &Editor| states(e).counts[NOTICES.iter().position(|n| n.name == "outside").unwrap()];
        e.feed_str(":set noautoread<CR>");
        std::fs::write(&p, "two lines\nnow\n").unwrap();
        // Not until a check looks: the count reads no disk.
        assert_eq!(count(&e), 0);
        e.feed_str(":checktime<CR>");
        assert_eq!(count(&e), 1);
        e.feed_str(":e!<CR>");
        assert_eq!(count(&e), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn popup_turns_and_stays() {
        let mut e = Editor::new();
        e.resize(60, 20);
        e.feed_str(":Toggles<CR>");
        let p = e.popup.as_ref().unwrap();
        assert!(p.items.iter().any(|i| i.starts_with("✓ number ")), "{:?}", p.items);
        e.feed_str("relativenu<CR>");
        assert!(e.set.relativenumber);
        // Still open, narrowed as it was, the mark on.
        let p = e.popup.as_ref().unwrap();
        assert_eq!(p.query, "relativenu");
        assert!(p.items[p.chosen().unwrap()].starts_with("✓ relativenumber "));
        e.feed_str("<CR>");
        assert!(!e.set.relativenumber);
        e.feed_str("<Esc>");
        assert!(e.popup.is_none());
        assert!(e.exec_ex("Toggles x").is_err());
    }
}
