//! Images (#34): an image file opens as a buffer that tells what it is,
//! and `gx` opens the path or URL under the cursor with 'openprg'. A PDF
//! opens so too (its bytes are not text to edit).
//!
//! The image buffer is made by `Buffer::open` when the first bytes of the
//! file are an image's or a PDF's (`imagefile::sniff`; SVG is text and
//! stays text). Its
//! text is a few lines about the image (`Image::text`); the window's rows
//! under them are left for the picture in a terminal that can show one.
//! Nothing changes the text for long: whatever changes it (a key, an Ex
//! command) is put back after the command (`guard`), Insert mode on it ends
//! at once, and agents' edits are refused (`read_only`). It is never
//! written: to its own file there is nothing to write (`:w`, `:wq` and `:x`
//! succeed and leave the file as it is), to another file it is an error.

use std::path::{Path, PathBuf};

use crate::buffer::Buffer;
use crate::builtin::imagefile::{sniff, Format, Info};
use crate::editor::{Editor, Mode};
use crate::key::{Builtin, Key};

/// What an image buffer shows: its file, as its header tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub info: Info,
    /// The size of the file in bytes.
    pub bytes: u64,
    /// The text of the buffer, put back when something changes it.
    pub text: String,
}

/// The size of a file in words.
fn size_text(n: u64) -> String {
    match n {
        1 => "1 byte".into(),
        0..1024 => format!("{n} bytes"),
        1024..1048576 => format!("{:.1} KiB", n as f64 / 1024.0),
        _ => format!("{:.1} MiB", n as f64 / 1048576.0),
    }
}

/// The buffer of image file `path`, and the message for opening it; None
/// when the file is not an image (then it is read as text).
pub fn open(path: &Path) -> Option<(Buffer, String)> {
    let info = sniff(path)?;
    let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
    let name = path.display();
    let pixels = info.size.map_or_else(|| "size unknown".into(), |(w, h)| format!("{w}×{h} pixels"));
    let about = match info.format {
        Format::Pdf => format!("PDF document, {}", size_text(bytes)),
        f => format!("{} image, {pixels}, {}", f.name(), size_text(bytes)),
    };
    let text = format!("{name}\n{about}\n<CR> or gx opens it with 'openprg'");
    let mut b = Buffer::from_text(&text);
    b.path = Some(path.to_path_buf());
    b.image = Some(Image { info, bytes, text });
    let dims = info.size.map_or(String::new(), |(w, h)| format!(" {w}×{h}"));
    Some((b, format!("\"{name}\" [{}{dims}] {bytes}B", info.format.name())))
}

/// Writing buffer `b` to `path`: None for text. An image is not written:
/// to its own file the message to show (nothing is lost: the buffer never
/// changes), to another one an error.
pub fn write(b: &Buffer, path: &Path) -> Option<Result<String, String>> {
    let own = b.path.as_deref()?;
    b.image.as_ref()?;
    Some(if crate::editor::same_file(own, path) {
        Ok(format!("\"{}\" is {}: left as it is", own.display(), what(b)))
    } else {
        Err(format!("\"{}\" is {}: kiri does not write it as text", own.display(), what(b)))
    })
}

/// The error for an agent's edit of buffer `b`, if it is an image.
pub fn read_only(b: &Buffer) -> Option<String> {
    b.image.as_ref().map(|_| format!("\"{}\" is {}: its buffer cannot be changed", b.display_name(), what(b)))
}

/// What the file of image buffer `b` is, in words.
fn what(b: &Buffer) -> &'static str {
    match b.image.as_ref().map(|i| i.info.format) {
        Some(Format::Pdf) => "a PDF",
        _ => "an image",
    }
}

