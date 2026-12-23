//! Panels in a Ghostty grid (#103): one key opens every cell of
//! 'ghosttygrid' at once in kiri's Ghostty window. The agents' cells (`c`,
//! running the commands of 'gridagents', #166) and the lookout's (`l`, #102) are a split for the program and, below it, a
//! split for its input line, which runs a small kiri of its own (`kiri
//! --input-for <split id>`: the input line of #91 as its one window). The
//! status cell (`s`) runs `kiri --status`; `k` is the editing kiri.
//!
//! The editing kiri (`--listen`) keeps the table of the cells; the
//! input-line kiris ask it, through its socket (the `grid` RPC), where
//! `<C-w>h/j/k/l` goes from the edge of their window, and it moves Ghostty's
//! focus. The focus only goes to kiris (the input lines and the editing
//! area), never to a program's split, and passes over the status cell.
//!
//! The scripts are made by plain functions (`open_script`, `focus_script`,
//! `close_script`) that the tests check; they go to Ghostty through the
//! thread of `builtin::ghostty`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::builtin::ghostty::{self, Act, Job};
use crate::builtin::inputline::{self, Owner};
use crate::editor::Editor;

/// 'ghosttygrid' when it is not set.
pub const DEFAULT: &str = "cccc/kksl";

/// Read 'gridagents' (#166): the command typed in each agent's cell in
/// turn, the last again for the cells after it, split by `,`.
pub fn agents(spec: &str) -> Result<Vec<String>, String> {
    let v: Vec<String> = spec.split(',').map(|s| s.trim().to_string()).collect();
    if v.iter().any(String::is_empty) {
        return Err("a command is empty".into());
    }
    Ok(v)
}

/// The kind of agent a command starts, told to it as `KIRI_AGENT` (#167):
/// the file name of its program, when that is a plain name.
pub fn agent_name(cmd: &str) -> Option<&str> {
    let n = cmd.split_whitespace().next()?.rsplit('/').next()?;
    (!n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))).then_some(n)
}

/// What makes Claude Code draw as before its fullscreen renderer (#224):
/// in the terminal's history, where the input line's scrolling (#114) and
/// `:GhosttyLog` look, not on the alternate screen.
pub const CLAUDE_CLASSIC: &str = "CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1";

/// What is typed in a shell to start the agent `cmd`: told its cell, if it
/// has one, and its kind; Claude Code also with `CLAUDE_CLASSIC`. A command
/// that sets variables of its own (`CLAUDE_CODE_NO_FLICKER=1 claude`) is
/// typed as it is.
pub fn agent_line(cmd: &str, cell: Option<&str>) -> String {
    let cell = cell.map(|c| format!("KIRI_CELL={c} ")).unwrap_or_default();
    let kind = match agent_name(cmd) {
        Some("claude") => format!("KIRI_AGENT=claude {CLAUDE_CLASSIC} "),
        Some(n) => format!("KIRI_AGENT={n} "),
        None => String::new(),
    };
    format!("{cell}{kind}{cmd}")
}

/// The conversation an agent's cell had last, as its hook told (#104): to
/// go on with when the grid is made again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resume {
    /// The kind of agent (`claude`, `agy`, ...).
    pub agent: String,
    pub session: String,
    /// Claude Code's file of the conversation (`transcript_path`), as the
    /// hook told. None: not told (a hook from before), tried all the same.
    pub transcript: Option<String>,
}

/// `cmd` going on with the conversation `r`, when it can: Claude Code's
/// `--resume`, for a command that starts Claude Code (after variables of
/// its own too) where Claude Code was and whose file of the conversation
/// is there. None for other kinds of agents, and for a conversation Claude
/// Code has not kept (one never given a prompt has no file; old ones are
/// cleaned up): `claude --resume` would only fail, at each grid again.
pub fn resumed(cmd: &str, r: &Resume) -> Option<String> {
    let program = cmd.split_whitespace().find(|w| !w.contains('='))?.rsplit('/').next()?;
    let kept = r.transcript.as_deref().is_none_or(|p| Path::new(p).exists());
    (program == "claude" && r.agent == "claude" && kept).then(|| format!("{cmd} --resume {}", sh_quote(&r.session)))
}

/// A conversation kept back (#245): its agent was stopped to put another
/// in its cell. Chosen in `:Agents`, it goes on (`resumed`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Back {
    pub resume: Resume,
    /// The command its agent was started with.
    pub cmd: String,
    /// The cell it was in.
    pub cell: String,
    /// When it was put back (seconds since the epoch).
    pub at: u64,
}

/// At most this many conversations are kept back; the oldest go.
const BACK: usize = 20;

/// Where the agents' conversations are recorded: `.kiri/grid.json` of the
/// directory kiri is in (beside the logs of #113). None in the unit tests,
/// which run in the repository.
fn default_record() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(std::env::current_dir().ok()?.join(".kiri").join("grid.json"))
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok())
}

fn text(c: &Value, k: &str) -> Option<String> {
    c.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

/// The record of the agents' conversations, by cell; empty when there is
/// none or it cannot be read.
pub fn read_record(path: &Path) -> BTreeMap<String, Resume> {
    let Some(v) = read_json(path) else { return BTreeMap::new() };
    let Some(cells) = v.get("cells").and_then(Value::as_object) else { return BTreeMap::new() };
    cells.iter().filter_map(|(k, c)| Some((k.clone(), resume_of(c)?))).collect()
}

fn resume_of(c: &Value) -> Option<Resume> {
    Some(Resume { agent: text(c, "agent")?, session: text(c, "session_id")?, transcript: text(c, "transcript") })
}

fn resume_json(r: &Resume) -> Value {
    let mut v = json!({"agent": r.agent, "session_id": r.session});
    if let Some(t) = &r.transcript {
        v["transcript"] = json!(t);
    }
    v
}

/// The conversations kept back in the record (#245), the newest first.
pub fn read_back(path: &Path) -> Vec<Back> {
    let Some(v) = read_json(path) else { return Vec::new() };
    let Some(back) = v.get("back").and_then(Value::as_array) else { return Vec::new() };
    let one = |b: &Value| {
        Some(Back { resume: resume_of(b)?, cmd: text(b, "cmd")?, cell: text(b, "cell").unwrap_or_default(), at: b.get("at").and_then(Value::as_u64).unwrap_or(0) })
    };
    back.iter().filter_map(one).collect()
}

/// Write the record: the cells' conversations and those kept back; with
/// none, remove it.
fn write_record(path: &Path, cells: &BTreeMap<String, Resume>, back: &[Back]) -> std::io::Result<()> {
    if cells.is_empty() && back.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let cells: serde_json::Map<String, Value> = cells.iter().map(|(k, r)| (k.clone(), resume_json(r))).collect();
    let mut v = json!({ "cells": cells });
    if !back.is_empty() {
        let one = |b: &Back| {
            let mut v = resume_json(&b.resume);
            v["cmd"] = json!(b.cmd);
            v["cell"] = json!(b.cell);
            v["at"] = json!(b.at);
            v
        };
        v["back"] = back.iter().map(one).collect();
    }
    std::fs::write(path, format!("{v:#}\n"))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
/// The rows the input line's split keeps: three lines of text, the status
/// line and the command line of its kiri.
const INPUT_ROWS: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `c`: an agent of 'gridagents', or a shell.
    Agent,
    /// `k`: the editing kiri's own terminal.
    Kiri,
    /// `s`: `kiri --status`.
    Status,
    /// `l`: the lookout (#102; `g`, the ghost, until #188).
    Lookout,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Agent => "agent",
            Kind::Kiri => "kiri",
            Kind::Status => "status",
            Kind::Lookout => "lookout",
        }
    }
}

/// A part of the grid, in the letters of the option: rows `top..bottom`,
/// columns `left..right`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub top: usize,
    pub left: usize,
    pub bottom: usize,
    pub right: usize,
}

impl Rect {
    fn within(self, r: Rect) -> bool {
        r.top <= self.top && self.bottom <= r.bottom && r.left <= self.left && self.right <= r.right
    }

    /// Whether the point `x` (a column) `y` (a row) is in it.
    fn has(self, x: f64, y: f64) -> bool {
        self.left as f64 <= x && x < self.right as f64 && self.top as f64 <= y && y < self.bottom as f64
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub kind: Kind,
    pub rect: Rect,
    /// `1`, `2`, ... for the agents in reading order; `K`, `S`, `L`.
    pub label: String,
}

impl Cell {
    /// Has an input line under its program.
    pub fn has_input(&self) -> bool {
        matches!(self.kind, Kind::Agent | Kind::Lookout)
    }
}

/// How the cells are made: a part is a cell, or it is cut in two halves.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    Cell(usize),
    /// `across`: side by side (`first` on the left); else `first` on top.
    Split { across: bool, first: Box<Plan>, second: Box<Plan> },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
    /// In reading order of their top left corner.
    pub cells: Vec<Cell>,
    pub plan: Plan,
    pub rows: usize,
}

/// Read 'ghosttygrid': rows split by `/`, each the same number of letters.
/// Every `c` is a cell; the `k` (one, required), `s` and `l` (at most one
/// each) may span several letters that make one rectangle. Ghostty's splits
/// halve a split, so every cut must halve a part through no cell. `g` is
/// the lookout's letter of before #188 (the ghost's), as `l`.
pub fn parse(spec: &str) -> Result<Layout, String> {
    let rows: Vec<Vec<char>> = spec.split('/').map(|r| r.chars().map(|c| if c == 'g' { 'l' } else { c }).collect()).collect();
    let cols = rows[0].len();
    if cols == 0 || rows.iter().any(|r| r.len() != cols) {
        return Err("every row needs the same number of cells".into());
    }
    if let Some(c) = rows.iter().flatten().find(|c| !"cksl".contains(**c)) {
        return Err(format!("{c} is not a cell (c, k, s or l)"));
    }
    let at = |ch: char| rows.iter().enumerate().flat_map(move |(r, row)| row.iter().enumerate().filter(move |x| *x.1 == ch).map(move |(c, _)| (r, c)));
    let mut cells: Vec<Cell> = at('c').enumerate().map(|(i, (r, c))| Cell { kind: Kind::Agent, rect: Rect { top: r, left: c, bottom: r + 1, right: c + 1 }, label: (i + 1).to_string() }).collect();
    for (ch, kind, label) in [('k', Kind::Kiri, "K"), ('s', Kind::Status, "S"), ('l', Kind::Lookout, "L")] {
        let all: Vec<(usize, usize)> = at(ch).collect();
        if all.is_empty() {
            if ch == 'k' {
                return Err("there must be a k: the editing kiri's own terminal".into());
            }
            continue;
        }
        let rect = Rect {
            top: all.iter().map(|p| p.0).min().unwrap_or(0),
            left: all.iter().map(|p| p.1).min().unwrap_or(0),
            bottom: all.iter().map(|p| p.0 + 1).max().unwrap_or(0),
            right: all.iter().map(|p| p.1 + 1).max().unwrap_or(0),
        };
        if (rect.bottom - rect.top) * (rect.right - rect.left) != all.len() {
            return Err(format!("the {ch} cells must make one rectangle"));
        }
        cells.push(Cell { kind, rect, label: label.into() });
    }
    cells.sort_by_key(|c| (c.rect.top, c.rect.left));
    let whole = Rect { top: 0, left: 0, bottom: rows.len(), right: cols };
    let plan = cut(whole, &cells).ok_or("Ghostty cannot make it: each split halves a part, through no cell")?;
    Ok(Layout { cells, plan, rows: rows.len() })
}

