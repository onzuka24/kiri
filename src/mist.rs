//! Fog drawn as fog (#171). Which lines are in fog is decided elsewhere, as
//! before: the deep fog (`Buffer::fog_spans`), `:Fog` and `:FogOfWar`
//! (`fogofwar::shade`). Here is how they look, as 'fogstyle' says:
//!
//! - `flat`: the text in the fog's colour (the look before #171)
//! - `cells`: the same, and the fog's own colour behind the text in spots
//!   where it is thick (any terminal: Terminal.app's 256 colours). The
//!   spots are fixed to the text: they do not drift
//! - `image`: the text as it is, under a translucent picture of fog, one
//!   per window (Kitty's graphics protocol, placed above the text: Ghostty).
//!   The fog is thicker away from the clear lines and uneven, and drifts
//!   slowly while 'fogdrift' is on. The cursor, the selection, search
//!   matches and popups are holes in it
//!
//! Each fog has its group (`KiriFog` for `:Fog`, `KiriFogOfWar`,
//! `KiriDeepFog`): its foreground is the fog's colour (the text in it, or
//! the picture), its background the spots of `cells`. `auto` is `image` where pictures are shown ('imageprotocol',
//! #34), else `cells`. Nothing here runs while there is no fog on screen.

use std::fmt::Write as _;
use std::time::Instant;

use crossterm::style::Color;

use crate::builtin::highlight::Hl;
use crate::editor::Editor;
use crate::render::Style;

/// The fogs, as the frame keeps them (a cell's byte: the kind above, the
/// thickness below).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `:Fog`.
    Focus = 1,
    /// `:FogOfWar`.
    War = 2,
    /// The deep fog.
    Deep = 3,
}

impl Kind {
    pub fn hl(self) -> Hl {
        match self {
            Kind::Focus => Hl::KiriFog,
            Kind::War => Hl::KiriFogOfWar,
            Kind::Deep => Hl::KiriDeepFog,
        }
    }
}

/// How the fog is drawn: 'fogstyle' with `auto` and what the terminal can
/// do resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Flat,
    Cells,
    Image,
}

pub fn paint(ed: &Editor) -> Paint {
    match ed.set.fogstyle.as_str() {
        "flat" => Paint::Flat,
        "cells" => Paint::Cells,
        _ if pictures(ed) => Paint::Image,
        _ => Paint::Cells,
    }
}

/// The terminal shows Kitty's pictures (#34): there is a screen and
/// 'imageprotocol' says so.
fn pictures(ed: &Editor) -> bool {
    #[cfg(feature = "image")]
    return crate::builtin::picture::enabled(ed);
    #[cfg(not(feature = "image"))]
    {
        let _ = ed;
        false
    }
}

/// The thickest the fog gets: so many lines from a clear one.
pub const THICK: u8 = 3;

/// How thick the fog is on line `l` (1 … `THICK`): how far the nearest
/// clear line is, counted up to `THICK`. The lines past the ends of the
/// buffer (`last`) count as fogged.
pub fn thickness(fogged: impl Fn(usize) -> bool, l: usize, last: usize) -> u8 {
    for d in 1..THICK as usize {
        if l.checked_sub(d).is_some_and(|u| !fogged(u)) || (l + d <= last && !fogged(l + d)) {
            return d as u8;
        }
    }
    THICK
}

/// A look under fog for `flat`: the text in the fog's colour.
pub fn flat(st: Style, fog: Style) -> Style {
    st.over(Style { bg: None, ..fog })
}

/// A look under fog for `cells`: the text in the fog's colour, and where
/// the fog is thick, here and there, the fog's own colour behind it. The
/// spots are fixed to the text (`line`, `col`).
pub fn cell(st: Style, fog: Style, thick: u8, line: usize, col: usize) -> Style {
    let mut out = flat(st, fog);
    let v = f32::from(thick) / f32::from(THICK) * (0.55 + 0.45 * hash(col as i32, line as i32));
    if v > 0.62 {
        if let Some(bg) = fog.bg {
            out.bg = Some(bg);
        }
    }
    out
}