/// After a command: an image buffer it changed gets its text back (and
/// nothing to undo), and Insert mode in one ends. Not inside `:normal` or
/// `:g`: `run_ex` calls this when they are done.
pub fn guard(ed: &mut Editor) {
    if ed.undo_suspend > 0 {
        return;
    }
    let mut refused = None;
    if ed.buf().image.is_some() && matches!(ed.mode, Mode::Insert | Mode::Replace) {
        ed.finish_insert();
        refused = read_only(ed.buf());
    }
    for b in &mut ed.bufs {
        let Some(img) = &b.image else { continue };
        if !b.modified() && b.undo.is_empty() {
            continue;
        }
        if b.text != img.text.as_str() || b.modified() {
            refused = read_only(b);
        }
        put_back(b);
    }
    if let Some(e) = refused {
        ed.error(e);
        ed.clamp_cursor();
    }
}

/// Image buffer `b` gets its text back, with nothing to undo.
fn put_back(b: &mut Buffer) {
    let Some(img) = &b.image else { return };
    if b.text != img.text.as_str() || b.modified() {
        let text = ropey::Rope::from_str(&img.text);
        b.set_rope(text);
        b.empty = false;
        b.crlf = b.saved_crlf;
        b.fog.clear();
        if b.fog_base.is_some() {
            b.fog_base = Some((b.text.clone(), false));
        }
        #[cfg(feature = "brainfog")]
        {
            b.changelist = Default::default();
        }
    }
    b.undo = Default::default();
    b.mark_saved();
}

/// The file of image buffer `b` was drawn again (a Mermaid diagram, #36):
/// its lines and size are read anew. Nothing for a buffer that is not an
/// image, or a file that is not one any more.
pub fn reload(b: &mut Buffer) {
    let Some(path) = b.path.clone().filter(|_| b.image.is_some()) else { return };
    let Some((nb, _)) = open(&path) else { return };
    if b.image != nb.image {
        b.image = nb.image;
        put_back(b);
    }
}

/// `gx` in Normal mode, and `<CR>` in an image buffer: true when the key
/// was one of them.
pub fn normal_key(ed: &mut Editor, key: Key) -> bool {
    let image = ed.buf().image.is_some();
    if key != Key::Builtin(Builtin::OpenExternal) && !(key == Key::Enter && image && ed.pending.is_empty()) {
        return false;
    }
    ed.pending.clear();
    if let Some(p) = ed.buf().path.clone().filter(|_| image) {
        open_target(ed, Ok(p));
        return true;
    }
    #[cfg(feature = "explorer")]
    if let Some((p, _)) = ed.entry_here() {
        open_target(ed, Ok(p));
        return true;
    }
    // On an image or a diagram of the Markdown preview, as `<CR>`.
    #[cfg(feature = "preview")]
    if crate::builtin::preview::enter(ed) {
        return true;
    }
    let b = ed.buf();
    let line = b.line_string(b.cursor.line);
    let col = b.cursor.col;
    let link = if b.opt.filetype == "markdown" { md_link(&line, col).map(|t| crate::builtin::imagefile::percent_decode(t.strip_prefix("file://").unwrap_or(&t))) } else { None };
    let target = link.or_else(|| cfile(&line, col)).ok_or_else(|| "gx: no file name or URL under the cursor".to_string());
    let found = target.and_then(|t| resolve(&t, dir_of(ed.buf())));
    open_target(ed, found);
    true
}

/// `gx` in Visual mode: the selected text, each line trimmed, is the path
/// or URL (as Neovim). Visual mode goes on.
pub fn visual_gx(ed: &mut Editor) {
    let text = ed.range_reg(ed.visual_range(false)).text;
    let t: String = text.lines().map(str::trim).collect();
    let found = if t.is_empty() { Err("gx: nothing selected to open".into()) } else { resolve(&t, dir_of(ed.buf())) };
    open_target(ed, found);
}

fn open_target(ed: &mut Editor, target: Result<PathBuf, String>) {
    match target.and_then(|p| crate::builtin::open_external(&ed.set.openprg, &p).map(|_| p)) {
        Ok(p) => ed.info(format!("opened {}", p.display())),
        Err(e) => ed.error(e),
    }
}