/// The cuts of part `r`: in two halves, the top and bottom first (as the
/// issue draws it), through no cell.
fn cut(r: Rect, cells: &[Cell]) -> Option<Plan> {
    let inside: Vec<usize> = (0..cells.len()).filter(|&i| cells[i].rect.within(r)).collect();
    if let [i] = inside[..] {
        return (cells[i].rect == r).then_some(Plan::Cell(i));
    }
    for across in [false, true] {
        let (lo, hi) = if across { (r.left, r.right) } else { (r.top, r.bottom) };
        if hi - lo < 2 || (hi - lo) % 2 != 0 {
            continue;
        }
        let mid = lo + (hi - lo) / 2;
        let crosses = |c: &Cell| {
            let (a, b) = if across { (c.rect.left, c.rect.right) } else { (c.rect.top, c.rect.bottom) };
            a < mid && mid < b
        };
        if inside.iter().any(|&i| crosses(&cells[i])) {
            continue;
        }
        let (first, second) = if across { (Rect { right: mid, ..r }, Rect { left: mid, ..r }) } else { (Rect { bottom: mid, ..r }, Rect { top: mid, ..r }) };
        if let (Some(a), Some(b)) = (cut(first, cells), cut(second, cells)) {
            return Some(Plan::Split { across, first: Box::new(a), second: Box::new(b) });
        }
    }
    None
}

fn has_kiri(plan: &Plan, cells: &[Cell]) -> bool {
    match plan {
        Plan::Cell(i) => cells[*i].kind == Kind::Kiri,
        Plan::Split { first, second, .. } => has_kiri(first, cells) || has_kiri(second, cells),
    }
}

/// The splits of `plan`, whose part is the terminal in variable `var`:
/// kiri's terminal stays where it is and the new split takes the other
/// half. `vars` gets the variable of each cell; each split is made with
/// `made(var)` in its place, for its cell's configuration (which cell a
/// new split ends as is known when they all are).
fn splits(plan: &Plan, cells: &[Cell], var: String, s: &mut String, n: &mut usize, vars: &mut [String]) {
    match plan {
        Plan::Cell(i) => vars[*i] = var,
        Plan::Split { across, first, second } => {
            *n += 1;
            let new = format!("p{n}");
            let kiri_second = has_kiri(second, cells);
            let dir = match (kiri_second, across) {
                (true, false) => "up",
                (true, true) => "left",
                (false, false) => "down",
                (false, true) => "right",
            };
            s.push_str(&format!("\tset {new} to split {var} direction {dir}{}\n", made(&new)));
            let (a, b) = if kiri_second { (new, var) } else { (var, new) };
            splits(first, cells, a, s, n, vars);
            splits(second, cells, b, s, n, vars);
        }
    }
}

/// Split the terminal on `tty` (kiri's) into the cells of `l`, each input
/// line under its program moved down by `shrink`, give the focus back to
/// kiri, and print one line per cell: the id of its split (kiri's own for
/// `k`) and, after a tab, that of its input line. Every split gets
/// `KIRI_SOCKET`, kiri's socket `sock` (#108), and its cell's `KIRI_CELL`.
pub fn open_script(tty: &str, l: &Layout, shrink: u32, sock: &Path) -> String {
    let mut s = format!("tell application \"Ghostty\"\n{}", ghostty::find("tty", tty));
    let mut vars = vec![String::new(); l.cells.len()];
    splits(&l.plan, &l.cells, "t".into(), &mut s, &mut 0, &mut vars);
    for (c, var) in l.cells.iter().zip(&vars) {
        s = s.replace(&made(var), &ghostty::configured(Some(sock), Some(&c.label)));
    }
    let mut out = Vec::new();
    for (i, c) in l.cells.iter().enumerate() {
        if c.has_input() {
            let with = ghostty::configured(Some(sock), Some(&c.label));
            s.push_str(&format!("\tset i{i} to split {} direction down{with}\n", vars[i]));
            if shrink > 0 {
                s.push_str(&format!("\tperform action \"resize_split:down,{shrink}\" on {}\n", vars[i]));
            }
            // `tab` and `linefeed` would be Ghostty's words here (`tab` is a
            // class of its dictionary): the characters by their codes.
            out.push(format!("(id of {}) & (character id 9) & (id of i{i})", vars[i]));
        } else {
            out.push(format!("(id of {})", vars[i]));
        }
    }
    s.push_str(&format!("\tfocus t\n\treturn {}\nend tell\n", out.join(" & (character id 10) & ")));
    s
}

/// Where the configuration of the split made as `var` goes, until its cell
/// is known (`open_script`).
fn made(var: &str) -> String {
    format!("\u{0}{var}\u{0}")
}

/// Give the focus to the terminal `id`.
pub fn focus_script(id: &str) -> String {
    format!("tell application \"Ghostty\"\n{}\tfocus t\nend tell\n", ghostty::find("id", id))
}

/// What stops the program in the foreground of a cell's shell (#245), run
/// by `sh` with the terminal's tty as `$0`: the process group in the
/// foreground, when it is not the shell's, gets TERM, and KILL after 3 s.
/// The shell is the leader of the terminal's session, or the child of a
/// `login` that leads it (a login shell shows `+` when nothing runs, and
/// is not the leader). Done when the shell has the terminal again; an
/// error after 5 s.
const STOP: &str = r#"t=${0#/dev/}
i=0
while [ $i -lt 50 ]; do
  g=$(ps -t "$t" -o pid=,ppid=,pgid=,stat=,comm= | awk '{p[NR] = $1; pp[NR] = $2; g[NR] = $3; s[NR] = $4; c[NR] = $5}
    END {for (i = 1; i <= NR; i++) if (s[i] ~ /s/) {if (c[i] ~ /login$/) l = p[i]; else sh = p[i]}
      if (l != "") for (i = 1; i <= NR; i++) if (pp[i] == l) sh = p[i]
      if (sh == "") exit
      for (i = 1; i <= NR; i++) if (s[i] ~ /[+]/ && g[i] != sh) {print g[i]; exit}}')
  [ -z "$g" ] && exit 0
  [ $i = 0 ] && kill -TERM -- "-$g" 2>/dev/null
  [ $i = 30 ] && kill -KILL -- "-$g" 2>/dev/null
  sleep 0.1
  i=$((i+1))
done
echo 'the program in the cell did not stop' >&2
exit 1"#;

/// Put the agent's line `line` in the cell whose program's split is `top`
/// (#245): what runs there stopped (`STOP`), the line typed in its shell,
/// and the focus to the cell's input line `input`.
pub fn place_script(top: &str, input: Option<&str>, line: &str) -> String {
    let mut s = format!(
        "tell application \"Ghostty\"\n{}\tset p to tty of t\nend tell\ndo shell script \"sh -c \" & quoted form of {} & \" \" & quoted form of p\n",
        ghostty::find("id", top),
        ghostty::quote(STOP)
    );
    s.push_str(&ghostty::send_script(top, &ghostty::line(line)));
    if let Some(i) = input {
        s.push_str(&focus_script(i));
    }
    s
}

/// Close the terminals `ids`, those already closed passed over.
pub fn close_script(ids: &[String]) -> String {
    let mut s = String::from("tell application \"Ghostty\"\n");
    for id in ids {
        s.push_str(&format!("\ttry\n{}\tclose t\n\tend try\n", ghostty::find("id", id)));
    }
    s.push_str("end tell\n");
    s
}

/// `kiri --input-for` in Ghostty, before its screen: make its own split
/// `INPUT_ROWS` high. Ghostty's `resize_split` moves a divider by an amount
/// whose unit is not the terminal's pixels (on a Retina screen half of
/// them, so a split made from the pixels came out 2 rows high and showed
/// nothing; #103): move half the way, see how many rows that was, and move
/// the rest by that measure. Nothing outside Ghostty, or when it fails.
pub fn fit_input() {
    if !std::env::var("TERM_PROGRAM").is_ok_and(|t| t.eq_ignore_ascii_case("ghostty")) {
        return;
    }
    let Some(tty) = ghostty::own_tty() else { return };
    let rows = || crossterm::terminal::size().ok().map(|s| s.1 as i64);
    let Some(r0) = rows() else { return };
    let want = INPUT_ROWS as i64;
    if r0 == want {
        return;
    }
    let row_px = crossterm::terminal::window_size().ok().filter(|s| s.rows > 0 && s.height > 0).map_or(20, |s| (s.height / s.rows) as i64);
    let script = |by: i64| {
        let dir = if by > 0 { "down" } else { "up" };
        format!("tell application \"Ghostty\"\n{}\tperform action \"resize_split:{dir},{}\" on t\nend tell\n", ghostty::find("tty", &tty), by.abs())
    };
    let moved = |from: i64| {
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            match rows() {
                Some(r) if r != from => return r,
                _ => {}
            }
        }
        from
    };
    let prg = std::path::Path::new("osascript");
    let d1 = ((r0 - want) * row_px / 2).clamp(-100_000, 100_000);
    let d1 = if d1 == 0 { (r0 - want).signum() } else { d1 };
    if ghostty::osascript(prg, &script(d1)).is_err() {
        return;
    }
    let r1 = moved(r0);
    if r1 == r0 || r1 == want {
        return;
    }
    let per_row = d1.abs() as f64 / (r0 - r1).abs() as f64;
    let d2 = ((r1 - want) as f64 * per_row).round() as i64;
    if d2 != 0 {
        let _ = ghostty::osascript(prg, &script(d2));
    }
}

