//! Pictures in the terminal (#34): Ghostty and Kitty draw a PNG file where
//! kiri puts Unicode placeholders (the Kitty graphics protocol).
//!
//! A picture is a few blank lines of a buffer (under the "image:" line of
//! the Markdown preview, under the info lines of an image buffer). The
//! terminal gets the file by its path (`t=f`, `f=100`: kiri neither
//! decodes the PNG nor encodes it) and one virtual placement of it, `c` by
//! `r` cells (`U=1`); the renderer draws those lines as placeholder cells
//! (U+10EEEE with a row and a column diacritic) in the colour that is the
//! image's id. To the renderer a picture is only characters, so scrolling,
//! splits, popups over it and redrawing need nothing more.
//!
//! `prepare` runs before each frame (`main.rs`): it sends the pictures in
//! view that the terminal does not have yet, and deletes the ones out of
//! view, changed on disk, or of another size. Nothing is done at start-up,
//! nor without a screen, nor when 'imageprotocol' resolves to none; the
//! terminal is never asked anything.

use std::path::{Path, PathBuf};

use crate::buffer::Buffer;
use crate::builtin::imagefile::Format;
use crate::editor::Editor;
use crate::window::Rect;

/// The placeholder character.
const PLACEHOLDER: char = '\u{10EEEE}';

/// The diacritics that number the rows and the columns (Kitty's
/// rowcolumn-diacritics list): the k-th one is row or column k. A picture
/// is at most this many cells wide and high.
const DIACRITICS: [u32; 297] = [
    0x0305, 0x030D, 0x030E, 0x0310, 0x0312, 0x033D, 0x033E, 0x033F, 0x0346, 0x034A, 0x034B, 0x034C, 0x0350, 0x0351, 0x0352, 0x0357,
    0x035B, 0x0363, 0x0364, 0x0365, 0x0366, 0x0367, 0x0368, 0x0369, 0x036A, 0x036B, 0x036C, 0x036D, 0x036E, 0x036F, 0x0483, 0x0484,
    0x0485, 0x0486, 0x0487, 0x0592, 0x0593, 0x0594, 0x0595, 0x0597, 0x0598, 0x0599, 0x059C, 0x059D, 0x059E, 0x059F, 0x05A0, 0x05A1,
    0x05A8, 0x05A9, 0x05AB, 0x05AC, 0x05AF, 0x05C4, 0x0610, 0x0611, 0x0612, 0x0613, 0x0614, 0x0615, 0x0616, 0x0617, 0x0657, 0x0658,
    0x0659, 0x065A, 0x065B, 0x065D, 0x065E, 0x06D6, 0x06D7, 0x06D8, 0x06D9, 0x06DA, 0x06DB, 0x06DC, 0x06DF, 0x06E0, 0x06E1, 0x06E2,
    0x06E4, 0x06E7, 0x06E8, 0x06EB, 0x06EC, 0x0730, 0x0732, 0x0733, 0x0735, 0x0736, 0x073A, 0x073D, 0x073F, 0x0740, 0x0741, 0x0743,
    0x0745, 0x0747, 0x0749, 0x074A, 0x07EB, 0x07EC, 0x07ED, 0x07EE, 0x07EF, 0x07F0, 0x07F1, 0x07F3, 0x0816, 0x0817, 0x0818, 0x0819,
    0x081B, 0x081C, 0x081D, 0x081E, 0x081F, 0x0820, 0x0821, 0x0822, 0x0823, 0x0825, 0x0826, 0x0827, 0x0829, 0x082A, 0x082B, 0x082C,
    0x082D, 0x0951, 0x0953, 0x0954, 0x0F82, 0x0F83, 0x0F86, 0x0F87, 0x135D, 0x135E, 0x135F, 0x17DD, 0x193A, 0x1A17, 0x1A75, 0x1A76,
    0x1A77, 0x1A78, 0x1A79, 0x1A7A, 0x1A7B, 0x1A7C, 0x1B6B, 0x1B6D, 0x1B6E, 0x1B6F, 0x1B70, 0x1B71, 0x1B72, 0x1B73, 0x1CD0, 0x1CD1,
    0x1CD2, 0x1CDA, 0x1CDB, 0x1CE0, 0x1DC0, 0x1DC1, 0x1DC3, 0x1DC4, 0x1DC5, 0x1DC6, 0x1DC7, 0x1DC8, 0x1DC9, 0x1DCB, 0x1DCC, 0x1DD1,
    0x1DD2, 0x1DD3, 0x1DD4, 0x1DD5, 0x1DD6, 0x1DD7, 0x1DD8, 0x1DD9, 0x1DDA, 0x1DDB, 0x1DDC, 0x1DDD, 0x1DDE, 0x1DDF, 0x1DE0, 0x1DE1,
    0x1DE2, 0x1DE3, 0x1DE4, 0x1DE5, 0x1DE6, 0x1DFE, 0x20D0, 0x20D1, 0x20D4, 0x20D5, 0x20D6, 0x20D7, 0x20DB, 0x20DC, 0x20E1, 0x20E7,
    0x20E9, 0x20F0, 0x2CEF, 0x2CF0, 0x2CF1, 0x2DE0, 0x2DE1, 0x2DE2, 0x2DE3, 0x2DE4, 0x2DE5, 0x2DE6, 0x2DE7, 0x2DE8, 0x2DE9, 0x2DEA,
    0x2DEB, 0x2DEC, 0x2DED, 0x2DEE, 0x2DEF, 0x2DF0, 0x2DF1, 0x2DF2, 0x2DF3, 0x2DF4, 0x2DF5, 0x2DF6, 0x2DF7, 0x2DF8, 0x2DF9, 0x2DFA,
    0x2DFB, 0x2DFC, 0x2DFD, 0x2DFE, 0x2DFF, 0xA66F, 0xA67C, 0xA67D, 0xA6F0, 0xA6F1, 0xA8E0, 0xA8E1, 0xA8E2, 0xA8E3, 0xA8E4, 0xA8E5,
    0xA8E6, 0xA8E7, 0xA8E8, 0xA8E9, 0xA8EA, 0xA8EB, 0xA8EC, 0xA8ED, 0xA8EE, 0xA8EF, 0xA8F0, 0xA8F1, 0xAAB0, 0xAAB2, 0xAAB3, 0xAAB7,
    0xAAB8, 0xAABE, 0xAABF, 0xAAC1, 0xFE20, 0xFE21, 0xFE22, 0xFE23, 0xFE24, 0xFE25, 0xFE26, 0x10A0F, 0x10A38, 0x1D185, 0x1D186, 0x1D187,
    0x1D188, 0x1D189, 0x1D1AA, 0x1D1AB, 0x1D1AC, 0x1D1AD, 0x1D242, 0x1D243, 0x1D244,
];