/// A cell's byte in the frame: the fog's kind and thickness (0: no fog).
pub fn byte(kind: Kind, thick: u8) -> u8 {
    (kind as u8) << 4 | thick.min(THICK)
}

/// The fog of a frame, for `image`: a byte a cell (`byte`), the windows'
/// text areas that have some, and the fogs' colours.
#[derive(Clone, Debug, PartialEq)]
pub struct Fog {
    pub cells: Vec<u8>,
    pub layers: Vec<Layer>,
    /// `KiriFog`, `KiriFogOfWar`, `KiriDeepFog`: their foreground as RGB.
    pub colors: [(u8, u8, u8); 3],
    pub drift: bool,
}

/// A window's text area with fog in it: one picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub win: usize,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Fog {
    pub fn new(w: usize, h: usize, colors: [(u8, u8, u8); 3], drift: bool) -> Fog {
        Fog { cells: vec![0; w * h], layers: Vec::new(), colors, drift }
    }

    /// The bytes of layer `l`, row by row.
    fn of(&self, l: &Layer, width: usize) -> Vec<u8> {
        (l.y..l.y + l.h).flat_map(|y| self.cells[y * width + l.x..y * width + l.x + l.w].iter().copied()).collect()
    }
}

/// A colour as RGB (the 256 colours as xterm draws them).
pub fn rgb(c: Color) -> (u8, u8, u8) {
    let ansi = |n: u8| -> (u8, u8, u8) {
        const BASIC: [(u8, u8, u8); 16] = [
            (0, 0, 0), (205, 0, 0), (0, 205, 0), (205, 205, 0), (0, 0, 238), (205, 0, 205), (0, 205, 205), (229, 229, 229),
            (127, 127, 127), (255, 0, 0), (0, 255, 0), (255, 255, 0), (92, 92, 255), (255, 0, 255), (0, 255, 255), (255, 255, 255),
        ];
        match n {
            0..=15 => BASIC[n as usize],
            16..=231 => {
                let v = |i: u8| if i == 0 { 0 } else { 55 + 40 * i };
                let i = n - 16;
                (v(i / 36), v(i / 6 % 6), v(i % 6))
            }
            _ => {
                let g = 8 + 10 * (n - 232);
                (g, g, g)
            }
        }
    };
    match c {
        Color::Rgb { r, g, b } => (r, g, b),
        Color::AnsiValue(n) => ansi(n),
        Color::Black => ansi(0),
        Color::DarkRed => ansi(1),
        Color::DarkGreen => ansi(2),
        Color::DarkYellow => ansi(3),
        Color::DarkBlue => ansi(4),
        Color::DarkMagenta => ansi(5),
        Color::DarkCyan => ansi(6),
        Color::Grey => ansi(7),
        Color::DarkGrey => ansi(8),
        Color::Red => ansi(9),
        Color::Green => ansi(10),
        Color::Yellow => ansi(11),
        Color::Blue => ansi(12),
        Color::Magenta => ansi(13),
        Color::Cyan => ansi(14),
        Color::White | Color::Reset => ansi(15),
    }
}

/// A number in 0..1 for a point of the grid.
fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

/// Value noise: the grid's numbers, smoothly between them.
fn value(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (xi, yi) = (xi as i32, yi as i32);
    let top = hash(xi, yi) + (hash(xi + 1, yi) - hash(xi, yi)) * sx;
    let bottom = hash(xi, yi + 1) + (hash(xi + 1, yi + 1) - hash(xi, yi + 1)) * sx;
    top + (bottom - top) * sy
}

/// Two octaves of it: uneven fog, 0..1.
pub fn noise(x: f32, y: f32) -> f32 {
    0.65 * value(x, y) + 0.35 * value(2.0 * x + 5.3, 2.0 * y + 1.7)
}