/// The ids the open script printed, per cell.
fn parse_ids(out: &str, l: &Layout) -> Result<Vec<(String, Option<String>)>, String> {
    let lines: Vec<&str> = out.lines().collect();
    if lines.len() != l.cells.len() {
        return Err(format!("Ghostty: the grid gave {} ids for {} cells", lines.len(), l.cells.len()));
    }
    let ids: Vec<(String, Option<String>)> = lines
        .iter()
        .map(|x| match x.split_once('\t') {
            Some((a, b)) => (a.trim().to_string(), Some(b.trim().to_string())),
            None => (x.trim().to_string(), None),
        })
        .collect();
    if ids.iter().zip(&l.cells).any(|(id, c)| id.0.is_empty() || c.has_input() != id.1.is_some()) {
        return Err("Ghostty: the grid gave the ids out of order".into());
    }
    Ok(ids)
}

/// `s` quoted for the shell.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// What is typed in each terminal once the grid is made: the agents of
/// 'gridagents' in turn, the last again (in their shells, for the shells'
/// PATH), told their cell and kind, going on with the conversation of
/// `resume` where they can (`resumed`); in the lookout's cell Claude Code as
/// the plugin's read-only lookout (#102: any project with the kiri plugin
/// has it), the input lines' and the status cell's kiris (with `exec`:
/// when they quit, their split closes). A grid of shells types nothing in
/// the agents' and the lookout's cells.
pub fn starts(l: &Layout, ids: &[(String, Option<String>)], agents: &[String], resume: &BTreeMap<String, Resume>, exe: &Path, sock: &Path) -> Vec<(String, Vec<Act>)> {
    let (exe, sock) = (sh_quote(&exe.to_string_lossy()), sh_quote(&sock.to_string_lossy()));
    let mut v = Vec::new();
    let mut n = 0;
    for (c, (top, input)) in l.cells.iter().zip(ids) {
        let again = |cmd: &str| resume.get(&c.label).and_then(|r| resumed(cmd, r)).unwrap_or_else(|| cmd.to_string());
        let program = match c.kind {
            Kind::Agent if !agents.is_empty() => {
                n += 1;
                Some(agent_line(&again(&agents[(n - 1).min(agents.len() - 1)]), Some(&c.label)))
            }
            Kind::Lookout if !agents.is_empty() => Some(format!("KIRI_CELL={} KIRI_ROLE=lookout {CLAUDE_CLASSIC} {}", c.label, again("claude --agent kiri:kiri-lookout"))),
            Kind::Status => Some(format!("exec {exe} --status --socket {sock}")),
            _ => None,
        };
        if let Some(p) = program {
            v.push((top.clone(), ghostty::line(&p)));
        }
        if let Some(i) = input {
            v.push((i.clone(), ghostty::line(&format!("exec env KIRI_CELL={} {exe} --input-for {} --socket {sock}", c.label, sh_quote(top)))));
        }
    }
    v
}

/// The cell to go to from cell `from` in direction `dir` (`h` `j` `k`
/// `l`), leaving it at `along` (in the option's letters, across the way it
/// goes): the next cell a kiri is in, the status cell passed over; none at
/// the edge.
pub fn step(cells: &[Cell], from: usize, dir: char, along: f64) -> Option<usize> {
    let mut at = from;
    loop {
        let r = cells[at].rect;
        let (x, y) = match dir {
            'h' => (r.left as f64 - 0.5, along),
            'l' => (r.right as f64 + 0.5, along),
            'k' => (along, r.top as f64 - 0.5),
            _ => (along, r.bottom as f64 + 0.5),
        };
        let next = cells.iter().position(|c| c.rect.has(x, y))?;
        if cells[next].kind != Kind::Status {
            return Some(next);
        }
        at = next;
    }
}

/// What a script of the grid was for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Open,
    Start,
    Focus,
    /// An agent put in a cell (#245, `place_script`).
    Place,
    Close,
    /// kiri's terminal zoomed or back (#119, `tabzoom::zoom_script`).
    #[cfg(feature = "tabzoom")]
    Zoom,
}

/// The grid this kiri opened.
pub struct Table {
    pub layout: Layout,
    /// Per cell: Ghostty's id of its split (kiri's own for `k`), and of its
    /// input line's. Empty while the grid is being made.
    pub ids: Vec<(String, Option<String>)>,
    /// The commands of the agents' cells ('gridagents' when it was opened),
    /// none for shells.
    pub agents: Vec<String>,
    /// By agent's cell, the command its agent was started with (none for
    /// shells): what its conversation goes on with when it is put back
    /// (#245).
    pub cmds: BTreeMap<String, String>,
    /// The cell whose input line kiri went to last.
    pub last: Option<usize>,
    /// When it was opened (seconds since the epoch): the hooks name the
    /// directory of its Claude Code logs after it (#113).
    pub opened: u64,
    /// By cell, the conversation its agent had last: the record's when it
    /// was opened, then as the hooks tell (`session`).
    pub sessions: BTreeMap<String, Resume>,
    /// Where `sessions` is written at each change; none for a grid of
    /// shells.
    pub record: Option<PathBuf>,
}

/// An input-line kiri's way to the editing kiri: its socket, asked when
/// first needed.
pub struct Peer {
    sock: PathBuf,
    label: String,
    conn: Option<BufReader<UnixStream>>,
}

#[derive(Default)]
pub struct Grid {
    pub table: Option<Table>,
    /// This kiri is the input line of a cell (`--input-for`).
    pub peer: Option<Peer>,
    /// The record of the conversations instead of `.kiri/grid.json` (the
    /// tests).
    pub record: Option<PathBuf>,
    /// By AI service (`SERVICES`), the arguments `:Agent` gave it last:
    /// `:Agents` offers them again (#245), as the hub's desk does.
    pub args: BTreeMap<String, String>,
}

/// `<Plug>(kiri-grid-agents)` / `<Plug>(kiri-grid-shell)`: make every cell
/// of 'ghosttygrid', or go to the input line last gone to when the grid is
/// open.
pub fn open(ed: &mut Editor, agents: bool) -> Result<(), String> {
    if let Some(t) = &ed.ghostty.grid.table {
        let Some(i) = t.last.or_else(|| t.layout.cells.iter().position(Cell::has_input)) else { return Ok(()) };
        let Some(id) = t.ids.get(i).and_then(|x| x.1.clone()) else { return Err("the Ghostty grid is still being made".into()) };
        // From another tab page: the grid is this one's now, shown (#119).
        #[cfg(feature = "tabzoom")]
        crate::builtin::tabzoom::own(ed);
        ghostty::submit(ed, Job::Grid(focus_script(&id), Step::Focus));
        return Ok(());
    }
    if ed.ghostty.grid.peer.is_some() {
        return Err("this kiri is the input line of a cell: open the grid from the editing kiri".into());
    }
    let layout = parse(&ed.set.ghosttygrid).map_err(|e| format!("ghosttygrid: {e}"))?;
    let agents = if agents { self::agents(&ed.set.gridagents).map_err(|e| format!("gridagents: {e}"))? } else { Vec::new() };
    let tty = ghostty::ready(ed)?;
    // The kiris of the cells talk to this one: it listens (#108).
    ghostty::listen(ed)?;
    let Some(sock) = ed.socket.clone() else {
        return Err("the Ghostty grid needs kiri to listen (--listen, :Listen): the kiris of its cells talk to it".into());
    };
    // The input lines are made small by their own kiris (`fit_input`).
    let script = open_script(&tty, &layout, 0, &sock);
    let opened = now();
    // The agents go on with their conversations of the grid before.
    let record = if agents.is_empty() { None } else { ed.ghostty.grid.record.clone().or_else(default_record) };
    let sessions = match &record {
        Some(p) if ed.set.gridresume => read_record(p),
        _ => BTreeMap::new(),
    };
    #[cfg(feature = "tabzoom")]
    crate::builtin::tabzoom::own(ed);
    let cmds = agent_cmds(&layout, &agents);
    ed.ghostty.grid.table = Some(Table { layout, ids: Vec::new(), agents, cmds, last: None, opened, sessions, record });
    ghostty::submit(ed, Job::Grid(script, Step::Open));
    Ok(())
}

/// `:GhosttyGridClose`: every cell closes (kiri's own terminal stays), and
/// their conversations are not gone on with: the record goes (quitting
/// kiri keeps it).
pub fn close(ed: &mut Editor) -> Result<(), String> {
    if let Some(p) = ed.ghostty.grid.table.as_ref().and_then(|t| t.record.as_ref()) {
        let _ = write_record(p, &BTreeMap::new(), &[]);
    }
    let script = closing(ed).ok_or("no Ghostty grid is open")?;
    // Shown again before they close (#119).
    #[cfg(feature = "tabzoom")]
    crate::builtin::tabzoom::unzoom(ed);
    ghostty::submit(ed, Job::Grid(script, Step::Close));
    Ok(())
}

/// The grid is forgotten; the script that closes its cells, if it has any.
pub fn closing(ed: &mut Editor) -> Option<String> {
    let t = ed.ghostty.grid.table.take()?;
    Some(close_script(&cell_ids(&t)))
}

/// An agent's hook told the hub of the conversation in cell `cell` (#104):
/// `now`, or none when it ended (`/exit`, its cell closed; `/clear` ends
/// one and starts another). The record follows.
pub fn session(ed: &mut Editor, cell: &str, now: Option<Resume>) {
    let Some(t) = &mut ed.ghostty.grid.table else { return };
    let Some(path) = t.record.clone() else { return };
    if !t.layout.cells.iter().any(|c| c.label == cell && c.has_input()) {
        return;
    }
    let changed = match now {
        Some(r) => t.sessions.insert(cell.to_string(), r.clone()) != Some(r),
        None => t.sessions.remove(cell).is_some(),
    };
    if changed {
        if let Err(e) = write_record(&path, &t.sessions, &read_back(&path)) {
            ed.msg = Some((format!("{}: {e}", path.display()), true));
        }
    }
}