/// The most cells a picture takes across and down.
pub const MAX_CELLS: usize = DIACRITICS.len();

/// The image ids kiri uses: 1-255, so that the id is a colour of the 256
/// (`38;5;id`), which reaches the terminal as it is with or without
/// 'termguicolors'.
const IDS: std::ops::RangeInclusive<u32> = 1..=255;

/// Whether 'imageprotocol' `opt` means the Kitty protocol: `kitty`, or
/// `auto` in Ghostty or Kitty (from the environment only).
pub fn kitty(opt: &str) -> bool {
    match opt {
        "kitty" => true,
        "auto" => {
            let var = |k| std::env::var(k).unwrap_or_default();
            from_env(&var("TERM_PROGRAM"), &var("TERM"), std::env::var_os("KITTY_WINDOW_ID").is_some())
        }
        _ => false,
    }
}

/// `auto`: Ghostty sets TERM_PROGRAM=ghostty and TERM=xterm-ghostty,
/// Kitty TERM=xterm-kitty and KITTY_WINDOW_ID. Anything else (Terminal.app,
/// VS Code, tmux) shows no pictures.
pub fn from_env(term_program: &str, term: &str, kitty_window: bool) -> bool {
    term_program.eq_ignore_ascii_case("ghostty") || term.contains("ghostty") || term.contains("kitty") || kitty_window
}

