//! Fog (#41): `:Fog` puts all but the lines around the cursor (N above and
//! below it, its paragraph or the block of its indentation, as 'fogfocus'
//! says; #106), or the lines selected, in fog; `:FogOfWar`
//! puts in fog the lines not seen yet, and brings back the ones that
//! change after they were seen. A line is seen when the cursor of the
//! person's window has come near it on the screen (the lines `:Fog` would
//! leave clear there, as 'fogfocus' says), as a unit's sight clears the
//! fog of war in a game: what only scrolled into the window stays in fog
//! (2026-12-01; until then all the window showed was seen at once, so the
//! fog was never on the screen). `:Fog` draws with `KiriFog`,
//! `:FogOfWar` with `KiriFogOfWar` (#171, `mist`).
//!
//! What has been seen is kept per buffer (`Buffer::war`) as ranges of
//! lines that follow the edits (`Buffer::log_change`): a long file read
//! from top to bottom is one range.

use crate::buffer::Buffer;
use crate::editor::Editor;
use std::ops::Range;

/// What is in fog, for the whole editor.
#[derive(Default)]
pub struct Fogs {
    pub focus: Option<Focus>,
    /// `:FogOfWar` is on.
    pub war: bool,
}

/// What `:Fog` leaves clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// The cursor's line and this many lines above and below it (#106).
    Around(usize),
    /// The paragraph of the cursor (lines between blank ones).
    Paragraph,
    /// The block of the cursor's indentation, with the lines around it.
    Indent,
    /// Lines `first..=last` of buffer `buf` (an id), selected in Visual mode.
    Lines { buf: usize, first: usize, last: usize },
}

/// The lines of one buffer that have been on the screen, as sorted ranges
/// that neither overlap nor touch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen(Vec<Range<usize>>);

impl Seen {
    /// Lines `r` have been on the screen.
    pub fn add(&mut self, r: Range<usize>) {
        if r.is_empty() {
            return;
        }
        // The ranges that touch `r` merge with it.
        let a = self.0.partition_point(|x| x.end < r.start);
        let z = self.0.partition_point(|x| x.start <= r.end);
        let start = self.0.get(a).filter(|_| a < z).map_or(r.start, |x| x.start.min(r.start));
        let end = if a < z { self.0[z - 1].end.max(r.end) } else { r.end };
        self.0.splice(a..z, std::iter::once(start..end));
    }

    /// Lines `at..at + old` were replaced by `new` lines: those are unseen,
    /// and the lines after them move.
    pub fn changed(&mut self, at: usize, old: usize, new: usize) {
        let cut = at + old;
        let mut out = Vec::with_capacity(self.0.len() + 1);
        for r in self.0.drain(..) {
            if r.start < at {
                out.push(r.start..r.end.min(at));
            }
            let s = r.start.max(cut);
            if r.end > s {
                out.push(s - old + new..r.end - old + new);
            }
        }
        out.retain(|r| !r.is_empty());
        out.dedup_by(|b, a| {
            let touch = a.end >= b.start;
            if touch {
                a.end = a.end.max(b.end);
            }
            touch
        });
        self.0 = out;
    }

    pub fn has(&self, l: usize) -> bool {
        let i = self.0.partition_point(|r| r.end <= l);
        self.0.get(i).is_some_and(|r| r.start <= l)
    }

    /// The share of `n` lines seen, in percent.
    pub fn percent(&self, n: usize) -> usize {
        let seen: usize = self.0.iter().map(|r| r.end.min(n).saturating_sub(r.start)).sum();
        seen * 100 / n.max(1)
    }
}

/// The lines a change touched, for `Seen::changed`: chars from `start` to
/// `end` replaced by text ending at `new_end`; `lead`: the first line keeps
/// its text (lines inserted after its end). The last line keeps its text
/// when the change ends at its start on both sides (lines inserted before
/// it, or removed whole).
pub fn touched(start: (usize, usize), end: (usize, usize), new_end: (usize, usize), lead: bool) -> (usize, usize, usize) {
    let trail = !lead && end.1 == 0 && new_end.1 == 0 && (end.0 > start.0 || new_end.0 > start.0);
    let at = start.0 + lead as usize;
    let count = |last: usize| (last + 1 - trail as usize).saturating_sub(at);
    (at, count(end.0), count(new_end.0))
}