/// An agent's hook told of its conversation `r` in cell `cell` (#104): the
/// record follows (`session`). In the lookout's cell only a lookout's
/// (`KIRI_ROLE=lookout`, `lookout`): a Claude Code started there by hand,
/// as no lookout, would go on as the lookout when the grid is made again.
pub fn told(ed: &mut Editor, cell: &str, r: Resume, lookout: bool) {
    let lookouts = ed.ghostty.grid.table.as_ref().is_some_and(|t| t.layout.cells.iter().any(|c| c.label == cell && c.kind == Kind::Lookout));
    if lookout || !lookouts {
        session(ed, cell, Some(r));
    }
}

/// The agent of the conversation `id` in cell `cell` ended (`SessionEnd`):
/// the record forgets the cell's conversation when it is still that one.
/// An agent stopped to put another in its cell (#245) ends when the new
/// one may have started already.
pub fn ended(ed: &mut Editor, cell: &str, id: Option<&str>) {
    let now = ed.ghostty.grid.table.as_ref().and_then(|t| t.sessions.get(cell)).map(|r| r.session.as_str());
    if id.is_none() || now == id {
        session(ed, cell, None);
    }
}

/// The command each agent's cell of `l` starts: 'gridagents' in turn, the
/// last again, as `starts` types them.
fn agent_cmds(l: &Layout, agents: &[String]) -> BTreeMap<String, String> {
    let Some(last) = agents.len().checked_sub(1) else { return BTreeMap::new() };
    l.cells.iter().filter(|c| c.kind == Kind::Agent).enumerate().map(|(n, c)| (c.label.clone(), agents[n.min(last)].clone())).collect()
}

/// The conversation `cmd` goes on with (`--resume {id}`, the id as
/// `sh_quote` wrote it or bare).
fn resume_id(cmd: &str) -> Option<String> {
    let mut w = cmd.split_whitespace().skip_while(|w| *w != "--resume");
    w.next()?;
    w.next().map(|id| id.trim_matches('\'').to_string()).filter(|id| !id.is_empty())
}

/// `cmd` without its `--resume {id}`: the command it was started with.
fn without_resume(cmd: &str) -> String {
    let mut v = Vec::new();
    let mut w = cmd.split_whitespace();
    while let Some(x) = w.next() {
        if x == "--resume" {
            w.next();
        } else {
            v.push(x);
        }
    }
    v.join(" ")
}

/// Where the record is (the grid's own, or the one it would have).
fn record_path(ed: &Editor) -> Option<PathBuf> {
    ed.ghostty.grid.record.clone().or_else(default_record)
}

/// `:Agent {cell} {command}` (#245): the agent `cmd` (the line `typed`)
/// in the agent's cell `cell` of the grid, in place of what runs there.
/// That is stopped, its conversation kept back (`:Agents` offers it, to go
/// on with), and the line is typed in the same shell: the splits stay as
/// they are. Ghostty cannot move a terminal to another split, so nothing
/// can wait running behind. The focus goes to the cell's input line.
pub fn place(ed: &mut Editor, cell: &str, cmd: &str, typed: &str) -> Result<(), String> {
    let t = ed.ghostty.grid.table.as_mut().ok_or("no Ghostty grid is open: :Agent {cell} puts an agent in one of its cells")?;
    let i = t.layout.cells.iter().position(|c| c.label == cell && c.kind == Kind::Agent).ok_or_else(|| format!("{cell} is not an agent's cell of the Ghostty grid"))?;
    let Some((top, input)) = t.ids.get(i).cloned() else { return Err("the Ghostty grid is still being made".into()) };
    let gone = t.sessions.remove(cell);
    let mut said = None;
    if let (Some(r), Some(path)) = (gone, t.record.clone()) {
        let was = t.cmds.get(cell).cloned().unwrap_or_else(|| r.agent.clone());
        let mut back = read_back(&path);
        if resumed(&was, &r).is_some() {
            back.retain(|b| b.resume.session != r.session);
            back.insert(0, Back { resume: r, cmd: was, cell: cell.to_string(), at: now() });
            back.truncate(BACK);
        }
        if let Err(e) = write_record(&path, &t.sessions, &back) {
            said = Some(format!("{}: {e}", path.display()));
        }
    }
    t.cmds.insert(cell.to_string(), without_resume(cmd));
    t.last = Some(i);
    if let Some(m) = said {
        ed.msg = Some((m, true));
    }
    #[cfg(feature = "tabzoom")]
    crate::builtin::tabzoom::own(ed);
    ghostty::submit(ed, Job::Grid(place_script(&top, input.as_deref(), typed), Step::Place));
    Ok(())
}

/// The AI services `:Agents` offers, as the hub's desk does
/// (`KiriHub.Desk.services`, #200): the command and its name.
const SERVICES: [(&str, &str); 3] = [("claude", "Claude Code"), ("agy", "Antigravity"), ("codex", "Codex CLI")];

/// `:Agent` started `cmd`: the arguments it gives its service are offered
/// with it next time; a conversation it goes on with is not kept back any
/// more.
pub fn started(ed: &mut Editor, cmd: &str) {
    let mut w = cmd.split_whitespace();
    if let (Some(first), None) = (w.next(), resume_id(cmd)) {
        if SERVICES.iter().any(|s| s.0 == first) {
            ed.ghostty.grid.args.insert(first.to_string(), w.collect::<Vec<_>>().join(" "));
        }
    }
    let (Some(id), Some(path)) = (resume_id(cmd), record_path(ed)) else { return };
    let mut back = read_back(&path);
    let n = back.len();
    back.retain(|b| b.resume.session != id);
    if back.len() != n {
        if let Err(e) = write_record(&path, &read_record(&path), &back) {
            ed.msg = Some((format!("{}: {e}", path.display()), true));
        }
    }
}

fn ago(secs: u64) -> String {
    match secs {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86400),
    }
}

/// `:Agents` and `<Plug>(kiri-agents)` (#245): the AI to start, in a
/// popup: the services (with the arguments given each last), the other
/// commands of 'gridagents', and the conversations kept back. Taking one
/// asks for the cell when the grid is open (`picked`), then puts `:Agent
/// …` on the command line, to change and run.
pub fn pick(ed: &mut Editor) -> Result<(), String> {
    ghostty::ready(ed)?;
    let (mut items, mut cmds) = (Vec::new(), Vec::new());
    for (c, name) in SERVICES {
        let cmd = match ed.ghostty.grid.args.get(c) {
            Some(a) if !a.is_empty() => format!("{c} {a}"),
            _ => c.to_string(),
        };
        items.push(format!("{name}  {cmd}"));
        cmds.push(cmd);
    }
    for c in agents(&ed.set.gridagents).unwrap_or_default() {
        if !SERVICES.iter().any(|s| Some(s.0) == c.split_whitespace().next()) && !cmds.contains(&c) {
            items.push(c.clone());
            cmds.push(c);
        }
    }
    let at = now();
    for b in record_path(ed).map(|p| read_back(&p)).unwrap_or_default() {
        if let Some(cmd) = resumed(&b.cmd, &b.resume) {
            items.push(format!("back  {} of cell {}, {}", b.resume.agent, b.cell, ago(at.saturating_sub(b.at))));
            cmds.push(cmd);
        }
    }
    let mut p = crate::popup::Popup::new("Agents", crate::popup::Owner::Agents(cmds), items);
    p.tail = false;
    ed.open_popup(p);
    Ok(())
}

/// `<CR>` on the command `cmd` in `:Agents`: with the grid open, the cell
/// to put it in (what runs there, and whether its conversation is kept
/// back); then `:Agent …` on the command line.
pub fn picked(ed: &mut Editor, cmd: String) {
    if let Some(t) = &ed.ghostty.grid.table {
        let cells: Vec<&Cell> = t.layout.cells.iter().filter(|c| c.kind == Kind::Agent).collect();
        if !cells.is_empty() {
            let item = |c: &&Cell| {
                let now = t.cmds.get(&c.label).map_or("shell", String::as_str);
                let kept = t.sessions.get(&c.label).is_some_and(|r| resumed(now, r).is_some());
                format!("{}  {now}{}", c.label, if kept { "  (kept back)" } else { "" })
            };
            let items = cells.iter().map(item).collect();
            let labels = cells.iter().map(|c| c.label.clone()).collect();
            let mut p = crate::popup::Popup::new("Cell", crate::popup::Owner::AgentCell(cmd, labels), items);
            p.tail = false;
            ed.open_popup(p);
            return;
        }
    }
    ed.enter_cmdline(crate::editor::CmdKind::Ex, format!("Agent {cmd}"));
}

/// The terminals of the grid but kiri's, the input lines first.
fn cell_ids(t: &Table) -> Vec<String> {
    let inputs = t.ids.iter().filter_map(|x| x.1.clone());
    let tops = t.ids.iter().zip(&t.layout.cells).filter(|(_, c)| c.kind != Kind::Kiri).map(|(x, _)| x.0.clone());
    inputs.chain(tops).collect()
}

/// A script of the grid is done.
pub fn done(ed: &mut Editor, step: Step, res: Result<String, String>) {
    match (step, res) {
        (Step::Open, Ok(out)) => {
            let Some(t) = &mut ed.ghostty.grid.table else {
                // Closed while it was being made.
                return;
            };
            match parse_ids(&out, &t.layout) {
                Ok(ids) => {
                    t.ids = ids;
                    let exe = std::env::current_exe().unwrap_or_else(|_| "kiri".into());
                    let sock = ed.socket.clone().unwrap_or_default();
                    let v = starts(&t.layout, &t.ids, &t.agents, &t.sessions, &exe, &sock);
                    ghostty::submit(ed, Job::Grid(ghostty::send_all_script(&v), Step::Start));
                }
                Err(e) => {
                    ed.ghostty.grid.table = None;
                    ed.msg = Some((e, true));
                }
            }
        }
        (Step::Open, Err(e)) => {
            ed.ghostty.grid.table = None;
            ed.msg = Some((ghostty::failure(&e), true));
        }
        (Step::Focus | Step::Place, Err(e)) if e.contains(ghostty::GONE) => ed.msg = Some(("that cell of the Ghostty grid is closed".into(), true)),
        (Step::Start | Step::Focus | Step::Place, Err(e)) => ed.msg = Some((ghostty::failure(&e), true)),
        #[cfg(feature = "tabzoom")]
        (Step::Zoom, Err(e)) => ed.msg = Some((ghostty::failure(&e), true)),
        _ => {}
    }
}