/// Pictures are drawn: there is a screen and 'imageprotocol' resolves to
/// kitty.
pub fn enabled(ed: &Editor) -> bool {
    ed.has_screen && kitty(&ed.set.imageprotocol)
}

/// The width and height of a PNG file, from its header; None for anything
/// else (the terminal takes PNG as it is, other formats would need
/// decoding).
pub fn png_size(path: &Path) -> Option<(u32, u32)> {
    use crate::builtin::imagefile::sniff;
    sniff(path).filter(|i| i.format == Format::Png)?.size
}

/// The size of a cell in pixels, from the terminal's window size (an
/// ioctl, no waiting); 10×20 when the terminal does not say.
pub fn cell_px() -> (u32, u32) {
    match crossterm::terminal::window_size() {
        Ok(s) if s.width > 0 && s.height > 0 && s.columns > 0 && s.rows > 0 => {
            ((s.width / s.columns).max(1) as u32, (s.height / s.rows).max(1) as u32)
        }
        _ => (10, 20),
    }
}

/// The cells a picture of `px` pixels takes, cells being `cell` pixels:
/// its own size, made smaller (keeping its shape) to fit in `max` cells.
pub fn fit(px: (u32, u32), cell: (u32, u32), max: (usize, usize)) -> (usize, usize) {
    let (mc, mr) = (max.0.min(MAX_CELLS), max.1.min(MAX_CELLS));
    if px.0 == 0 || px.1 == 0 || cell.0 == 0 || cell.1 == 0 || mc == 0 || mr == 0 {
        return (0, 0);
    }
    let (nc, nr) = (px.0 as f64 / cell.0 as f64, px.1 as f64 / cell.1 as f64);
    let s = (mc as f64 / nc).min(mr as f64 / nr).min(1.0);
    let up = |x: f64, m: usize| ((x * s - 1e-9).ceil() as usize).clamp(1, m);
    (up(nc, mc), up(nr, mr))
}

/// The cells PNG `path` takes as a picture, at most `max`: None when
/// pictures are not drawn or it is not a PNG. The previews and the image
/// buffer ask this when they make their lines (and the Mermaid diagrams
/// can, with the PNG they draw).
pub fn cells(ed: &Editor, path: &Path, max: (usize, usize)) -> Option<(usize, usize)> {
    if !enabled(ed) {
        return None;
    }
    let c = fit(png_size(path)?, cell_px(), max);
    (c.0 > 0 && c.1 > 0).then_some(c)
}

/// A picture in a buffer: lines `line..line + rows` show PNG `path`,
/// `cols` cells wide (lines past the end of the buffer: the window's rows
/// under its text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub line: usize,
    pub path: PathBuf,
    pub cols: usize,
    pub rows: usize,
}

/// The pictures of buffer `b` in window `win` of `r`, from the features that
/// make them: the lines of the Markdown preview, and an image buffer's
/// rows under its text (as large as the window lets them be).
fn sources(ed: &Editor, win: usize, b: &Buffer, r: Rect) -> Vec<Picture> {
    let mut v = Vec::new();
    #[cfg(feature = "preview")]
    if let Some(d) = crate::builtin::preview::doc(ed, b.id) {
        v.extend(d.pictures.iter().map(|(line, path, cols, rows)| Picture { line: *line, path: path.clone(), cols: *cols, rows: *rows }));
    }
    let png = b.image.as_ref().filter(|i| i.info.format == Format::Png).and_then(|i| i.info.size);
    if let (Some(size), Some(path)) = (png, &b.path) {
        let n = b.line_count();
        let w = r.text_w().saturating_sub(crate::window::gutter_width(b, &ed.set, ed.wins[ed.win_idx(win)].fold_width()));
        let (cols, rows) = fit(size, cell_px(), (w, r.text_h().saturating_sub(n)));
        if cols > 0 && rows > 0 {
            v.push(Picture { line: n, path: path.clone(), cols, rows });
        }
    }
    v
}

/// A picture the terminal has: its id, file, size in cells, and the file's
/// time and length when it was sent.
struct Sent {
    id: u32,
    path: PathBuf,
    cols: usize,
    rows: usize,
    stamp: Stamp,
}

