//! What an image file is, from its first bytes: the format, and the width
//! and height in pixels. Shared by the image buffer (#34, `image.rs`) and
//! the Markdown preview (#35), so built when either is. A PDF is one too
//! (without a size): not text to edit, opened with 'openprg'.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Pdf,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            Format::Gif => "GIF",
            Format::Webp => "WebP",
            Format::Bmp => "BMP",
            Format::Pdf => "PDF",
        }
    }
}

/// The destination inside the parentheses of a Markdown link or image,
/// `inside`: `<…>` as it is, else without a title (`"…"`, `'…'`, `(…)`
/// after a space). Spaces are kept: CommonMark wants them written as `%20`
/// or inside `<…>`, but a file name with spaces pasted as it is (macOS's
/// screenshots: "スクリーンショット 2026-11-24 14.02.31.png") is meant as one.
pub fn md_dest(inside: &str) -> String {
    let t = inside.trim();
    if let Some((u, _)) = t.strip_prefix('<').and_then(|t| t.split_once('>')) {
        return u.to_string();
    }
    for (open, close) in [('"', '"'), ('\'', '\''), ('(', ')')] {
        if let Some(body) = t.strip_suffix(close) {
            if let Some(k) = body.rfind(open) {
                if k > 0 && body[..k].ends_with(char::is_whitespace) {
                    return body[..k].trim_end().to_string();
                }
            }
        }
    }
    t.to_string()
}

/// `%XX` in `s` decoded (as UTF-8; `s` as it is when that is not text).
pub fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// The file a Markdown destination `url` names, from directory `dir`:
/// `%XX` decoded, `~` expanded, `file://` taken off; None for a URL
/// (`https://…`, `data:`).
pub fn local_path(url: &str, dir: Option<&Path>) -> Option<std::path::PathBuf> {
    let url = url.strip_prefix("file://").map_or_else(|| url.to_string(), percent_decode);
    if url.is_empty() || url.contains("://") || url.starts_with("data:") {
        return None;
    }
    let p = std::path::PathBuf::from(crate::ex::expand_tilde(&percent_decode(&url)));
    Some(match dir {
        Some(d) if p.is_relative() => d.join(p),
        _ => p,
    })
}

/// An image file as its header tells: the size is None when the header is
/// cut short or not understood (the format is still known).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub format: Format,
    pub size: Option<(u32, u32)>,
}

/// The width and height of an image file, from its header.
#[allow(dead_code)] // only the preview asks for the size alone
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    sniff(path)?.size
}