/// From cell `from` in direction `dir`, the cursor at `fx` `fy` (parts of
/// the width and height of that kiri's terminal): Ghostty's focus to the
/// kiri of the next cell. Its label, or none at the edge.
fn go(ed: &mut Editor, from: usize, dir: char, fx: f64, fy: f64) -> Result<Option<String>, String> {
    let Some(t) = &mut ed.ghostty.grid.table else { return Err("no Ghostty grid is open".into()) };
    // In another tab page the cells are hidden (#119): not to them.
    #[cfg(feature = "tabzoom")]
    if ed.ghostty.zoom.on {
        return Ok(None);
    }
    let c = &t.layout.cells[from];
    let (r, fx, fy) = (c.rect, fx.clamp(0.0, 0.99), fy.clamp(0.0, 0.99));
    let along = match dir {
        'j' | 'k' => r.left as f64 + fx * (r.right - r.left) as f64,
        // An input line is the bottom of its cell.
        _ if c.has_input() => r.bottom as f64 - 0.5,
        _ => r.top as f64 + fy * (r.bottom - r.top) as f64,
    };
    let Some(to) = step(&t.layout.cells, from, dir, along) else { return Ok(None) };
    let Some(id) = t.ids.get(to).and_then(|x| x.1.clone().or_else(|| Some(x.0.clone()))) else { return Err("the Ghostty grid is still being made".into()) };
    if t.layout.cells[to].has_input() {
        t.last = Some(to);
    }
    let label = t.layout.cells[to].label.clone();
    ghostty::submit(ed, Job::Grid(focus_script(&id), Step::Focus));
    Ok(Some(label))
}

/// `<C-w>h/j/k/l` with no window that way: in the editing kiri, to the
/// next cell of the grid; in an input line's kiri, the same asked of the
/// editing kiri. Nothing when there is no grid.
pub fn edge(ed: &mut Editor, dir: char) {
    let (cx, cy) = ed.cursor_screen();
    let (fx, fy) = (cx as f64 / ed.screen.0.max(1) as f64, cy as f64 / ed.screen.1.max(1) as f64);
    let res = if let Some(t) = &ed.ghostty.grid.table {
        match t.layout.cells.iter().position(|c| c.kind == Kind::Kiri) {
            Some(k) => go(ed, k, dir, fx, fy).map(drop),
            None => Ok(()),
        }
    } else if ed.ghostty.grid.peer.is_some() {
        let from = ed.ghostty.target.clone().unwrap_or_default();
        ask(ed, "grid", json!({"move": dir.to_string(), "from": from, "x": fx, "y": fy})).map(drop)
    } else {
        Ok(())
    };
    if let Err(e) = res {
        ed.error(e);
    }
}

/// In an input line's kiri, the Ex command `cmd` of tab pages (`:tabnew`,
/// and `gt` `gT` as `:tabnext` `:tabprevious`): done by the editing kiri,
/// which then takes the focus. The input line is its kiri's one window,
/// with no tab pages of its own. None in any other kiri.
pub fn elsewhere(ed: &mut Editor, cmd: &str) -> Option<Result<(), String>> {
    ed.ghostty.grid.peer.as_ref()?;
    let from = ed.ghostty.target.clone().unwrap_or_default();
    Some(ask(ed, "grid", json!({"ex": cmd, "from": from})).map(drop))
}

/// The RPC `grid`: the table of the cells, or with `move` (`h` `j` `k`
/// `l`) and `from` (the id of a cell's split, as `--input-for` got it) and
/// `x` `y` (where the cursor is in that input line), the focus to the next
/// cell. With `ex`, that Ex command here and the focus to this kiri, `from`
/// the input line `<Plug>(kiri-grid-claude)` goes back to.
pub fn rpc(ed: &mut Editor, p: &Value) -> Result<Value, String> {
    if let Some(cmd) = p.get("ex") {
        let cmd = cmd.as_str().ok_or("ex is an Ex command")?;
        ed.msg = None;
        ed.run_ex(cmd);
        if let Some((m, true)) = &ed.msg {
            return Err(m.clone());
        }
        let Some(t) = &mut ed.ghostty.grid.table else { return Ok(json!({})) };
        if let Some(i) = p.get("from").and_then(Value::as_str).and_then(|f| t.ids.iter().position(|x| x.0 == f)) {
            t.last = Some(i);
        }
        let k = t.layout.cells.iter().position(|c| c.kind == Kind::Kiri);
        if let Some(id) = k.and_then(|k| t.ids.get(k)).map(|x| x.0.clone()) {
            ghostty::submit(ed, Job::Grid(focus_script(&id), Step::Focus));
        }
        return Ok(json!({}));
    }
    if let Some(dir) = p.get("move") {
        let dir = dir.as_str().and_then(|d| d.chars().next()).filter(|d| "hjkl".contains(*d)).ok_or("move is h, j, k or l")?;
        let from = p.get("from").and_then(Value::as_str).ok_or("move needs from: the id of a cell's split")?;
        let t = ed.ghostty.grid.table.as_ref().ok_or("no Ghostty grid is open")?;
        let i = t.ids.iter().position(|x| x.0 == from).ok_or_else(|| format!("no cell of the grid has the split {from}"))?;
        let f = |k| p.get(k).and_then(Value::as_f64).unwrap_or(0.5);
        let to = go(ed, i, dir, f("x"), f("y"))?;
        return Ok(json!({"to": to}));
    }
    let Some(t) = &ed.ghostty.grid.table else { return Ok(json!({"open": false, "cells": []})) };
    let cells: Vec<Value> = t
        .layout
        .cells
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let id = t.ids.get(i);
            json!({"cell": c.label, "kind": c.kind.name(), "split": id.map(|x| &x.0), "input": id.and_then(|x| x.1.as_ref())})
        })
        .collect();
    Ok(json!({"open": true, "agents": t.agents, "cells": cells}))
}

/// `kiri --input-for <id>`: this kiri is the input line of the cell whose
/// program is in Ghostty's split `id`; its one window is the input line,
/// what it sends goes to that split, and quitting closes it. The editing
/// kiri is at `socket` (else the session of the working directory).
pub fn input_for(ed: &mut Editor, id: &str, socket: Option<PathBuf>, cell: Option<String>) {
    ed.ghostty.target = Some(id.to_string());
    ed.ghostty.open = true;
    let label = cell.unwrap_or_default();
    let sock = socket.or_else(|| std::env::current_dir().ok().and_then(|d| crate::server::find_session(&d)));
    ed.ghostty.grid.peer = sock.map(|sock| Peer { sock, label: label.clone(), conn: None });
    let name = if label.is_empty() { "[input]".to_string() } else { format!("[input {label}]") };
    inputline::here(ed, Owner::Ghostty, name);
}

/// Ask the editing kiri (an input line's kiri): one request on the
/// connection, made (and named, as a viewer) the first time, and once more
/// if it broke.
fn ask(ed: &mut Editor, method: &str, params: Value) -> Result<Value, String> {
    let peer = ed.ghostty.grid.peer.as_mut().ok_or("not the input line of a cell")?;
    let mut last = String::new();
    for _ in 0..2 {
        if peer.conn.is_none() {
            let s = crate::server::connect(&peer.sock).map_err(|e| format!("{}: {e}", peer.sock.display()))?;
            let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(3)));
            let mut conn = BufReader::new(s);
            let name = format!("input {}", peer.label).trim_end().to_string();
            if call(&mut conn, "hello", json!({"name": name, "role": "viewer"})).is_ok() {
                peer.conn = Some(conn);
            }
        }
        let Some(conn) = &mut peer.conn else { continue };
        match call(conn, method, params.clone()) {
            Ok(v) => {
                return match v.get("error") {
                    Some(e) => Err(e["message"].as_str().unwrap_or("error").to_string()),
                    None => Ok(v["result"].clone()),
                }
            }
            Err(e) => {
                last = e.to_string();
                peer.conn = None;
            }
        }
    }
    Err(format!("the editing kiri does not answer: {last}"))
}