/// The directory of the buffer's file, where its relative paths start.
fn dir_of(b: &Buffer) -> Option<PathBuf> {
    let p = b.path.as_deref()?;
    std::path::absolute(p).ok()?.parent().map(Path::to_path_buf)
}

/// A URL is given as it is (`scheme:` first, as `https:`, `mailto:`). A path
/// is looked for from the file's directory, then from the working one (as
/// 'path' does for `gf`; Neovim hands it to the opener as written, so from
/// the working directory only).
fn resolve(t: &str, dir: Option<PathBuf>) -> Result<PathBuf, String> {
    let scheme = t.split_once(':').is_some_and(|(s, _)| s.len() > 1 && s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)));
    if scheme {
        return Ok(PathBuf::from(t));
    }
    let p = PathBuf::from(crate::ex::expand_tilde(t));
    let mut tries = Vec::new();
    if p.is_relative() {
        tries.extend(dir.map(|d| d.join(&p)));
    }
    tries.extend(std::path::absolute(&p).ok());
    tries.into_iter().find(|q| q.exists()).ok_or_else(|| format!("gx: cannot find \"{t}\""))
}

/// The file name under the cursor, or after it on the line, as Vim's
/// `<cfile>` finds it with Neovim's `gx` (Unix 'isfname' and `@`): a URL
/// takes `:` `?` `&` `=` too, and one punctuation mark at the end is left
/// out.
pub(crate) fn cfile(line: &str, col: usize) -> Option<String> {
    let c: Vec<char> = line.chars().collect();
    let isf = |ch: char| ch.is_ascii_alphanumeric() || "/.-_+,#$%~=@".contains(ch) || !ch.is_ascii();
    let url_at = |i: usize| c.get(i) == Some(&':') && c.get(i + 1) == Some(&'/') && c.get(i + 2) == Some(&'/');
    let mut s = col.min(c.len());
    while s < c.len() && !isf(c[s]) {
        s += 1;
    }
    if s == c.len() {
        return None;
    }
    while s > 0 && (isf(c[s - 1]) || url_at(s - 1)) {
        s -= 1;
    }
    let (mut e, mut in_type, mut is_url) = (s, true, false);
    while e < c.len() && (isf(c[e]) || url_at(e) || (is_url && ":?&=".contains(c[e]))) {
        if c[e].is_ascii_alphabetic() {
            is_url |= in_type && url_at(e + 1);
        } else {
            in_type = false;
        }
        e += 1;
    }
    if e - s > 2 && ".,:;!".contains(c[e - 1]) && c[e - 2] != '.' {
        e -= 1;
    }
    Some(c[s..e].iter().collect())
}