/// Whether line `l` is blank (empty or only white space).
fn blank(b: &Buffer, l: usize) -> bool {
    b.line_slice(l).chars().all(char::is_whitespace)
}

/// The indent of line `l` in cells, `None` if blank.
fn indent(b: &Buffer, l: usize, ts: usize) -> Option<usize> {
    let mut n = 0;
    for c in b.line_slice(l).chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += ts.max(1) - n % ts.max(1),
            c if c.is_whitespace() => {}
            _ => return Some(n),
        }
    }
    None
}

/// The lines `:Fog` leaves clear around line `cur`, looked for no further
/// than lines `lo..=hi` (what the window shows).
fn clear_lines(b: &Buffer, focus: Focus, cur: usize, lo: usize, hi: usize) -> (usize, usize) {
    let ok: Box<dyn Fn(usize) -> bool> = match focus {
        Focus::Lines { first, last, .. } => return (first, last),
        Focus::Around(n) => return (cur.saturating_sub(n), (cur + n).min(b.last_line())),
        Focus::Paragraph => {
            let empty = blank(b, cur);
            Box::new(move |l| blank(b, l) == empty)
        }
        Focus::Indent => {
            let ts = b.opt.tabstop;
            let below = (cur..=hi).find_map(|l| indent(b, l, ts));
            let ind = indent(b, cur, ts).or(below).unwrap_or(0);
            Box::new(move |l| indent(b, l, ts).is_none_or(|i| i >= ind))
        }
    };
    let (mut a, mut z) = (cur, cur);
    while a > lo && ok(a - 1) {
        a -= 1;
    }
    while z < hi && ok(z + 1) {
        z += 1;
    }
    if focus == Focus::Indent {
        // The line that opens the block and the one that closes it.
        (a.saturating_sub(1), z + 1)
    } else {
        (a, z)
    }
}

/// What a window draws in fog.
pub struct Shade<'a> {
    /// `:Fog`: the lines left clear.
    clear: Option<(usize, usize)>,
    /// `:FogOfWar`: the lines seen.
    seen: Option<&'a Seen>,
}

impl Shade<'_> {
    pub fn fogged(&self, l: usize) -> bool {
        self.kind(l).is_some()
    }

    /// Which fog line `l` is in (#171): not seen yet first, as it tells
    /// more than `:Fog`.
    pub fn kind(&self, l: usize) -> Option<crate::mist::Kind> {
        if self.seen.is_some_and(|s| !s.has(l)) {
            Some(crate::mist::Kind::War)
        } else if self.clear.is_some_and(|(a, z)| l < a || l > z) {
            Some(crate::mist::Kind::Focus)
        } else {
            None
        }
    }
}

/// The fog of a window showing `b` from line `top` on, `rows` high, with
/// the cursor on line `cur`. `None` when there is none.
pub fn shade<'a>(ed: &Editor, b: &'a Buffer, cur: usize, top: usize, rows: usize) -> Option<Shade<'a>> {
    let f = &ed.fogs;
    if f.focus.is_none() && !f.war {
        return None;
    }
    let last = b.last_line();
    let clear = f.focus.filter(|x| !matches!(x, Focus::Lines { buf, .. } if *buf != b.id));
    let clear = clear.map(|x| clear_lines(b, x, cur.min(last), top.min(cur), (top + rows).min(last).max(cur)));
    const NONE: &Seen = &Seen(Vec::new());
    let seen = f.war.then(|| b.war.as_ref().unwrap_or(NONE));
    Some(Shade { clear, seen })
}

/// For the status line: the share of the buffer seen, under `:FogOfWar`.
pub fn status(ed: &Editor, b: &Buffer) -> String {
    if !ed.fogs.war {
        return String::new();
    }
    format!(" [read {}%]", b.war.as_ref().map_or(0, |s| s.percent(b.line_count())))
}