/// How opaque the fog may get (the text stays readable through it).
const CAP: f32 = 0.78;

/// The picture of a layer: `w` × `2h` pixels (a column a cell, two rows a
/// cell), RGBA, `t` seconds into the drift.
pub fn pixels(cells: &[u8], w: usize, h: usize, colors: &[(u8, u8, u8); 3], t: f32) -> Vec<u8> {
    let mut px = vec![0u8; w * h * 2 * 4];
    for y in 0..h * 2 {
        for x in 0..w {
            let b = cells[(y / 2) * w + x];
            let (kind, thick) = (b >> 4, b & 15);
            if kind == 0 || thick == 0 {
                continue;
            }
            let base = [0.0, 0.42, 0.72, 1.0][thick.min(THICK) as usize];
            let n = noise(x as f32 * 0.09 + t * 0.35, y as f32 * 0.11 + t * 0.08);
            let a = (base * (0.3 + 0.7 * n) * CAP * 255.0) as u8;
            let (r, g, bl) = colors[(kind as usize - 1).min(2)];
            px[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[r, g, bl, a]);
        }
    }
    px
}

/// The pictures' ids: out of the way of the placeholders' (1..=255, #34),
/// two a window, used in turn.
const BASE: u32 = 0x4b69_0000;

fn id(win: usize, flip: bool) -> u32 {
    BASE + (win as u32 % 0x8000) * 2 + u32::from(flip)
}

/// Send RGBA picture `px` (`w` × `h` pixels) as image `id`, in chunks.
pub fn transmit(id: u32, w: usize, h: usize, px: &[u8]) -> String {
    let data = crate::builtin::base64(px);
    let mut out = String::with_capacity(data.len() + data.len() / 4096 * 16 + 64);
    let chunks: Vec<&str> = data.as_bytes().chunks(4096).map(|c| std::str::from_utf8(c).unwrap_or("")).collect();
    for (k, c) in chunks.iter().enumerate() {
        let more = u8::from(k + 1 < chunks.len());
        if k == 0 {
            let _ = write!(out, "\x1b_Ga=t,f=32,s={w},v={h},i={id},q=2,m={more};{c}\x1b\\");
        } else {
            let _ = write!(out, "\x1b_Gm={more};{c}\x1b\\");
        }
    }
    out
}

/// Put image `id` at cell (`x`, `y`) over `cols` × `rows` cells, above the
/// text, the cursor left where it is.
pub fn place(id: u32, x: usize, y: usize, cols: usize, rows: usize) -> String {
    format!("\x1b[{};{}H\x1b_Ga=p,i={id},p=1,c={cols},r={rows},z=1,C=1,q=2\x1b\\", y + 1, x + 1)
}

/// Delete image `id` and its placement.
pub fn delete(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\")
}

/// The pictures on the terminal, a window each, and when the drift began.
#[derive(Default)]
pub struct Painter {
    shown: Vec<Shown>,
    start: Option<Instant>,
    drift: bool,
}

struct Shown {
    win: usize,
    id: u32,
    layer: Layer,
    cells: Vec<u8>,
}