fn call(conn: &mut BufReader<UnixStream>, method: &str, params: Value) -> std::io::Result<Value> {
    writeln!(conn.get_mut(), "{}", json!({"id": 1, "method": method, "params": params}))?;
    loop {
        let mut line = String::new();
        if conn.read_line(&mut line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if v["id"] == 1 {
                return Ok(v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Mode;

    fn labels(l: &Layout) -> Vec<(&str, Kind, [usize; 4])> {
        l.cells.iter().map(|c| (c.label.as_str(), c.kind, [c.rect.top, c.rect.left, c.rect.bottom, c.rect.right])).collect()
    }

    #[test]
    fn layouts() {
        let l = parse(DEFAULT).unwrap();
        assert_eq!(
            labels(&l),
            vec![
                ("1", Kind::Agent, [0, 0, 1, 1]),
                ("2", Kind::Agent, [0, 1, 1, 2]),
                ("3", Kind::Agent, [0, 2, 1, 3]),
                ("4", Kind::Agent, [0, 3, 1, 4]),
                ("K", Kind::Kiri, [1, 0, 2, 2]),
                ("S", Kind::Status, [1, 2, 2, 3]),
                ("L", Kind::Lookout, [1, 3, 2, 4]),
            ]
        );
        assert!(matches!(l.plan, Plan::Split { across: false, .. }));
        assert!(parse("cc/kk").is_ok() && parse("k").is_ok() && parse("kc").is_ok() && parse("cccc/cccc/kkss/kkll").is_ok());
        // `g`, the ghost's letter of before #188, is the lookout's.
        assert_eq!(parse("cccc/kksg"), parse(DEFAULT));
        let err = |s| parse(s).unwrap_err();
        assert_eq!(err("ccc/kkk"), "Ghostty cannot make it: each split halves a part, through no cell");
        assert_eq!(err("cccc/kkkl"), "Ghostty cannot make it: each split halves a part, through no cell");
        assert_eq!(err("cc/k"), "every row needs the same number of cells");
        assert_eq!(err(""), "every row needs the same number of cells");
        assert_eq!(err("cx/kk"), "x is not a cell (c, k, s or l)");
        assert_eq!(err("cc/cc"), "there must be a k: the editing kiri's own terminal");
        assert_eq!(err("kc/ck"), "the k cells must make one rectangle");
        assert_eq!(err("sc/ks"), "the s cells must make one rectangle");
    }

    /// The default: top and bottom, the top in four, kiri's half and the
    /// two quarters; kiri's terminal is never the new one.
    #[test]
    fn scripts() {
        let l = parse(DEFAULT).unwrap();
        let s = open_script("/dev/ttys003", &l, 300, Path::new("/tmp/k.sock"));
        assert!(s.starts_with("tell application \"Ghostty\"\n\ttry\n\t\tset t to first terminal whose tty is \"/dev/ttys003\"\n\ton error\n\t\terror \"kiri: no such terminal in Ghostty\"\n\tend try\n"), "{s}");
        // Every split is made with kiri's socket in its environment (#108),
        // and its cell's: the split that ends as the cell, and its input
        // line's.
        let with = |c: &str| format!(" with configuration {{environment variables:{{\"KIRI_SOCKET=/tmp/k.sock\", \"KIRI_CELL={c}\"}}}}");
        let cells = [("1", 2), ("2", 2), ("3", 2), ("4", 2), ("S", 1), ("L", 2)];
        for (c, n) in cells {
            assert_eq!(s.matches(&with(c)).count(), n, "{c}: {s}");
        }
        assert!(s.contains(&format!("\tset p1 to split t direction up{}\n", with("1"))), "{s}");
        assert!(s.contains(&format!("\tset p2 to split p1 direction right{}\n", with("3"))), "{s}");
        assert!(s.contains(&format!("\tset p5 to split t direction right{}\n", with("S"))), "{s}");
        assert!(s.contains(&format!("\tset i6 to split p6 direction down{}\n", with("L"))), "{s}");
        assert!(!s.contains('\u{0}'), "{s}");
        let s = cells.iter().fold(s.clone(), |s, (c, _)| s.replace(&with(c), ""));
        let made: Vec<&str> = s.lines().filter(|x| x.contains("split") || x.contains("perform")).collect();
        assert_eq!(
            made,
            vec![
                "\tset p1 to split t direction up",
                "\tset p2 to split p1 direction right",
                "\tset p3 to split p1 direction right",
                "\tset p4 to split p2 direction right",
                "\tset p5 to split t direction right",
                "\tset p6 to split p5 direction right",
                "\tset i0 to split p1 direction down",
                "\tperform action \"resize_split:down,300\" on p1",
                "\tset i1 to split p3 direction down",
                "\tperform action \"resize_split:down,300\" on p3",
                "\tset i2 to split p2 direction down",
                "\tperform action \"resize_split:down,300\" on p2",
                "\tset i3 to split p4 direction down",
                "\tperform action \"resize_split:down,300\" on p4",
                "\tset i6 to split p6 direction down",
                "\tperform action \"resize_split:down,300\" on p6",
            ]
        );
        assert!(s.ends_with("\tfocus t\n\treturn (id of p1) & (character id 9) & (id of i0) & (character id 10) & (id of p3) & (character id 9) & (id of i1) & (character id 10) & (id of p2) & (character id 9) & (id of i2) & (character id 10) & (id of p4) & (character id 9) & (id of i3) & (character id 10) & (id of t) & (character id 10) & (id of p5) & (character id 10) & (id of p6) & (character id 9) & (id of i6)\nend tell\n"), "{s}");
        // kiri on top or on the right: the new split goes the other way.
        let open = |spec| ["0", "1"].iter().fold(open_script("/dev/x", &parse(spec).unwrap(), 0, Path::new("s")), |s, c| s.replace(&ghostty::configured(Some(Path::new("s")), Some(c)), ""));
        let made = |spec| open(spec).lines().filter(|x| x.contains("split")).map(str::to_string).collect::<Vec<_>>();
        assert_eq!(made("k/c"), vec!["\tset p1 to split t direction down", "\tset i1 to split p1 direction down"]);
        assert_eq!(made("ck"), vec!["\tset p1 to split t direction left", "\tset i0 to split p1 direction down"]);
        assert!(!open("ck").contains("perform"));
        assert_eq!(focus_script("A\"1"), format!("tell application \"Ghostty\"\n{}\tfocus t\nend tell\n", ghostty::find("id", "A\"1")));
        assert!(focus_script("A\"1").contains("whose id is \"A\\\"1\""));
        let s = close_script(&["a".into(), "b".into()]);
        assert_eq!(s.matches("\ttry\n").count(), 4);
        assert!(s.ends_with("\tclose t\n\tend try\nend tell\n") && s.contains("whose id is \"b\""), "{s}");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
    }

    /// What is typed in the cells once they are made.
    #[test]
    fn starting() {
        let l = parse(DEFAULT).unwrap();
        let ids: Vec<(String, Option<String>)> = (0..7).map(|i| (format!("T{i}"), l.cells[i].has_input().then(|| format!("I{i}")))).collect();
        let none = BTreeMap::new();
        let v = starts(&l, &ids, &["claude".into()], &none, Path::new("/bin/ki ri"), Path::new("/tmp/s.sock"));
        let text = |id: &str| v.iter().find(|x| x.0 == id).map(|x| x.1.clone());
        assert_eq!(text("T0"), Some(ghostty::line("KIRI_CELL=1 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude")));
        assert_eq!(text("I3"), Some(ghostty::line("exec env KIRI_CELL=4 '/bin/ki ri' --input-for 'T3' --socket '/tmp/s.sock'")));
        assert_eq!(text("T4"), None);
        assert_eq!(text("T5"), Some(ghostty::line("exec '/bin/ki ri' --status --socket '/tmp/s.sock'")));
        assert_eq!(text("T6"), Some(ghostty::line("KIRI_CELL=L KIRI_ROLE=lookout CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --agent kiri:kiri-lookout")));
        assert_eq!(text("I6"), Some(ghostty::line("exec env KIRI_CELL=L '/bin/ki ri' --input-for 'T6' --socket '/tmp/s.sock'")));
        // Shells: nothing typed in the agents' cells nor the lookout's.
        let v = starts(&l, &ids, &[], &none, Path::new("k"), Path::new("s"));
        assert!(!v.iter().any(|x| x.0 == "T0" || x.0 == "T6"));
        assert!(v.iter().any(|x| x.0 == "I6"));
        // 'gridagents' (#166): in turn, the last again; the lookout stays Claude Code's.
        let a: Vec<String> = agents("claude, ~/bin/agy --mode plan").unwrap();
        let v = starts(&l, &ids, &a, &none, Path::new("k"), Path::new("s"));
        let text = |id: &str| v.iter().find(|x| x.0 == id).map(|x| x.1.clone());
        assert_eq!(text("T0"), Some(ghostty::line("KIRI_CELL=1 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude")));
        assert_eq!(text("T1"), Some(ghostty::line("KIRI_CELL=2 KIRI_AGENT=agy ~/bin/agy --mode plan")));
        assert_eq!(text("T3"), Some(ghostty::line("KIRI_CELL=4 KIRI_AGENT=agy ~/bin/agy --mode plan")));
        assert_eq!(text("T6"), Some(ghostty::line("KIRI_CELL=L KIRI_ROLE=lookout CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --agent kiri:kiri-lookout")));
        assert_eq!(agents("claude,,agy"), Err("a command is empty".into()));
        assert_eq!(agent_line("FOO=1 agy", None), "FOO=1 agy");
        // #224: Claude Code as before its fullscreen renderer, unless the command says otherwise.
        assert_eq!(agent_line("/opt/bin/claude --model haiku", None), "KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 /opt/bin/claude --model haiku");
        assert_eq!(agent_line("CLAUDE_CODE_NO_FLICKER=1 claude", None), "CLAUDE_CODE_NO_FLICKER=1 claude");
        // The conversations of the grid before: Claude Code's go on, others start anew.
        let r = |a: &str, s: &str| Resume { agent: a.into(), session: s.into(), transcript: None };
        let resume = BTreeMap::from([("1".to_string(), r("claude", "s-1")), ("2".into(), r("agy", "s-2")), ("L".into(), r("claude", "it's"))]);
        let v = starts(&l, &ids, &a, &resume, Path::new("k"), Path::new("s"));
        let text = |id: &str| v.iter().find(|x| x.0 == id).map(|x| x.1.clone());
        assert_eq!(text("T0"), Some(ghostty::line("KIRI_CELL=1 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --resume 's-1'")));
        assert_eq!(text("T1"), Some(ghostty::line("KIRI_CELL=2 KIRI_AGENT=agy ~/bin/agy --mode plan")));
        assert_eq!(text("T6"), Some(ghostty::line("KIRI_CELL=L KIRI_ROLE=lookout CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --agent kiri:kiri-lookout --resume 'it'\\''s'")));
        assert_eq!(resumed("CLAUDE_CODE_NO_FLICKER=1 /opt/claude --model haiku", &r("claude", "x")).as_deref(), Some("CLAUDE_CODE_NO_FLICKER=1 /opt/claude --model haiku --resume 'x'"));
        assert_eq!(resumed("agy", &r("claude", "x")), None);
        // Its file of the conversation not there (never given a prompt, cleaned up): anew.
        let file = std::env::temp_dir().join(format!("kiri-transcript-{}.jsonl", std::process::id()));
        let kept = Resume { transcript: Some(file.display().to_string()), ..r("claude", "x") };
        assert_eq!(resumed("claude", &kept), None);
        let resume = BTreeMap::from([("L".to_string(), kept.clone())]);
        let v = starts(&l, &ids, &a, &resume, Path::new("k"), Path::new("s"));
        let text = |id: &str| v.iter().find(|x| x.0 == id).map(|x| x.1.clone());
        assert_eq!(text("T6"), Some(ghostty::line("KIRI_CELL=L KIRI_ROLE=lookout CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --agent kiri:kiri-lookout")));
        std::fs::write(&file, "{}\n").unwrap();
        assert_eq!(resumed("claude", &kept).as_deref(), Some("claude --resume 'x'"));
        std::fs::remove_file(&file).unwrap();
    }

    /// The record of the conversations (`.kiri/grid.json`): written as the
    /// hooks tell, read when the grid is made again, kept when kiri quits,
    /// gone with `:GhosttyGridClose`.
    #[test]
    fn resume_record() {
        let dir = tmp("resume");
        let mut e = editor(&dir);
        let record = dir.join(".kiri").join("grid.json");
        e.ghostty.grid.record = Some(record.clone());
        e.socket = Some("/tmp/k.sock".into());
        e.run_ex("nmap <Space>c <Plug>(kiri-grid-agents)");
        e.run_ex("nmap <Space>t <Plug>(kiri-grid-shell)");
        e.feed_str("<Space>c");
        assert!(sent(&dir).contains("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude\" to t"));
        assert!(!sent(&dir).contains("--resume"));
        let r = |a: &str, s: &str| Some(Resume { agent: a.into(), session: s.into(), transcript: None });
        session(&mut e, "1", r("claude", "s-1"));
        session(&mut e, "3", r("claude", "s-3"));
        told(&mut e, "L", r("claude", "s-L").unwrap(), true);
        // In the lookout's cell, a Claude Code that is no lookout (started by hand) is not recorded.
        told(&mut e, "L", r("claude", "s-plain").unwrap(), false);
        told(&mut e, "3", r("claude", "s-3").unwrap(), false);
        // Not a cell with an agent.
        session(&mut e, "S", r("claude", "s-S"));
        session(&mut e, "9", r("claude", "s-9"));
        // `/clear`: one ends, another starts; `/exit`: it ends.
        session(&mut e, "1", None);
        session(&mut e, "1", r("claude", "s-1b"));
        session(&mut e, "3", None);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap();
        assert_eq!(v, json!({"cells": {"1": {"agent": "claude", "session_id": "s-1b"}, "L": {"agent": "claude", "session_id": "s-L"}}}));
        // kiri quits: kept; the next grid goes on with them.
        ghostty::quit(&mut e);
        assert!(record.exists());
        e.feed_str("<Space>c");
        let s = sent(&dir);
        assert!(s.contains("\tinput text \"KIRI_CELL=1 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --resume 's-1b'\" to t\n"), "{s}");
        assert!(s.contains("\tinput text \"KIRI_CELL=2 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude\" to t\n"), "{s}");
        assert!(s.contains("claude --agent kiri:kiri-lookout --resume 's-L'\" to t\n"), "{s}");
        // A grid of shells leaves it as it is.
        ghostty::quit(&mut e);
        e.feed_str("<Space>t");
        session(&mut e, "1", None);
        assert_eq!(e.exec_ex("GhosttyGridClose"), Ok(()));
        assert_eq!(read_record(&record).len(), 2);
        // 'nogridresume': anew, and the record follows the new ones.
        e.run_ex("set nogridresume");
        e.feed_str("<Space>c");
        assert_eq!(sent(&dir).matches("--resume 's-1b'").count(), 1);
        session(&mut e, "2", r("claude", "s-2"));
        assert_eq!(read_record(&record).keys().collect::<Vec<_>>(), ["2"]);
        // `:GhosttyGridClose`: gone.
        assert_eq!(e.exec_ex("GhosttyGridClose"), Ok(()));
        assert!(!record.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `:Agent {cell} {command}` and `:Agents` (#245): the agent put in a
    /// cell in place of what runs there, whose conversation is kept back and
    /// offered again; the services with the arguments given last.
    #[test]
    fn placing() {
        let dir = tmp("place");
        let mut e = editor(&dir);
        let record = dir.join(".kiri").join("grid.json");
        e.ghostty.grid.record = Some(record.clone());
        e.socket = Some("/tmp/k.sock".into());
        assert_eq!(e.exec_ex("Agent 3 claude"), Err("no Ghostty grid is open: :Agent {cell} puts an agent in one of its cells".into()));
        e.run_ex("nmap <Space>c <Plug>(kiri-grid-agents)");
        e.run_ex("nmap <Space>a <Plug>(kiri-agents)");
        e.feed_str("<Space>c");
        let r = |a: &str, s: &str| Some(Resume { agent: a.into(), session: s.into(), transcript: None });
        session(&mut e, "1", r("claude", "s-1"));
        session(&mut e, "3", r("claude", "s-3"));
        assert_eq!(e.exec_ex("Agent 5 claude"), Err("5 is not an agent's cell of the Ghostty grid".into()));
        assert_eq!(e.exec_ex("Agents x"), Err("Agents: takes no argument".into()));
        // In cell 3: what ran there stopped, the line in its shell, the focus to its input line.
        let n = sent(&dir).len();
        assert_eq!(e.exec_ex("Agent 3 claude --model haiku"), Ok(()));
        let typed = "KIRI_CELL=3 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --model haiku";
        assert_eq!(sent(&dir)[n..], format!("----\n{}", place_script("A3", Some("I3"), typed)));
        let s = place_script("A3", Some("I3"), typed);
        assert!(s.contains("\tset p to tty of t\nend tell\ndo shell script \"sh -c \" & quoted form of \"t=${0#/dev/}\\ni=0\\n"), "{s}");
        assert!(s.ends_with(&format!("{}{}", ghostty::send_script("A3", &ghostty::line(typed)), focus_script("I3"))), "{s}");
        // Its conversation kept back; the cell's record waits for the new one.
        let back = read_back(&record);
        assert_eq!((back.len(), back[0].resume.session.as_str(), back[0].cmd.as_str(), back[0].cell.as_str()), (1, "s-3", "claude", "3"));
        assert_eq!(read_record(&record).keys().collect::<Vec<_>>(), ["1"]);
        session(&mut e, "3", r("claude", "s-new"));
        // The one stopped ends after: the new one's record stays.
        ended(&mut e, "3", Some("s-3"));
        assert_eq!(read_record(&record).get("3"), r("claude", "s-new").as_ref());
        ended(&mut e, "3", Some("s-new"));
        assert_eq!(read_record(&record).get("3"), None);
        // `:Agents`: the services, Claude Code with the arguments of last time, the conversation kept back.
        e.feed_str("<Space>a");
        let items = e.popup.as_ref().unwrap().items.clone();
        assert_eq!(items, ["Claude Code  claude --model haiku", "Antigravity  agy", "Codex CLI  codex", "back  claude of cell 3, just now"]);
        // Then the cell, saying what runs there and whether it is kept back.
        e.feed_str("back<CR>");
        let p = e.popup.as_ref().unwrap();
        assert_eq!((p.title.as_str(), p.items.clone()), ("Cell", vec!["1  claude  (kept back)".to_string(), "2  claude".into(), "3  claude --model haiku".into(), "4  claude".into()]));
        e.feed_str("<C-n><CR>");
        assert_eq!((e.mode, e.cmdline.as_str(), e.popup.is_none()), (Mode::Command, "Agent 2 claude --resume 's-3'", true));
        e.feed_str("<CR>");
        assert!(sent(&dir).contains("\tinput text \"KIRI_CELL=2 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --resume 's-3'\" to t\n"));
        // Gone on with: not kept back any more.
        assert_eq!(read_back(&record), []);
        assert_eq!(e.ghostty.grid.table.as_ref().unwrap().cmds["2"], "claude");
        // Put back again: as the command it was started with.
        session(&mut e, "2", r("claude", "s-3"));
        assert_eq!(e.exec_ex("Agent 2 agy"), Ok(()));
        assert_eq!(read_back(&record)[0].cmd, "claude");
        // An agent that cannot go on is only stopped.
        assert_eq!(e.exec_ex("Agent 2 codex"), Ok(()));
        assert_eq!(read_back(&record).len(), 1);
        // Without a grid: no cell asked; `:GhosttyGridClose` takes the kept ones too.
        assert_eq!(e.exec_ex("GhosttyGridClose"), Ok(()));
        assert!(!record.exists());
        e.feed_str("<Space>a<CR>");
        assert_eq!((e.mode, e.cmdline.as_str()), (Mode::Command, "Agent claude --model haiku"));
        e.feed_str("<Esc>");
        assert_eq!(resume_id("claude --model x --resume 'a-b'").as_deref(), Some("a-b"));
        assert_eq!(without_resume("claude --resume 'a' --model x"), "claude --model x");
        assert_eq!(ago(59), "just now");
        assert_eq!(ago(7200), "2 h ago");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The moves of the issue, in the default grid.
    #[test]
    fn moves() {
        let l = parse(DEFAULT).unwrap();
        let c = &l.cells;
        let to = |from: usize, dir, along| step(c, from, dir, along).map(|i| c[i].label.as_str());
        // The editing area: up to the cell above the cursor; right past the
        // status cell to the lookout's.
        assert_eq!(to(4, 'k', 0.3), Some("1"));
        assert_eq!(to(4, 'k', 1.7), Some("2"));
        assert_eq!(to(4, 'l', 1.5), Some("L"));
        assert_eq!(to(4, 'h', 1.5), None);
        assert_eq!(to(4, 'j', 1.5), None);
        // Input 1: right to input 2, down to the editing area, not up.
        assert_eq!(to(0, 'l', 0.5), Some("2"));
        assert_eq!(to(0, 'j', 0.5), Some("K"));
        assert_eq!(to(0, 'k', 0.5), None);
        // Input 4 down to the lookout's; input 3 down stays (only the status
        // cell below); the lookout's up to 4 and left past the status to kiri.
        assert_eq!(to(3, 'j', 3.5), Some("L"));
        assert_eq!(to(2, 'j', 2.5), None);
        assert_eq!(to(6, 'k', 3.5), Some("4"));
        assert_eq!(to(6, 'h', 1.5), Some("K"));
    }

    /// An editor whose `osascript` is a stand-in: it logs each script and
    /// prints the ids of the default grid for the one that makes it.
    fn editor(dir: &Path) -> Editor {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        let fake = dir.join("osascript");
        let d = dir.display();
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\ns=$(cat)\nprintf -- '----\\n%s\\n' \"$s\" >> '{d}/log'\n\
                 case \"$s\" in *'direction up'*) printf 'A1\\tI1\\nA2\\tI2\\nA3\\tI3\\nA4\\tI4\\nK\\nS\\nL\\tIL\\n' ;; *) echo term-1 ;; esac\n"
            ),
        )
        .unwrap();
        let mut perm = std::fs::metadata(&fake).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
        std::fs::set_permissions(&fake, perm).unwrap();
        let mut e = Editor::new();
        e.regs.no_clipboard = true;
        e.resize(40, 10);
        e.ghostty.term = Some("ghostty".into());
        e.ghostty.tty = Some("/dev/ttys999".into());
        e.ghostty.osascript = fake;
        e
    }

    fn sent(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("log")).unwrap_or_default()
    }

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kiri-grid-{name}-{}", std::process::id()))
    }

    /// Opening, moving, going back to the last input line, closing, and
    /// closing on quit.
    #[test]
    fn open_move_close() {
        let dir = tmp("open");
        let mut e = editor(&dir);
        e.run_ex("nmap <Space>c <Plug>(kiri-grid-claude)");
        e.feed_str("<Space>c");
        assert_eq!(e.msg, Some(("the Ghostty grid needs kiri to listen (--listen, :Listen): the kiris of its cells talk to it".into(), true)));
        assert_eq!(e.exec_ex("set ghosttygrid=ccc/kkk"), Err("E474: Invalid argument: ghosttygrid=ccc/kkk (Ghostty cannot make it: each split halves a part, through no cell)".into()));
        assert_eq!(e.set.ghosttygrid, DEFAULT);
        assert_eq!(e.exec_ex("set gridagents=claude,"), Err("E474: Invalid argument: gridagents=claude, (a command is empty)".into()));
        assert_eq!(e.set.gridagents, "claude");
        e.socket = Some("/tmp/k.sock".into());
        e.feed_str("<Space>c");
        let s = sent(&dir);
        assert_eq!(s.matches("direction up").count(), 1);
        assert!(s.contains("\tinput text \"KIRI_CELL=1 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude\" to t\n") && s.contains("--input-for 'A2' --socket '/tmp/k.sock'") && s.contains("--status --socket '/tmp/k.sock'"), "{s}");
        assert_eq!(rpc(&mut e, &json!({})).unwrap()["cells"][6], json!({"cell": "L", "kind": "lookout", "split": "L", "input": "IL"}));
        // Up from the editing area, the cursor on the left: input 1.
        e.feed_str("<C-w>k");
        assert!(sent(&dir).ends_with(&focus_script("I1")), "{}", sent(&dir));
        assert_eq!(e.mode, Mode::Normal);
        // An input line's kiri asks: input 1 to the right is input 2.
        assert_eq!(rpc(&mut e, &json!({"move": "l", "from": "A1"})).unwrap(), json!({"to": "2"}));
        assert!(sent(&dir).ends_with(&focus_script("I2")));
        assert_eq!(rpc(&mut e, &json!({"move": "k", "from": "A1"})).unwrap(), json!({"to": null}));
        assert_eq!(rpc(&mut e, &json!({"move": "j", "from": "A3", "x": 0.5})).unwrap(), json!({"to": null}));
        assert!(rpc(&mut e, &json!({"move": "x", "from": "A1"})).is_err());
        assert!(rpc(&mut e, &json!({"move": "j", "from": "nope"})).is_err());
        // An input line's command of tab pages: here, and the focus here.
        assert_eq!(rpc(&mut e, &json!({"ex": "tabnew", "from": "A3"})), Ok(json!({})));
        assert_eq!((e.tabs.len(), e.tab), (2, 1));
        assert!(sent(&dir).ends_with(&focus_script("K")));
        assert_eq!(rpc(&mut e, &json!({"ex": "tabnext 5", "from": "A3"})), Err("E16: Invalid range".into()));
        assert_eq!(e.exec_ex("tabclose"), Ok(()));
        // Again: to the input line last gone to, nothing made.
        e.feed_str("<Space>c");
        assert!(sent(&dir).ends_with(&focus_script("I3")));
        assert_eq!(rpc(&mut e, &json!({"move": "l", "from": "A1"})).unwrap(), json!({"to": "2"}));
        e.feed_str("<Space>c");
        assert!(sent(&dir).ends_with(&focus_script("I2")));
        assert_eq!(sent(&dir).matches("direction up").count(), 1);
        // Closed: every cell but kiri's, the input lines first.
        assert_eq!(e.exec_ex("GhosttyGridClose"), Ok(()));
        assert!(sent(&dir).ends_with(&close_script(&["I1", "I2", "I3", "I4", "IL", "A1", "A2", "A3", "A4", "S", "L"].map(String::from))));
        assert_eq!(e.exec_ex("GhosttyGridClose"), Err("no Ghostty grid is open".into()));
        assert_eq!(rpc(&mut e, &json!({})).unwrap(), json!({"open": false, "cells": []}));
        // No grid: the window keys are Vim's.
        let n = sent(&dir).len();
        e.feed_str("<C-w>k");
        assert_eq!(sent(&dir).len(), n);
        // Quitting closes it.
        e.feed_str(":nmap <Space>t <lt>Plug>(kiri-grid-shell)<CR><Space>t");
        assert_eq!((sent(&dir).matches("direction up").count(), sent(&dir).matches("claude\" to t").count()), (2, 4));
        ghostty::quit(&mut e);
        assert_eq!(sent(&dir).matches("\tclose t\n").count(), 22);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The grid belongs to its tab page (#119): in another, kiri's terminal
    /// is zoomed and `<C-w>k` at the edge goes to no hidden cell; a cell's
    /// `:tabnew` zooms too; closing the grid shows it again first.
    #[cfg(feature = "tabzoom")]
    #[test]
    fn other_tab_pages() {
        let dir = tmp("tabs");
        let mut e = editor(&dir);
        let zoom = crate::builtin::tabzoom::zoom_script("/dev/ttys999");
        let zooms = |d: &Path| sent(d).matches("toggle_split_zoom").count();
        e.socket = Some("/tmp/k.sock".into());
        e.run_ex("nmap <Space>c <Plug>(kiri-grid-claude)");
        e.feed_str("<Space>c:tabnew<CR>");
        assert!(sent(&dir).ends_with(&zoom), "{}", sent(&dir));
        let n = sent(&dir).len();
        e.feed_str("<C-w>k");
        assert_eq!((sent(&dir).len(), e.msg.clone()), (n, None));
        assert_eq!(rpc(&mut e, &json!({"move": "l", "from": "A1"})).unwrap(), json!({"to": null}));
        e.feed_str("gT<C-w>k");
        assert_eq!(zooms(&dir), 2);
        assert!(sent(&dir).ends_with(&format!("{zoom}----\n{}", focus_script("I1"))), "{}", sent(&dir));
        // A cell's `:tabnew`: zoomed before the focus comes here.
        assert_eq!(rpc(&mut e, &json!({"ex": "tabnew", "from": "A1"})), Ok(json!({})));
        assert!(sent(&dir).ends_with(&format!("{zoom}----\n{}", focus_script("K"))), "{}", sent(&dir));
        // Its key in another tab page: the grid is that one's, shown.
        e.feed_str("gT:tabnew<CR>");
        assert_eq!(zooms(&dir), 5);
        e.feed_str("<Space>c");
        assert!(sent(&dir).ends_with(&format!("{zoom}----\n{}", focus_script("I1"))), "{}", sent(&dir));
        assert_eq!((zooms(&dir), e.ghostty.zoom.on), (6, false));
        e.feed_str("gT");
        assert_eq!(zooms(&dir), 7);
        e.feed_str(":GhosttyGridClose<CR>");
        assert!(sent(&dir).ends_with(&format!("{zoom}----\n{}", close_script(&["I1", "I2", "I3", "I4", "IL", "A1", "A2", "A3", "A4", "S", "L"].map(String::from)))), "{}", sent(&dir));
        assert_eq!((zooms(&dir), e.ghostty.zoom.on), (8, false));
        e.feed_str("gt");
        assert_eq!(zooms(&dir), 8);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `kiri --input-for`: the one window is the input line, `<CR>` sends
    /// to the cell's split, `<C-w>` at the edge and the commands of tab
    /// pages ask the editing kiri, splits are refused.
    #[test]
    fn input_line_kiri() {
        let dir = tmp("input");
        let mut e = editor(&dir);
        let sock = dir.join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            let mut got = Vec::new();
            for line in BufReader::new(s).lines().map_while(Result::ok).take(4) {
                let v: Value = serde_json::from_str(&line).unwrap();
                writeln!(w, "{}", json!({"id": v["id"], "result": {"to": "K"}})).unwrap();
                got.push(v);
            }
            got
        });
        input_for(&mut e, "A3", Some(sock), Some("3".into()));
        assert_eq!((e.wins.len(), e.buf().display_name()), (1, "[input 3]".to_string()));
        e.feed_str("ifix it<CR><Esc>");
        assert!(sent(&dir).ends_with(&ghostty::send_script("A3", &ghostty::line("fix it"))), "{}", sent(&dir));
        assert!(!sent(&dir).contains("direction"));
        e.feed_str("<C-w>j");
        assert_eq!(e.msg, None);
        e.feed_str("<C-w>v");
        assert_eq!((e.wins.len(), e.msg.clone()), (1, Some(("the input line of a cell has one window: split in the editing kiri".into(), true))));
        e.feed_str(":-tabnew<CR>2gt");
        assert_eq!((e.tabs.len(), e.msg.clone()), (1, None));
        let got = server.join().unwrap();
        assert_eq!(got[0]["params"], json!({"name": "input 3", "role": "viewer"}));
        assert_eq!((got[1]["method"].clone(), got[1]["params"]["move"].clone(), got[1]["params"]["from"].clone()), (json!("grid"), json!("j"), json!("A3")));
        assert_eq!((got[2]["params"].clone(), got[3]["params"].clone()), (json!({"ex": "-tabnew", "from": "A3"}), json!({"ex": "tabnext 2", "from": "A3"})));
        // The editing kiri gone: said, and nothing else. A kiri that ends
        // removes its socket; removed here too, as the listener's fd may
        // live on a moment in a child another test is starting (a fork
        // before its exec), where connecting again would get through (CI,
        // 2026-12-23: "does not answer: Broken pipe").
        std::fs::remove_file(dir.join("s.sock")).unwrap();
        e.feed_str("<C-w>j");
        assert!(e.msg.as_ref().is_some_and(|m| m.1 && m.0.contains("s.sock")), "{:?}", e.msg);
        // Quitting closes the cell's split.
        ghostty::quit(&mut e);
        assert!(sent(&dir).ends_with(&ghostty::close_script("A3")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