/// After the person did something (a key, a paste): the lines near the
/// cursor of the active window, on its screen, have been seen (the ones
/// `:Fog` would leave clear, as 'fogfocus' says: 5 lines above and below
/// it by default). Called by the screen's loop only, so what agents change
/// stays in fog until the person's next key, and longer when it is away
/// from the cursor.
pub fn seen(ed: &mut Editor) {
    if !ed.fogs.war {
        return;
    }
    let id = ed.win;
    let Some(r) = ed.rects().into_iter().find_map(|(w, r)| (w == id).then_some(r)) else { return };
    let (bi, view) = ed.win_state(id);
    let b = &ed.bufs[bi];
    let (h, last) = (r.text_h(), b.last_line());
    let top = view.top.min(last);
    let mut end = top;
    if ed.set.wrap {
        let tw = r.text_w().saturating_sub(crate::window::gutter_width(b, &ed.set, ed.wins[ed.win_idx(id)].fold_width())).max(2);
        let mut used = 0;
        while end <= last && used < h {
            let rows = crate::wrap::rows(b, end, tw, b.opt.tabstop);
            used += if end == top { rows.saturating_sub(view.skip).max(1) } else { rows };
            end += 1;
        }
    } else {
        end = (top + h).min(last + 1);
    }
    // `:set` has checked 'fogfocus'.
    let focus = parse_focus(&ed.set.fogfocus).unwrap_or(Focus::Around(5));
    let cur = view.cursor.line.min(last);
    let (a, z) = clear_lines(b, focus, cur, top.min(cur), end.saturating_sub(1).max(cur));
    let seen = a.max(top)..(z + 1).min(end);
    ed.bufs[bi].war.get_or_insert_with(Seen::default).add(seen);
}

/// What `:Fog {arg}` and 'fogfocus' name: a number of lines (1 or more),
/// `paragraph` or `indent`.
pub fn parse_focus(arg: &str) -> Option<Focus> {
    match arg {
        "paragraph" => Some(Focus::Paragraph),
        "indent" => Some(Focus::Indent),
        _ => arg.parse().ok().filter(|&n| n > 0).map(Focus::Around),
    }
}