/// In Markdown, the target of the link `[text](target)` or the image
/// `![alt](target)` the cursor is on, from its first character to its last
/// (the innermost, for an image in a link). A title after the target and
/// `<…>` around it are left out.
pub(crate) fn md_link(line: &str, col: usize) -> Option<String> {
    let c: Vec<char> = line.chars().collect();
    // The index of the bracket that closes the one at `i`.
    let close = |i: usize, open: char, shut: char| {
        let mut depth = 0;
        let mut j = i;
        while j < c.len() {
            match c[j] {
                '\\' => j += 1,
                ch if ch == open => depth += 1,
                ch if ch == shut => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(j);
                    }
                }
                _ => {}
            }
            j += 1;
        }
        None
    };
    let mut best: Option<(usize, String)> = None;
    for i in 0..c.len() {
        if c[i] != '[' || (i > 0 && c[i - 1] == '\\') {
            continue;
        }
        let Some(j) = close(i, '[', ']') else { continue };
        if c.get(j + 1) != Some(&'(') {
            continue;
        }
        let Some(k) = close(j + 1, '(', ')') else { continue };
        let start = if i > 0 && c[i - 1] == '!' { i - 1 } else { i };
        if col < start || col > k || best.as_ref().is_some_and(|(n, _)| *n <= k - start) {
            continue;
        }
        let dest = crate::builtin::imagefile::md_dest(&c[j + 2..k].iter().collect::<String>());
        if !dest.is_empty() {
            best = Some((k - start, dest));
        }
    }
    best.map(|(_, d)| d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::imagefile::tests::{samples, tmp};
    use crate::builtin::imagefile::Format;

    #[test]
    fn cfile_as_neovim() {
        // What Neovim's `gx` opened at these places (`nvim --headless`).
        let url = "url https://example.com/a?b=1, end";
        assert_eq!(cfile(url, 6).as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(cfile(url, 4).as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(cfile(url, 30).as_deref(), Some("end"));
        assert_eq!(cfile("path sub/a.png end", 7).as_deref(), Some("sub/a.png"));
        assert_eq!(cfile("see ![logo](sub/a.png)", 0).as_deref(), Some("see"));
        assert_eq!(cfile("word", 1).as_deref(), Some("word"));
        assert_eq!(cfile("see ~/notes.txt.", 6).as_deref(), Some("~/notes.txt"));
        assert_eq!(cfile("(../up)", 0).as_deref(), Some("../up"));
        assert_eq!(cfile("", 0), None);
        assert_eq!(cfile("a ()", 2), None);
    }

    #[test]
    fn markdown_links() {
        // Neovim gives the target anywhere on the link, `!` and `)` too.
        let l = "see ![logo](sub/a.png) and [doc](../x.md \"title\") here";
        for col in [4, 5, 7, 10, 12, 21] {
            assert_eq!(md_link(l, col).as_deref(), Some("sub/a.png"), "{col}");
        }
        for col in [27, 28, 33, 48] {
            assert_eq!(md_link(l, col).as_deref(), Some("../x.md"), "{col}");
        }
        assert_eq!(md_link(l, 0), None);
        assert_eq!(md_link(l, 23), None);
        // An image in a link: the one under the cursor.
        let l = "[![badge](b.svg)](https://ci.example)";
        assert_eq!(md_link(l, 3).as_deref(), Some("b.svg"));
        assert_eq!(md_link(l, 0).as_deref(), Some("https://ci.example"));
        assert_eq!(md_link(l, 20).as_deref(), Some("https://ci.example"));
        assert_eq!(md_link("[a](<my file.png>)", 1).as_deref(), Some("my file.png"));
        assert_eq!(md_link("\\[a](b) [c]", 2), None);
    }

    /// An editor whose 'openprg' adds the path it got to `dir/opened`.
    fn editor(dir: &Path) -> Editor {
        let mut e = Editor::new();
        std::fs::write(dir.join("opener"), format!("printf '%s\\n' \"$1\" >> '{}'\n", dir.join("opened").display())).unwrap();
        e.set.openprg = format!("sh {}", dir.join("opener").display());
        e
    }

    /// The paths 'openprg' got, once there are `n`.
    fn opened(dir: &Path, n: usize) -> Vec<String> {
        let t = std::time::Instant::now();
        loop {
            let got: Vec<String> = std::fs::read_to_string(dir.join("opened")).unwrap_or_default().lines().map(String::from).collect();
            if got.len() >= n || t.elapsed().as_secs() >= 10 {
                return got;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn the_image_buffer() {
        let dir = tmp("buffer");
        for (name, bytes, _, _) in samples() {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let png = dir.join("a.png");
        let mut e = editor(&dir);
        e.open(&png).unwrap();
        let shown = format!("{}\nPNG image, 258×3 pixels, 29 bytes\n<CR> or gx opens it with 'openprg'", png.display());
        assert_eq!(e.buf().text.to_string(), shown);
        assert_eq!(e.msg.as_ref().unwrap().0, format!("\"{}\" [PNG 258×3] 29B", png.display()));
        assert!(!e.buf().modified());
        assert_eq!(e.buf().image.as_ref().unwrap().info.format, Format::Png);
        // Known by its bytes: a JPEG named .png, and one cut short.
        std::fs::copy(dir.join("c.jpg"), dir.join("j.png")).unwrap();
        e.open(&dir.join("j.png")).unwrap();
        assert_eq!(e.buf().line_string(1), "JPEG image, 9×7 pixels, 32 bytes");
        e.open(&dir.join("cut.jpg")).unwrap();
        assert_eq!(e.buf().line_string(1), "JPEG image, size unknown, 6 bytes");
        // A PDF: not its bytes as text either.
        e.open(&dir.join("d.pdf")).unwrap();
        assert_eq!(e.buf().line_string(1), "PDF document, 22 bytes");
        assert_eq!(e.exec_ex(&format!("w {}", dir.join("x.pdf").display())), Err(format!("\"{}\" is a PDF: kiri does not write it as text", dir.join("d.pdf").display())));
        // SVG is text.
        std::fs::write(dir.join("s.svg"), "<svg/>\n").unwrap();
        e.open(&dir.join("s.svg")).unwrap();
        assert!(e.buf().image.is_none());
        assert_eq!(e.buf().text.to_string(), "<svg/>");

        // Nothing changes it: keys, Insert mode, Ex commands.
        e.open(&png).unwrap();
        for keys in ["ggdd", "ix", "Ax", "ox", "Vjd", ":s/a/b/<CR>", ":%d<CR>", ":normal! dd<CR>", "jg~~", ":g/P/d<CR>"] {
            e.feed_str(keys);
            assert_eq!((e.buf().text.to_string(), e.mode), (shown.clone(), Mode::Normal), "{keys}");
            assert!(!e.buf().modified() && e.buf().undo.is_empty(), "{keys}");
            assert_eq!(e.msg.as_ref().map(|m| m.1), Some(true), "{keys}");
            e.feed_str("<Esc>");
        }
        e.feed_str("u");
        assert!(e.beeped && e.buf().text == shown.as_str());
        // Yanking and moving are as in any buffer.
        e.feed_str("ggjyy");
        assert_eq!(e.regs.get('"').unwrap().text, "PNG image, 258×3 pixels, 29 bytes\n");

        // Never written: to its file there is nothing to write, elsewhere
        // it is an error; `:wq` and `:x` quit.
        let before = std::fs::read(&png).unwrap();
        assert_eq!(e.exec_ex("w"), Ok(()));
        assert_eq!(e.msg.as_ref().unwrap().0, format!("\"{}\" is an image: left as it is", png.display()));
        let other = dir.join("other.txt");
        assert_eq!(e.exec_ex(&format!("w {}", other.display())), Err(format!("\"{}\" is an image: kiri does not write it as text", png.display())));
        assert!(e.exec_ex(&format!("sav {}", other.display())).is_err());
        assert!(!other.exists());
        assert_eq!(e.buf().path.as_deref(), Some(png.as_path()));
        assert_eq!(e.exec_ex("wa"), Ok(()));
        assert_eq!(e.exec_ex("x"), Ok(()));
        assert!(e.quit);
        e.quit = false;
        assert_eq!(e.exec_ex("wq"), Ok(()));
        assert!(e.quit);
        assert_eq!(std::fs::read(&png).unwrap(), before);

        // Agents read the lines about it, and cannot change it.
        let mut e = editor(&dir);
        let q = |m: &str, p: serde_json::Value| serde_json::json!({"id": 1, "method": m, "params": p}).to_string();
        let path = png.display().to_string();
        let r: serde_json::Value = serde_json::from_str(&crate::rpc::handle_line(&mut e, &q("get_text", serde_json::json!({"path": path}))).unwrap()).unwrap();
        assert_eq!(r["result"]["text"], shown);
        for (m, p) in [
            ("set_lines", serde_json::json!({"path": path, "start": 0, "end": 1, "lines": ["x"]})),
            ("edit", serde_json::json!({"path": path, "start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 1}, "text": "x"})),
            ("edits", serde_json::json!({"path": path, "edits": []})),
        ] {
            let r: serde_json::Value = serde_json::from_str(&crate::rpc::handle_line(&mut e, &q(m, p)).unwrap()).unwrap();
            assert_eq!(r["error"]["message"], format!("\"{path}\" is an image: its buffer cannot be changed"), "{m}");
        }
        let r: serde_json::Value = serde_json::from_str(&crate::rpc::handle_line(&mut e, &q("save", serde_json::json!({"path": path}))).unwrap()).unwrap();
        assert!(r.get("error").is_none(), "{r}");
        assert_eq!(std::fs::read(&png).unwrap(), before);
        // Under the deep fog it never shows as changed.
        e.exec_ex("set deepfog").unwrap();
        e.open(&png).unwrap();
        e.feed_str("ggdd");
        assert!(e.fog_files().is_empty());

        // `<CR>` and `gx` open it.
        e.feed_str("<CR>gg$gx");
        assert_eq!(opened(&dir, 2), [png.display().to_string(), png.display().to_string()]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn gx_targets() {
        let dir = tmp("gx");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a.png"), "x").unwrap();
        std::fs::write(dir.join("sub/doc.md"), "see ![logo](a.png) and [up](../top.txt)\nhttps://example.com/x?y=1.\n\nnowhere.txt").unwrap();
        std::fs::write(dir.join("top.txt"), "").unwrap();
        let mut e = editor(&dir);
        e.open(&dir.join("sub/doc.md")).unwrap();
        // A Markdown link: from the file's directory, whatever the working
        // one is.
        e.feed_str("05lgx");
        e.feed_str("fugx");
        // A URL as it is; Visual mode: the selection, which stays.
        e.feed_str("j0gx");
        e.feed_str("0vf1gx");
        assert_eq!(e.mode, Mode::Visual);
        e.feed_str("<Esc>");
        let url = "https://example.com/x?y=1".to_string();
        let mut want = [dir.join("sub/a.png").display().to_string(), dir.join("sub/../top.txt").display().to_string(), url.clone(), url];
        // (In any order: 'openprg' is not waited for.)
        let mut got = opened(&dir, 4);
        got.sort();
        want.sort();
        assert_eq!(got, want);
        // Nothing under the cursor, or a file that is not there: an error,
        // and 'openprg' does not run.
        e.feed_str("jgx");
        assert!(e.beeped);
        assert_eq!(e.msg.as_ref().unwrap().0, "gx: no file name or URL under the cursor");
        e.feed_str("jgx");
        assert_eq!(e.msg.as_ref().unwrap().0, "gx: cannot find \"nowhere.txt\"");
        // The key is a mapping: it can be moved.
        e.run_ex("nunmap gx");
        e.run_ex("nmap <Space>o <Plug>(kiri-open-external)");
        e.feed_str("ggfu<Space>o");
        assert_eq!(opened(&dir, 5).len(), 5);
        e.feed_str("gx");
        assert!(e.beeped);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// In a directory listing, `gx` opens the entry.
    #[cfg(feature = "explorer")]
    #[test]
    fn gx_in_a_listing() {
        let dir = tmp("listing");
        std::fs::write(dir.join("a.png"), "x").unwrap();
        let mut e = editor(&dir);
        e.open(&dir).unwrap();
        let l = (0..e.buf().line_count()).find(|&l| e.buf().line_string(l) == "a.png").unwrap();
        e.feed_str(&format!("{}Ggx", l + 1));
        let got = opened(&dir, 1);
        assert_eq!(got.len(), 1);
        assert!(got[0].ends_with("/a.png"), "{got:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