/// What image `path` is, from its first bytes (not its name); None for any
/// other file (SVG is text, and so is not an image here).
pub fn sniff(path: &Path) -> Option<Info> {
    let mut f = std::fs::File::open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut h = [0u8; 30];
    let mut n = 0;
    while n < h.len() {
        match f.read(&mut h[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    let h = &h[..n];
    let be = |b: &[u8]| b.iter().fold(0u32, |a, &x| a << 8 | x as u32);
    let le = |b: &[u8]| b.iter().rev().fold(0u32, |a, &x| a << 8 | x as u32);
    let info = |format, size| Some(Info { format, size });
    if h.starts_with(b"%PDF-") {
        return info(Format::Pdf, None);
    }
    if h.starts_with(b"\x89PNG\r\n\x1a\n") {
        return info(Format::Png, (n >= 24).then(|| (be(&h[16..20]), be(&h[20..24]))));
    }
    if h.starts_with(b"GIF87a") || h.starts_with(b"GIF89a") {
        return info(Format::Gif, (n >= 10).then(|| (le(&h[6..8]), le(&h[8..10]))));
    }
    if n >= 12 && h.starts_with(b"RIFF") && &h[8..12] == b"WEBP" {
        let size = match (n >= 30).then(|| &h[12..16]) {
            Some(b"VP8X") => Some((le(&h[24..27]) + 1, le(&h[27..30]) + 1)),
            Some(b"VP8L") if h[20] == 0x2f => {
                let b = le(&h[21..25]);
                Some(((b & 0x3fff) + 1, (b >> 14 & 0x3fff) + 1))
            }
            Some(b"VP8 ") if h[23..26] == [0x9d, 0x01, 0x2a] => Some((le(&h[26..28]) & 0x3fff, le(&h[28..30]) & 0x3fff)),
            _ => None,
        };
        return info(Format::Webp, size);
    }
    // BMP: "BM" is weak alone (a text may start so); the size of the header
    // that follows must be one of the known ones.
    if n >= 26 && h.starts_with(b"BM") && [12, 40, 52, 56, 64, 108, 124].contains(&le(&h[14..18])) {
        let size = if le(&h[14..18]) == 12 {
            (le(&h[18..20]), le(&h[20..22]))
        } else {
            // The height is negative for rows stored from the top.
            (le(&h[18..22]), (le(&h[22..26]) as i32).unsigned_abs())
        };
        return info(Format::Bmp, Some(size));
    }
    if n < 3 || h[..3] != [0xff, 0xd8, 0xff] {
        return None;
    }
    // JPEG: the segments up to a start of frame, which has the size.
    let mut at = 2u64;
    for _ in 0..1000 {
        let mut m = [0u8; 4];
        if f.seek(SeekFrom::Start(at)).is_err() || f.read_exact(&mut m).is_err() || m[0] != 0xff {
            break;
        }
        match m[1] {
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                let mut s = [0u8; 5];
                if f.read_exact(&mut s).is_err() {
                    break;
                }
                return info(Format::Jpeg, Some((be(&s[3..5]), be(&s[1..3]))));
            }
            _ => at += 2 + be(&m[2..4]) as u64,
        }
    }
    info(Format::Jpeg, None)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Tiny files of each format, made by hand: `(name, bytes, format,
    /// width and height)`.
    #[test]
    fn markdown_destinations() {
        assert_eq!(md_dest("a.png"), "a.png");
        assert_eq!(md_dest(" a.png \"title\" "), "a.png");
        assert_eq!(md_dest("a.png 'title'"), "a.png");
        assert_eq!(md_dest("a.png (title)"), "a.png");
        assert_eq!(md_dest("<my file.png> \"t\""), "my file.png");
        assert_eq!(md_dest("スクリーンショット 2026-11-24 14.02.31.png"), "スクリーンショット 2026-11-24 14.02.31.png");
        assert_eq!(md_dest("a b.png \"t\""), "a b.png");
        assert_eq!(percent_decode("b%20b.gif"), "b b.gif");
        assert_eq!(percent_decode("%E3%82%B9%E3%82%AF.png"), "スク.png");
        assert_eq!(percent_decode("100%.png"), "100%.png");
        assert_eq!(percent_decode("%FF.png"), "%FF.png");
        let d = Path::new("/d");
        assert_eq!(local_path("a b.png", Some(d)), Some(PathBuf::from("/d/a b.png")));
        assert_eq!(local_path("/x/a.png", Some(d)), Some(PathBuf::from("/x/a.png")));
        assert_eq!(local_path("file:///x/a%20b.png", Some(d)), Some(PathBuf::from("/x/a b.png")));
        assert_eq!(local_path("https://x/a.png", Some(d)), None);
        assert_eq!(local_path("data:image/png;base64,AA", Some(d)), None);
        assert_eq!(local_path("", Some(d)), None);
        let home = std::env::var("HOME").unwrap();
        assert_eq!(local_path("~/Desktop/a.png", Some(d)), Some(PathBuf::from(format!("{home}/Desktop/a.png"))));
    }

    pub(crate) type Sample = (&'static str, Vec<u8>, Format, Option<(u32, u32)>);

    pub(crate) fn samples() -> Vec<Sample> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend([0, 0, 1, 2, 0, 0, 0, 3, 8, 6, 0, 0, 0]);
        // A JPEG with an APP0 segment before the frame.
        let mut jpg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 6, b'J', b'F', b'I', b'F', 0xff, 0xc0, 0, 17, 8, 0, 7, 0, 9, 3];
        jpg.extend([0; 12]);
        let riff = |chunk: &[u8], rest: &[u8]| [b"RIFF\0\0\0\0WEBP".as_slice(), chunk, b"\0\0\0\0", rest].concat();
        // 640×480 in each of the three kinds of WebP.
        let vp8x = riff(b"VP8X", &[0, 0, 0, 0, 0x7f, 0x02, 0, 0xdf, 0x01, 0]);
        let wl = (640 - 1) | (480 - 1) << 14u32;
        let vp8l = riff(b"VP8L", &[0x2f, wl as u8, (wl >> 8) as u8, (wl >> 16) as u8, (wl >> 24) as u8, 0, 0, 0, 0, 0]);
        let vp8 = riff(b"VP8 ", &[0, 0, 0, 0x9d, 0x01, 0x2a, 0x80, 0x02, 0xe0, 0x01]);
        let mut bmp = b"BM\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        bmp.extend(40u32.to_le_bytes());
        bmp.extend(33i32.to_le_bytes());
        bmp.extend((-12i32).to_le_bytes());
        bmp.extend([0; 28]);
        vec![
            ("a.png", png, Format::Png, Some((258, 3))),
            ("b.gif", b"GIF89a\x05\x00\x04\x00\x80\x00\x00".to_vec(), Format::Gif, Some((5, 4))),
            ("c.jpg", jpg, Format::Jpeg, Some((9, 7))),
            ("x.webp", vp8x, Format::Webp, Some((640, 480))),
            ("l.webp", vp8l, Format::Webp, Some((640, 480))),
            ("v.webp", vp8, Format::Webp, Some((640, 480))),
            ("e.bmp", bmp, Format::Bmp, Some((33, 12))),
            ("d.pdf", b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj".to_vec(), Format::Pdf, None),
            // Cut short: still the format, without a size.
            ("cut.png", b"\x89PNG\r\n\x1a\n\0\0".to_vec(), Format::Png, None),
            ("cut.jpg", vec![0xff, 0xd8, 0xff, 0xe0, 0, 6], Format::Jpeg, None),
        ]
    }

    pub(crate) fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kiri-imagefile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn formats_and_sizes() {
        let dir = tmp("sizes");
        for (name, bytes, format, size) in samples() {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            assert_eq!(sniff(&p), Some(Info { format, size }), "{name}");
            assert_eq!(image_size(&p), size, "{name}");
        }
        // Not images, whatever the name says.
        for (name, bytes) in [("t.png", b"BMW cars, a text file of 30 bytes".as_slice()), ("s.svg", b"<svg xmlns='http://www.w3.org/2000/svg'/>"), ("e.gif", b"")] {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            assert_eq!(sniff(&p), None, "{name}");
        }
        assert_eq!(sniff(&dir), None);
        assert_eq!(sniff(&dir.join("none.png")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