/// `:Fog [N|paragraph|indent]`, `:{range}Fog` and `:FogOfWar`.
pub fn ex(ed: &mut Editor, name: &str, range: Option<(usize, usize)>, arg: &str) -> Option<Result<(), String>> {
    match name {
        "Fog" => {
            let focus = match (range, arg) {
                (Some((first, last)), "") => Some(Focus::Lines { buf: ed.buf().id, first, last }),
                // `:set` has checked 'fogfocus'.
                (None, "") => Some(parse_focus(&ed.set.fogfocus).unwrap_or(Focus::Around(5))),
                (None, _) => parse_focus(arg),
                _ => None,
            };
            let Some(focus) = focus else {
                return Some(Err(format!("Fog: takes a range of lines, a number of lines, \"paragraph\" or \"indent\", not: {arg}")));
            };
            let again = ed.fogs.focus.is_some() && (arg.is_empty() || ed.fogs.focus == Some(focus)) && range.is_none();
            ed.fogs.focus = (!again).then_some(focus);
            let msg = if again { ed.set.humor("the fog lifts", "fog off") } else { ed.set.humor("the fog rolls in", "fog on") };
            ed.info(msg);
        }
        "FogOfWar" if range.is_none() && arg.is_empty() => {
            ed.fogs.war = !ed.fogs.war;
            if ed.fogs.war {
                ed.info(ed.set.humor("the fog of war rolls in", "fog of war on"));
            } else {
                let b = ed.buf();
                let left = 100 - b.war.as_ref().map_or(0, |s| s.percent(b.line_count()));
                let msg = if ed.set.humor { format!("the fog lifts; still in fog: {left}%") } else { format!("fog of war off ({left}% unread)") };
                for b in &mut ed.bufs {
                    b.war = None;
                }
                ed.info(msg);
            }
        }
        "FogOfWar" => return Some(Err("FogOfWar: takes no argument".into())),
        _ => return None,
    }
    Some(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(v: &[Range<usize>]) -> Seen {
        let mut s = Seen::default();
        for r in v {
            s.add(r.clone());
        }
        s
    }

    #[test]
    fn ranges_merge_and_follow_changes() {
        let mut s = seen(&[0..3, 10..12, 3..5, 20..30, 11..21]);
        assert_eq!(s.0, vec![0..5, 10..30]);
        assert!(s.has(4) && !s.has(5) && s.has(29) && !s.has(30));
        assert_eq!(s.percent(40), 62);
        // Line 2 changed in place; then two lines inserted before line 12.
        s.changed(2, 1, 1);
        assert_eq!(s.0, vec![0..2, 3..5, 10..30]);
        s.changed(12, 0, 2);
        assert_eq!(s.0, vec![0..2, 3..5, 10..12, 14..32]);
        // Lines 1..15 deleted: what was after them moves up.
        s.changed(1, 14, 0);
        assert_eq!(s.0, vec![0..18]);
    }

    #[test]
    fn touched_lines() {
        // `x` in line 3; `o` after line 3; `O` before it; `dd` of line 3.
        assert_eq!(touched((3, 1), (3, 2), (3, 1), false), (3, 1, 1));
        assert_eq!(touched((3, 4), (3, 4), (4, 2), true), (4, 0, 1));
        assert_eq!(touched((3, 0), (3, 0), (4, 0), false), (3, 0, 1));
        assert_eq!(touched((3, 0), (4, 0), (3, 0), false), (3, 1, 0));
    }

    fn ed(n: usize) -> Editor {
        let mut e = Editor::new();
        let lines: Vec<String> = (0..n).map(|i| format!("line {i}")).collect();
        e.bufs[0] = Buffer::from_text(&lines.join("\n"));
        e.resize(20, 6);
        e
    }

    fn pct(e: &Editor) -> usize {
        e.buf().war.as_ref().map_or(0, |s| s.percent(e.buf().line_count()))
    }

    #[test]
    fn scrolling_clears() {
        let mut e = ed(20);
        e.feed_str(":set nonu<CR>:FogOfWar<CR>");
        super::seen(&mut e);
        // 6 rows: 4 lines of text, the status line and the command line.
        assert_eq!(pct(&e), 20);
        assert!(super::status(&e, e.buf()).contains("[read 20%]"));
        e.feed_str("<C-f>");
        super::seen(&mut e);
        assert!(pct(&e) > 20);
        e.feed_str("G");
        super::seen(&mut e);
        assert!(e.buf().war.as_ref().unwrap().has(19));
        let left = 100 - pct(&e);
        assert!(left > 0);
        e.feed_str(":FogOfWar<CR>");
        assert!(e.buf().war.is_none());
        assert_eq!(e.msg.as_ref().unwrap().0, format!("the fog lifts; still in fog: {left}%"));
    }

    /// Only what the cursor came near is seen: lines that scroll into the
    /// window stay in fog until it does ('fogfocus', 5 lines by default).
    #[test]
    fn seen_near_the_cursor_only() {
        let mut e = ed(100);
        e.resize(30, 24);
        let has = |e: &Editor, l: usize| e.buf().war.as_ref().is_some_and(|s| s.has(l));
        e.feed_str(":set nonu<CR>:FogOfWar<CR>");
        super::seen(&mut e);
        assert!(has(&e, 0) && has(&e, 5) && !has(&e, 6) && !has(&e, 20));
        // The cursor goes down: what it passes is seen.
        e.feed_str("10j");
        super::seen(&mut e);
        assert!(has(&e, 15) && !has(&e, 16));
        // A page down: the cursor near its top, the rest of the page in fog
        // (22 lines of text: the window's last line is `top + 21`).
        e.feed_str("<C-f>");
        super::seen(&mut e);
        let (top, cur) = (e.buf().top, e.buf().cursor.line);
        assert!(cur + 6 < top + 21);
        assert!(has(&e, cur + 5) && !has(&e, cur + 6) && !has(&e, top + 21));
        // 'fogfocus' sets how far: the paragraph, here the whole window.
        e.feed_str(":set fogfocus=paragraph<CR>");
        super::seen(&mut e);
        assert!(has(&e, top + 21) && !has(&e, top + 22));
    }

    #[test]
    fn a_changed_line_goes_back_into_fog() {
        let mut e = ed(20);
        e.feed_str(":FogOfWar<CR>");
        super::seen(&mut e);
        assert!(e.buf().war.as_ref().unwrap().has(1));
        // From outside, as an agent: line 1 changes, line 0 gains a line
        // after it; the lines below move down one.
        e.external_edit_in(0, |b| {
            let at = b.text.line_to_char(1);
            b.replace(at..at + 4, "LINE");
            let at = b.text.line_to_char(1) - 1;
            b.insert(at, "\nnew");
        });
        let s = e.buf().war.as_ref().unwrap();
        assert_eq!((s.has(0), s.has(1), s.has(2), s.has(3)), (true, false, false, true));
        super::seen(&mut e);
        assert!(e.buf().war.as_ref().unwrap().has(1));
        // A change the person cannot see: the line is back in fog.
        e.feed_str("G");
        super::seen(&mut e);
        e.feed_str("gg");
        assert!(e.buf().war.as_ref().unwrap().has(20));
        e.feed_str(":$s/line/LINE/<CR>");
        assert!(!e.buf().war.as_ref().unwrap().has(20));
        assert!(e.buf().war.as_ref().unwrap().has(19));
    }

    #[test]
    fn around() {
        let mut e = ed(20);
        let fog = |e: &Editor| {
            let b = e.buf();
            let s = shade(e, b, b.cursor.line, 0, 20).unwrap();
            (0..20).filter(|&l| !s.fogged(l)).collect::<Vec<_>>()
        };
        // The default: 5 lines above and below, fewer at the ends.
        e.feed_str(":Fog<CR>");
        assert_eq!(e.fogs.focus, Some(Focus::Around(5)));
        assert_eq!(fog(&e), (0..=5).collect::<Vec<_>>());
        e.feed_str("10G");
        assert_eq!(fog(&e), (4..=14).collect::<Vec<_>>());
        e.feed_str("G");
        assert_eq!(fog(&e), (14..=19).collect::<Vec<_>>());
        // Off again; `:Fog 2` after `:Fog 2` too, and `:Fog` after `:Fog 5`.
        e.feed_str(":Fog<CR>");
        assert!(e.fogs.focus.is_none());
        e.feed_str("10G:Fog 2<CR>");
        assert_eq!(fog(&e), (7..=11).collect::<Vec<_>>());
        e.feed_str(":Fog 2<CR>");
        assert!(e.fogs.focus.is_none());
        e.feed_str(":Fog 5<CR>:Fog<CR>");
        assert!(e.fogs.focus.is_none());
        // Another way of clearing replaces it.
        e.feed_str(":Fog 1<CR>:Fog 3<CR>");
        assert_eq!(e.fogs.focus, Some(Focus::Around(3)));
        e.feed_str(":Fog<CR>");
        // 'fogfocus' picks the default.
        e.feed_str(":set fogfocus=paragraph<CR>:Fog<CR>");
        assert_eq!(e.fogs.focus, Some(Focus::Paragraph));
        e.feed_str(":Fog<CR>:set fogfocus=1<CR>:Fog<CR>");
        assert_eq!(fog(&e), vec![8, 9, 10]);
        for bad in ["Fog 0", "Fog -1", "Fog 2x", "set fogfocus=0", "set fogfocus=line", "set fogfocus="] {
            assert!(e.exec_ex(bad).is_err(), "{bad}");
        }
        assert_eq!(e.set.fogfocus, "1");
    }

    #[test]
    fn focus() {
        let mut e = ed(0);
        e.bufs[0] = Buffer::from_text("a\nb\n\nc\n  d\n    e\n\n    f\n  g\nh");
        e.feed_str(":set fogfocus=paragraph<CR>:Fog<CR>");
        let at = |e: &Editor, l| {
            let b = e.buf();
            shade(e, b, b.cursor.line, 0, 10).unwrap().fogged(l)
        };
        let fog = |e: &Editor| (0..10).filter(|&l| at(e, l)).collect::<Vec<_>>();
        assert_eq!(fog(&e), vec![2, 3, 4, 5, 6, 7, 8, 9]);
        // It follows the cursor.
        e.feed_str("4G");
        assert_eq!(fog(&e), vec![0, 1, 2, 6, 7, 8, 9]);
        e.feed_str(":Fog indent<CR>6G");
        assert_eq!(fog(&e), vec![0, 1, 2, 3, 9]);
        e.feed_str(":Fog indent<CR>");
        assert!(shade(&e, e.buf(), 0, 0, 10).is_none());
        e.feed_str("ggVj:Fog<CR>G");
        assert_eq!(fog(&e), vec![2, 3, 4, 5, 6, 7, 8, 9]);
        e.feed_str(":Fog<CR>");
        assert!(e.fogs.focus.is_none());
        assert!(e.exec_ex("Fog nowhere").is_err());
    }
}