type Stamp = Option<(std::time::SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The pictures sent to the terminal (`Editor::pictures`).
#[derive(Default)]
pub struct Pictures {
    sent: Vec<Sent>,
}

/// A picture to draw: its lines, its width and its image id.
pub struct Placed {
    pub line: usize,
    pub rows: usize,
    pub cols: usize,
    pub id: u32,
}

impl Placed {
    /// The row of the picture line `l` shows.
    pub fn row(&self, l: usize) -> Option<usize> {
        (self.line <= l && l < self.line + self.rows).then(|| l - self.line)
    }
}

/// The pictures of buffer `b` in window `win` of `r` the terminal has, for
/// the renderer (empty when nothing was sent: then the lines stay as they
/// are).
pub fn placed(ed: &Editor, win: usize, b: &Buffer, r: Rect) -> Vec<Placed> {
    if ed.pictures.sent.is_empty() {
        return Vec::new();
    }
    sources(ed, win, b, r)
        .into_iter()
        .filter_map(|p| {
            let s = ed.pictures.sent.iter().find(|s| s.path == p.path && s.cols == p.cols && s.rows == p.rows)?;
            Some(Placed { line: p.line, rows: p.rows, cols: p.cols, id: s.id })
        })
        .collect()
}

/// The placeholder cell of row `row`, column `col` of a picture: both
/// numbered, so that a cell needs no other one (a popup may cover the
/// cells to its left).
pub fn cell(row: usize, col: usize) -> String {
    let d = |k: usize| char::from_u32(DIACRITICS[k.min(MAX_CELLS - 1)]).unwrap_or('\u{305}');
    [PLACEHOLDER, d(row), d(col)].into_iter().collect()
}

/// The colour of the cells of image `id`.
pub fn color(id: u32) -> crossterm::style::Color {
    crossterm::style::Color::AnsiValue(id as u8)
}

/// An Application Programming Command of the graphics protocol. `q=2`:
/// the terminal answers nothing (an answer would come in as keys).
fn apc(keys: &str, payload: &str) -> String {
    if payload.is_empty() {
        format!("\x1b_G{keys},q=2\x1b\\")
    } else {
        format!("\x1b_G{keys},q=2;{payload}\x1b\\")
    }
}

/// Send PNG `path` as image `id`, and put a virtual placement of it,
/// `cols` by `rows` cells, for the placeholders.
pub fn transmit(id: u32, path: &Path, cols: usize, rows: usize) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut s = apc(&format!("a=t,t=f,f=100,i={id}"), &base64(path.to_string_lossy().as_bytes()));
    s.push_str(&apc(&format!("a=p,U=1,i={id},c={cols},r={rows}"), ""));
    s
}

/// Delete image `id`, its placements and its data.
pub fn delete(id: u32) -> String {
    apc(&format!("a=d,d=I,i={id}"), "")
}

fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |a, (k, &x)| a | (x as u32) << (16 - 8 * k));
        for k in 0..4 {
            s.push(if k <= c.len() { A[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// Before a frame: what to write to the terminal so that it has the
/// pictures in view in the windows of this tab page, and no others.
pub fn prepare(ed: &mut Editor) -> String {
    let mut want: Vec<Picture> = Vec::new();
    if enabled(ed) {
        for (win, r) in ed.rects() {
            let (bi, view) = ed.win_state(win);
            let (top, bot) = (view.top, view.top + r.text_h());
            for p in sources(ed, win, &ed.bufs[bi], r) {
                if p.line < bot && p.line + p.rows > top && !want.contains(&p) {
                    want.push(p);
                }
            }
        }
    }
    if want.is_empty() && ed.pictures.sent.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let stamps: Vec<Stamp> = want.iter().map(|p| stamp(&p.path)).collect();
    ed.pictures.sent.retain(|s| {
        let keep = want.iter().zip(&stamps).any(|(p, st)| p.path == s.path && p.cols == s.cols && p.rows == s.rows && *st == s.stamp && st.is_some());
        if !keep {
            out.push_str(&delete(s.id));
        }
        keep
    });
    for (p, st) in want.into_iter().zip(stamps) {
        let sent = &ed.pictures.sent;
        if st.is_none() || sent.iter().any(|s| s.path == p.path && s.cols == p.cols && s.rows == p.rows) {
            continue;
        }
        let Some(id) = IDS.clone().find(|i| sent.iter().all(|s| s.id != *i)) else { break };
        out.push_str(&transmit(id, &p.path, p.cols, p.rows));
        ed.pictures.sent.push(Sent { id, path: p.path, cols: p.cols, rows: p.rows, stamp: st });
    }
    out
}

/// On quit: delete every picture sent.
pub fn quit(ed: &mut Editor) -> String {
    ed.pictures.sent.drain(..).map(|s| delete(s.id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG header of `w`×`h` (the terminal reads the rest; kiri does not).
    fn png(path: &Path, w: u32, h: u32) {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0]);
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn diacritics_combine() {
        use unicode_width::UnicodeWidthChar;
        for &d in &DIACRITICS {
            let c = char::from_u32(d).unwrap();
            assert_eq!(c.width(), Some(0), "{d:04X}");
        }
        let mut s = DIACRITICS.to_vec();
        s.dedup();
        assert_eq!(s.len(), 297);
        assert!(DIACRITICS.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(cell(0, 2), "\u{10EEEE}\u{305}\u{30E}");
    }

    #[test]
    fn environment() {
        assert!(from_env("ghostty", "xterm-ghostty", false));
        assert!(from_env("", "xterm-kitty", false));
        assert!(from_env("", "xterm-256color", true));
        assert!(!from_env("Apple_Terminal", "xterm-256color", false));
        assert!(!from_env("vscode", "xterm-256color", false));
        assert!(!from_env("tmux", "screen-256color", false));
        assert!(kitty("kitty") && !kitty("none"));
    }

    #[test]
    fn fits() {
        // Its own size when it fits, rounded up.
        assert_eq!(fit((95, 41), (10, 20), (80, 20)), (10, 3));
        // Narrower: the shape kept.
        assert_eq!(fit((1600, 800), (10, 20), (80, 40)), (80, 20));
        // Lower.
        assert_eq!(fit((800, 1600), (10, 20), (80, 10)), (10, 10));
        assert_eq!(fit((1, 1), (10, 20), (80, 10)), (1, 1));
        assert_eq!(fit((5000, 5000), (1, 1), (1000, 1000)), (MAX_CELLS, MAX_CELLS));
        assert_eq!(fit((0, 10), (10, 20), (80, 10)), (0, 0));
    }

    #[test]
    fn escapes() {
        assert_eq!(base64(b"/a.png"), "L2EucG5n");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(
            transmit(7, Path::new("/t/a b.png"), 12, 3),
            "\x1b_Ga=t,t=f,f=100,i=7,q=2;L3QvYSBiLnBuZw==\x1b\\\x1b_Ga=p,U=1,i=7,c=12,r=3,q=2\x1b\\"
        );
        assert_eq!(delete(7), "\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
        assert_eq!(color(7), crossterm::style::Color::AnsiValue(7));
    }

    #[test]
    fn png_only() {
        let dir = std::env::temp_dir().join(format!("kiri-picture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        png(&dir.join("a.png"), 300, 2);
        std::fs::write(dir.join("b.gif"), b"GIF89a\x05\0\x04\0").unwrap();
        assert_eq!(png_size(&dir.join("a.png")), Some((300, 2)));
        assert_eq!(png_size(&dir.join("b.gif")), None);
        assert_eq!(png_size(&dir.join("none.png")), None);
        // Without a screen, nothing.
        let mut e = Editor::new();
        e.set.imageprotocol = "kitty".into();
        assert_eq!(cells(&e, &dir.join("a.png"), (80, 10)), None);
        e.has_screen = true;
        assert!(cells(&e, &dir.join("a.png"), (80, 10)).is_some());
        assert_eq!(cells(&e, &dir.join("b.gif"), (80, 10)), None);
        e.set.imageprotocol = "none".into();
        assert_eq!(cells(&e, &dir.join("a.png"), (80, 10)), None);
        assert_eq!(prepare(&mut e), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