impl Painter {
    /// What to write so that the terminal shows the fog of a frame (`fog`,
    /// on a screen `width` wide): a new picture for a window whose fog
    /// changed (or drifts, or after the screen was cleared: `full`), put
    /// before the old one is deleted (no flicker), and none for a window
    /// without fog.
    pub fn paint(&mut self, fog: Option<&Fog>, width: usize, full: bool) -> String {
        let mut out = String::new();
        let mut keep = Vec::new();
        self.drift = fog.is_some_and(|f| f.drift && !f.layers.is_empty());
        let t = if self.drift { self.start.get_or_insert_with(Instant::now).elapsed().as_secs_f32() } else { 0.0 };
        for l in fog.map_or(&[][..], |f| &f.layers) {
            let f = fog.expect("layers come with their fog");
            let cells = f.of(l, width);
            let old = self.shown.iter().position(|s| s.win == l.win);
            if let Some(i) = old.filter(|&i| !full && !f.drift && self.shown[i].layer == *l && self.shown[i].cells == cells) {
                keep.push(self.shown.remove(i));
                continue;
            }
            let old = old.map(|i| self.shown.remove(i));
            let id = id(l.win, old.as_ref().is_some_and(|s| s.id == id(l.win, false)));
            out.push_str(&transmit(id, l.w, l.h * 2, &pixels(&cells, l.w, l.h, &f.colors, t)));
            out.push_str(&place(id, l.x, l.y, l.w, l.h));
            if let Some(s) = old {
                out.push_str(&delete(s.id));
            }
            keep.push(Shown { win: l.win, id, layer: *l, cells });
        }
        for s in self.shown.drain(..) {
            out.push_str(&delete(s.id));
        }
        self.shown = keep;
        out
    }

    /// Some fog is shown and drifts: the screen loop wakes to move it.
    pub fn drifting(&self) -> bool {
        self.drift && !self.shown.is_empty()
    }

    /// On quit: delete every picture.
    pub fn clear(&mut self) -> String {
        self.shown.drain(..).map(|s| delete(s.id)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thickness_counts_to_the_clear_lines() {
        let fogged = |l: usize| (3..=9).contains(&l);
        let got: Vec<u8> = (3..=9).map(|l| thickness(fogged, l, 20)).collect();
        assert_eq!(got, [1, 2, 3, 3, 3, 2, 1]);
        // Past the buffer's ends is fog.
        let all = |_: usize| true;
        assert_eq!((thickness(all, 0, 5), thickness(all, 5, 5)), (3, 3));
        assert_eq!(thickness(|l| l != 1, 0, 5), 1);
    }

    #[test]
    fn looks_under_fog() {
        let fog = Style { fg: Some(Color::AnsiValue(244)), bg: Some(Color::AnsiValue(237)), ..Style::default() };
        let text = Style { fg: Some(Color::Green), bg: Some(Color::AnsiValue(236)), bold: true, ..Style::default() };
        // flat: the fog's text colour only.
        assert_eq!(flat(text, fog), Style { fg: Some(Color::AnsiValue(244)), ..text });
        // cells: thin fog has no spots; thick fog has some, fixed to the text.
        assert!((0..200).all(|c| cell(text, fog, 1, 0, c).bg == text.bg));
        let spots = (0..200).filter(|&c| cell(text, fog, THICK, 7, c).bg == fog.bg).count();
        assert!(spots > 20 && spots < 200, "{spots}");
        assert_eq!(cell(text, fog, THICK, 7, 11), cell(text, fog, THICK, 7, 11));
    }

    #[test]
    fn noise_is_smooth_and_in_range() {
        for k in 0..2000 {
            let (x, y) = (k as f32 * 0.37, k as f32 * 0.21);
            let n = noise(x, y);
            assert!((0.0..=1.0).contains(&n));
            assert!((noise(x + 0.01, y) - n).abs() < 0.05);
        }
    }

    #[test]
    fn pixels_follow_the_cells() {
        // Two cells: clear, and deep fog at its thickest.
        let cells = [0, byte(Kind::Deep, THICK)];
        let colors = [(1, 1, 1), (2, 2, 2), (230, 233, 239)];
        let px = pixels(&cells, 2, 1, &colors, 0.0);
        assert_eq!(px.len(), 2 * 2 * 4);
        assert_eq!(&px[0..4], &[0, 0, 0, 0]);
        assert_eq!(&px[4..7], &[230, 233, 239]);
        assert!(px[7] > 0 && f32::from(px[7]) <= CAP * 255.0);
        // Thicker fog is more opaque, on average.
        let thin: u32 = (0..50).map(|t| u32::from(pixels(&[byte(Kind::Focus, 1)], 1, 1, &colors, t as f32)[3])).sum();
        let thick: u32 = (0..50).map(|t| u32::from(pixels(&[byte(Kind::Focus, 3)], 1, 1, &colors, t as f32)[3])).sum();
        assert!(thick > thin * 2);
    }

    #[test]
    fn escapes() {
        let px = vec![255u8; 3 * 4096];
        let t = transmit(7, 2, 3, &px);
        // 16384 base64 digits: four chunks, the last says it is the last.
        assert!(t.starts_with("\x1b_Ga=t,f=32,s=2,v=3,i=7,q=2,m=1;"));
        assert_eq!(t.matches("\x1b_Gm=1;").count(), 2);
        assert_eq!(t.matches("\x1b_Gm=0;").count(), 1);
        assert_eq!(place(7, 4, 2, 10, 5), "\x1b[3;5H\x1b_Ga=p,i=7,p=1,c=10,r=5,z=1,C=1,q=2\x1b\\");
        assert_eq!(delete(7), "\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
    }

    #[test]
    fn colours_as_rgb() {
        assert_eq!(rgb(Color::Rgb { r: 1, g: 2, b: 3 }), (1, 2, 3));
        assert_eq!(rgb(Color::AnsiValue(244)), (128, 128, 128));
        assert_eq!(rgb(Color::AnsiValue(16 + 36 * 5)), (255, 0, 0));
        assert_eq!(rgb(Color::DarkGrey), (127, 127, 127));
    }

    /// What a picture of a 200×50 window all in fog costs, drifting: shown
    /// with `cargo test --release --lib cost_of -- --nocapture`.
    #[test]
    fn cost_of_a_big_window() {
        let (w, h) = (200, 50);
        let mut fog = Fog::new(w, h, [(128, 128, 128); 3], true);
        fog.cells.iter_mut().for_each(|c| *c = byte(Kind::Deep, THICK));
        fog.layers.push(Layer { win: 1, x: 0, y: 0, w, h });
        let mut p = Painter::default();
        let (t, n) = (Instant::now(), 20);
        let mut bytes = 0;
        for _ in 0..n {
            bytes = p.paint(Some(&fog), w, false).len();
        }
        eprintln!("a {w}x{h} window: {:?} a picture, {bytes} bytes", t.elapsed() / n);
        assert!(bytes > w * h * 2 * 4);
    }

    #[test]
    fn the_painter_swaps_two_pictures() {
        let colors = [(9, 9, 9); 3];
        let mut fog = Fog::new(4, 2, colors, false);
        fog.cells[5] = byte(Kind::War, 2);
        fog.layers.push(Layer { win: 3, x: 1, y: 1, w: 3, h: 1 });
        let mut p = Painter::default();
        let first = p.paint(Some(&fog), 4, false);
        let (a, b) = (id(3, false), id(3, true));
        assert!(first.contains(&format!("i={a},q=2,m=0")) && first.contains(&format!("a=p,i={a},")));
        assert!(!first.contains("a=d"));
        // The same fog: nothing to send. Not drifting.
        assert_eq!(p.paint(Some(&fog), 4, false), "");
        assert!(!p.drifting());
        // Changed: the other picture is put, then the first deleted.
        fog.cells[6] = byte(Kind::War, 1);
        let next = p.paint(Some(&fog), 4, false);
        let (put, del) = (next.find(&format!("a=p,i={b},")).unwrap(), next.find(&delete(a)).unwrap());
        assert!(put < del);
        // After the screen was cleared: sent again.
        assert!(p.paint(Some(&fog), 4, true).contains(&format!("a=p,i={a},")));
        // Drifting: sent every time.
        fog.drift = true;
        assert!(!p.paint(Some(&fog), 4, false).is_empty());
        assert!(p.drifting());
        // No fog: the picture goes.
        assert_eq!(p.paint(None, 4, false), delete(b));
        assert!(!p.drifting());
        assert_eq!(p.clear(), "");
    }
}
