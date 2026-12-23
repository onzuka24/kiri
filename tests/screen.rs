//! Screen snapshots: the frame `render::build` makes for a few situations,
//! as text plus (where it matters) one character per cell for its style.
//! Small on purpose: they run in CI with the unit tests.

use crossterm::style::Color;
use kiri::buffer::Buffer;
use kiri::editor::Editor;
use kiri::render::{build, Frame, Style};

/// Editor with `text`, sized `w` x `h`, after `keys`.
fn ed(text: &str, w: usize, h: usize, keys: &str) -> Editor {
    let mut e = Editor::new();
    e.regs.no_clipboard = true;
    e.bufs[0] = Buffer::from_text(text);
    e.resize(w, h);
    e.feed_str(keys);
    e
}

/// The frame as text, trailing spaces removed.
fn text(f: &Frame) -> String {
    (0..f.h).map(|y| f.row_text(y).trim_end().to_string()).collect::<Vec<_>>().join("\n")
}

/// One char per cell: `.` plain, `r` reversed (selection, status line),
/// `s` search match, `i` incremental match, `m` mode badge, `e` error,
/// `c` other colours (syntax, line numbers), `n` inactive status line,
/// `z` a full-width space, `f` `:Fog`, `w` the deep fog, `k` `:FogOfWar`
/// (#171), `a` `d` `t` an added line, a
/// changed line and its changed text in diff mode (filler rows are `e`).
fn styles(f: &Frame, y: usize) -> String {
    f.cells[y * f.w..(y + 1) * f.w]
        .iter()
        .filter(|c| !c.sym.is_empty())
        .map(|c| style_char(&c.style))
        .collect()
}

fn style_char(s: &Style) -> char {
    match (s.bg, s.fg) {
        (Some(Color::Yellow), _) => 's',
        (Some(Color::DarkYellow), _) => 'i',
        (Some(Color::Blue | Color::Green | Color::Red | Color::Magenta), Some(Color::Black)) => 'm',
        (Some(Color::AnsiValue(238)), _) => 'n',
        (_, Some(Color::Red)) if s.bold => 'e',
        _ if s.reverse => 'r',
        (_, Some(Color::AnsiValue(244))) => 'f',
        (_, Some(Color::AnsiValue(251))) => 'w',
        (_, Some(Color::AnsiValue(240))) => 'k',
        (Some(Color::DarkGreen), _) => 'z',
        (Some(Color::AnsiValue(22)), _) => 'a',
        (Some(Color::AnsiValue(239)), _) => 'd',
        (Some(Color::AnsiValue(30)), _) => 't',
        (_, Some(_)) | (Some(_), _) => 'c',
        _ => '.',
    }
}

const WIDE: &str = "日本語のテキスト\tx\u{1}y\u{7f}\naあいうえおかきくけこさしすせそ";

fn status_editor() -> Editor {
    let lines: Vec<String> = (0..40).map(|i| format!("let x{i} = {i}; // n")).collect();
    let mut e = ed(&lines.join("\n"), 48, 6, "");
    e.bufs[0].set_path("/very/long/directory/name/main.rs".into());
    e.bufs[0].crlf = true;
    e.feed_str("20Gx");
    e
}

/// Build the frame and compare its rows (trailing spaces removed) and the
/// cursor cell (column, row).
fn check(e: &Editor, rows: &[&str], cursor: (usize, usize)) -> Frame {
    let f = build(e, e.screen.0, e.screen.1);
    assert_eq!(text(&f), rows.join("\n"));
    assert_eq!(f.cursor, cursor);
    f
}

/// Line numbers, a tab (Normal-mode cursor on its last cell), a wrapped
/// line, `~` past the end.
#[test]
fn basic() {
    let e = ed("fn main() {\n\tprintln!(\"hi\");\n}", 24, 7, "j");
    let f = check(
        &e,
        &[
            "  1 fn main() {",
            "  2         println!(\"hi",
            "    \");",
            "  3 }",
            "~",
            " NORMAL  [No Name]",
            "",
        ],
        (11, 1),
    );
    assert_eq!(styles(&f, 5), "mmmmmmmmrrrrrrrrrrrrrrrr");
}
/// Closed folds (#61): one row each, Neovim's default 'foldtext' filled
/// with `·`; the cursor inside one is on its row; `zo` opens it.
#[test]
fn folds() {
    let text = "a\n    b\n    c\nd\n    e\n        f\n    g\nh";
    let mut e = ed(text, 30, 8, ":set fdm=indent sw=4<CR>6G");
    check(
        &e,
        &["  1 a", "  2 +--  2 lines: b···········", "  4 d", "  5 +--  3 lines: e···········", "  8 h", "~", " NORMAL  [No Name]", ""],
        (4, 3),
    );
    e.feed_str("zo");
    // ('scrolloff' keeps a line under the cursor.)
    check(&e, &["  2 +--  2 lines: b···········", "  4 d", "  5     e", "  6         f", "  7     g", "  8 h", " NORMAL  [No Name]", ""], (4, 3));
    // Scrolling counts the fold as one row.
    e.feed_str("zcgg<C-e>");
    check(
        &e,
        &["  2 +--  2 lines: b···········", "  4 d", "  5 +--  3 lines: e···········", "  8 h", "~", "~", " NORMAL  [No Name]", ""],
        (4, 2),
    );
}
/// Manual folds (#61, stage 2): `zf` makes a closed fold, which moves down
/// with a line added above it.
#[test]
fn manual_folds() {
    let mut e = ed("a\nb\nc\nd\ne\nf", 30, 8, "jzfjggOx<Esc>");
    check(&e, &["  1 x", "  2 a", "  3 +--  2 lines: b···········", "  5 d", "  6 e", "  7 f", " NORMAL  [No Name] [+]", ""], (4, 0));
    e.feed_str("3Gzo");
    check(&e, &["  1 x", "  2 a", "  3 b", "  4 c", "  5 d", "  6 e", " NORMAL  [No Name] [+]", ""], (4, 2));
}



/// 'foldcolumn' (#61), as Neovim 0.12 draws it: `-` where a fold starts,
/// `+` for a closed one, `│` in a fold; the depth when it is too narrow;
/// left of the line numbers, and on every row of a wrapped line.
#[test]
fn fold_column() {
    let text = "a\n    b\n    c\n        d\n        e\n    f\ng\n    h\n    i\nj";
    let mut e = ed(text, 30, 12, ":set nonu fdm=indent sw=4 fdc=3<CR>zR4Gzc");
    let rows = ["   a", "-      b", "│      c", "│+ +---  2 lines: d···········", "│      f", "   g", "-      h", "│      i", "   j", "~"];
    check(&e, &[&rows[..], &[" NORMAL  [No Name]", ""]].concat(), (3, 3));
    e.feed_str(":set fdc=1<CR>zRgg");
    let rows = [" a", "-    b", "│    c", "-        d", "2        e", "│    f", " g", "-    h", "│    i", " j"];
    check(&e, &[&rows[..], &[" NORMAL  [No Name]", ""]].concat(), (1, 0));
    e.feed_str(":set nu fdc=2<CR>zMjzojzc");
    check(&e, &["    1 a", "+   2 +--  5 lines: b·········", "    7 g", "+   8 +--  2 lines: h·········", "   10 j", "~", "~", "~", "~", "~", " NORMAL  [No Name]", ""], (6, 1));
    // 'auto': as wide as the deepest fold, at most the number.
    e.feed_str(":set fdc=auto:9<CR>");
    assert_eq!(e.gutter_width(), 6);
    let mut e = ed(&format!("a\n    b {}\n    c\nd", "x".repeat(40)), 30, 7, ":set fdm=indent sw=4 fdc=2<CR>zR");
    check(&e, &["    1 a", "-   2     b xxxxxxxxxxxxxxxxxx", "-     xxxxxxxxxxxxxxxxxxxxxx", "│   3     c", "    4 d", " NORMAL  [No Name]", ""], (6, 0));
    e.feed_str(":set fdc=x<CR>");
    assert!(e.msg.as_ref().is_some_and(|m| m.0 == "E474: Invalid argument: fdc=x"));
}


/// 'list': tabs, leading and trailing blanks and line ends as 'listchars'
/// says, wrapped and not; the cursor on a tab is on its first cell.
#[test]
fn list() {
    let text = "a\tb  \n  \tc\n\n   \nzzzzzzzzzzzzzzzzzzzzzzzz\td";
    let set = ":set nonu list lcs=eol:$,tab:>.,trail:_,lead:~<CR>";
    let e = ed(text, 24, 9, &format!("{set}jfc0ll"));
    let f = check(
        &e,
        &[
            "a>......b__$",
            "~~>.....c$",
            "$",
            "___$",
            "zzzzzzzzzzzzzzzzzzzzzzzz",
            ">.......d$",
            "~",
            " NORMAL  [No Name]",
            "",
        ],
        (2, 1),
    );
    assert_eq!(styles(&f, 0), ".ccccccc.ccc............");
    assert_eq!(styles(&f, 1), "cccccccc.c..............");
    // Three characters for a tab: the last one closes it. Not wrapped, and
    // without `tab:` a tab is blank as ever.
    let e = ed(text, 24, 9, ":set nonu nowrap list lcs=tab:<->,space:.<CR>");
    check(&e, &["a<----->b..", "..<---->c", "", "...", "zzzzzzzzzzzzzzzzzzzzzzzz", "~", "~", " NORMAL  [No Name]", ""], (0, 0));
    let e = ed(text, 24, 9, ":set nonu nowrap list lcs=trail:-<CR>jl");
    check(&e, &["a       b--", "        c", "", "---", "zzzzzzzzzzzzzzzzzzzzzzzz", "~", "~", " NORMAL  [No Name]", ""], (1, 1));
}

/// Full-width spaces are shown ('ideographicspace', on by default), also
/// in a wrapped line; a selection over one is still a selection.
#[test]
fn ideographic_space() {
    let text = "a\u{3000}b\u{3000}\nあ\u{3000}\u{3000}い";
    let mut e = ed(text, 12, 5, ":set nonu<CR>");
    let f = check(&e, &["a　b", "あ　　い", "~", " NORMAL  <e]", ""], (0, 0));
    assert_eq!(styles(&f, 0), ".z.z......");
    assert_eq!(styles(&f, 1), ".zz.....");
    e.feed_str("lv");
    let f = build(&e, 12, 5);
    assert_eq!(styles(&f, 0), ".r.z......");
    e.feed_str("<Esc>:set noideographicspace nowrap<CR>");
    let f = build(&e, 12, 5);
    assert_eq!((styles(&f, 0), styles(&f, 1)), ("..........".to_string(), "........".to_string()));
    // Wrapped at 5 cells: the space that does not fit moves to the next row.
    e.feed_str(":set ids wrap<CR>");
    e.resize(5, 6);
    let f = build(&e, 5, 6);
    assert_eq!((f.row_text(0), styles(&f, 0), styles(&f, 1)), ("a\u{3000}b>".to_string(), ".z.c".to_string(), "z...".to_string()));
    assert_eq!((f.row_text(2), styles(&f, 2)), ("あ\u{3000}>".to_string(), ".zc".to_string()));
}

/// Deep fog: the lines changed from outside (RPC) are in fog, still
/// readable; what the person types is not. When it clears with a screen,
/// the diff opens in a new tab page.
#[test]
fn deep_fog() {
    let mut e = ed("one\ntwo\nthree\nfour", 30, 8, ":set nonu deepfog fogstyle=flat<CR>");
    e.has_screen = true;
    let rpc = |e: &mut Editor, s: &str| kiri::rpc::handle_line(e, s);
    rpc(&mut e, r#"{"id":1,"method":"set_lines","params":{"start":1,"end":2,"lines":["TWO","2b"]}}"#);
    e.feed_str("Gix<Esc>");
    let f = check(&e, &["one", "TWO", "2b", "three", "xfour", "~", " NORMAL  [No Name] [+] [fog]", ""], (0, 4));
    assert_eq!((styles(&f, 0), styles(&f, 1), styles(&f, 2), styles(&f, 4)), (".".repeat(30), "www".to_string() + &".".repeat(27), "ww".to_string() + &".".repeat(28), ".".repeat(30)));
    e.feed_str(":set nodeepfog<CR>");
    check(&e, &[" + [No Name]  [deep fog]", "--- a/[No Name]", "+++ b/[No Name]", "@@ -1,4 +1,5 @@", " one", "-two", " NORMAL  [deep fog]", "deep fog cleared: 1 file(s) ch"], (0, 1));
}

/// `:Fog 2` (#106): the cursor's line and 2 lines above and below are
/// clear, fewer at the top of the file; the fog follows the cursor.
#[cfg(feature = "fogofwar")]
#[test]
fn fog_around() {
    let mut e = ed("a\nb\nc\nd\ne\nf", 20, 8, ":set nonu<CR>:Fog 2<CR>");
    let fogged = &*("f".to_string() + &".".repeat(19));
    let clear = &*".".repeat(20);
    let f = check(&e, &["a", "b", "c", "d", "e", "f", " NORMAL  [No Name]", "the fog rolls in"], (0, 0));
    assert_eq!((0..6).map(|r| styles(&f, r)).collect::<Vec<_>>(), [clear, clear, clear, fogged, fogged, fogged]);
    e.feed_str("4G");
    let f = build(&e, 20, 8);
    assert_eq!((0..6).map(|r| styles(&f, r)).collect::<Vec<_>>(), [fogged, clear, clear, clear, clear, clear]);
}

/// `:Fog paragraph` (#41): outside the paragraph of the cursor is in fog,
/// syntax colours too. `:FogOfWar`: a line an agent changes on the screen
/// is in fog until the person's next key; the status line has the share
/// read.
#[cfg(feature = "fogofwar")]
#[test]
fn fog() {
    let mut e = ed("fn a() {}\n\nfn b() {}\nfn c() {}", 40, 7, ":set nonu fogstyle=flat<CR>:Fog paragraph<CR>");
    e.bufs[0].set_filetype("rust");
    let f = check(&e, &["fn a() {}", "", "fn b() {}", "fn c() {}", "~", " NORMAL  [No Name] rust  unix  1:1  All", "the fog rolls in"], (0, 0));
    let fogged = "f".repeat(9) + &".".repeat(31);
    assert_eq!((styles(&f, 0), styles(&f, 2), styles(&f, 3)), ("cc.c".to_string() + &".".repeat(36), fogged.clone(), fogged.clone()));
    e.feed_str(":Fog<CR>:FogOfWar<CR>");
    kiri::builtin::fogofwar::seen(&mut e);
    kiri::rpc::handle_line(&mut e, r#"{"id":1,"method":"set_lines","params":{"start":2,"end":3,"lines":["fn B() {}"]}}"#);
    let f = check(&e, &["fn a() {}", "", "fn B() {}", "fn c() {}", "~", " NORMAL  [No Name] [+] [read 75%]", "the fog of war rolls in"], (0, 0));
    // Not seen yet: the shroud of `:FogOfWar` (#171).
    assert_eq!((styles(&f, 0), styles(&f, 2)), ("cc.c".to_string() + &".".repeat(36), "k".repeat(9) + &".".repeat(31)));
    kiri::builtin::fogofwar::seen(&mut e);
    let f = build(&e, 40, 7);
    assert_eq!(styles(&f, 2), "cc.c".to_string() + &".".repeat(36));
}

/// Twelve lines of Rust under `:Fog 1`, drawn as 'fogstyle' says.
#[cfg(feature = "fogofwar")]
fn fog_of_style(style: &str) -> Editor {
    let text: String = (0..12).map(|i| format!("fn f{i}() {{ let x = {i}; }}\n")).collect();
    let mut e = ed(text.trim_end(), 40, 14, &format!(":set nonu fogstyle={style}<CR>:Fog 1<CR>"));
    e.bufs[0].set_filetype("rust");
    e
}

/// How the fog looks (#171, 'fogstyle'). `cells`: the fog's colour, and
/// its background in spots where it is thick (not on the lines next to
/// the clear ones).
#[cfg(feature = "fogofwar")]
#[test]
fn fog_styles() {
    let e = fog_of_style("cells");
    let f = build(&e, 40, 14);
    let spots = |f: &Frame, y: usize| f.cells[y * f.w..(y + 1) * f.w].iter().filter(|c| c.style.bg == Some(Color::AnsiValue(237))).count();
    assert_eq!((spots(&f, 0), spots(&f, 2)), (0, 0));
    assert!(spots(&f, 8) > 0);
    assert!(styles(&f, 2).starts_with("ff") && styles(&f, 8).starts_with("ff"));
    assert!(f.fog.is_none());
}

/// `image` (#171, the pictures of the feature `image`): the text keeps its
/// colours, and the frame carries the fog for a picture over the window's
/// text area, with holes at a search match and the cursor; the terminal
/// gets the picture in the frame's synchronized update, and loses it when
/// the fog lifts.
#[cfg(all(feature = "fogofwar", feature = "image"))]
#[test]
fn fog_image() {
    use kiri::mist::{byte, Kind};
    let mut e = fog_of_style("cells");
    e.has_screen = true;
    e.feed_str(":set imageprotocol=kitty fogstyle=image<CR>/let<CR>");
    let f = build(&e, 40, 14);
    assert_eq!(styles(&f, 8), styles(&f, 0));
    let fog = f.fog.as_ref().expect("the fog for the picture");
    assert_eq!((fog.layers.len(), fog.layers[0].win, fog.layers[0].w, fog.layers[0].h), (1, e.win, 40, 12));
    let at = |x: usize, y: usize| fog.cells[y * 40 + x];
    assert_eq!((at(0, 0), at(0, 2), at(0, 3), at(0, 8)), (0, byte(Kind::Focus, 1), byte(Kind::Focus, 2), byte(Kind::Focus, 3)));
    // "let" is a search match: it shows through.
    assert_eq!((at(10, 8), at(9, 8)), (0, byte(Kind::Focus, 3)));

    let mut term = kiri::render::Terminal::default();
    let mut out = Vec::new();
    term.draw(&mut out, &f).unwrap();
    let s = String::from_utf8_lossy(&out);
    let (begin, put, end) = (s.find("\x1b[?2026h").unwrap(), s.find("\x1b_Ga=p,").unwrap(), s.rfind("\x1b[?2026l").unwrap());
    assert!(begin < put && put < end);
    assert!(s.contains("\x1b_Ga=t,f=32,s=40,v=24,"));
    assert!(term.drifting());
    e.feed_str(":Fog<CR>");
    let f = build(&e, 40, 14);
    assert!(f.fog.is_none());
    let mut out = Vec::new();
    term.draw(&mut out, &f).unwrap();
    assert!(String::from_utf8_lossy(&out).contains("\x1b_Ga=d,d=I,"));
    assert!(!term.drifting());
}

/// `:Git diff` (#15): the output opens in a split above, as a diff with
/// its colours.
#[cfg(feature = "git")]
#[test]
fn git_diff() {
    let dir = std::env::temp_dir().join(format!("kiri-screen-git-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=kiri", "-c", "user.email=kiri@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "a.txt"]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("a.txt"), "one\n2\n").unwrap();
    let mut e = ed("", 30, 18, ":set nonu<CR>");
    e.open(&dir.join("a.txt")).unwrap();
    e.feed_str(":Git diff<CR>");
    let f = build(&e, 30, 18);
    let _ = std::fs::remove_dir_all(&dir);
    let rows: Vec<String> = text(&f).lines().take(9).map(String::from).collect();
    let styles: Vec<String> = (0..8).map(|y| styles(&f, y)).collect();
    assert_eq!(rows, ["diff --git a/a.txt b/a.txt", "index 814f4a4..99b356d 100644", "--- a/a.txt", "+++ b/a.txt", "@@ -1,2 +1,2 @@", " one", "-two", "+2", " NORMAL  [git diff]"]);
    assert_eq!(styles, ["c".repeat(26) + "....", "c".repeat(29) + ".", "c".repeat(11) + &".".repeat(19), "c".repeat(11) + &".".repeat(19), "c".repeat(15) + &".".repeat(15), ".".repeat(30), "cccc".to_string() + &".".repeat(26), "cc".to_string() + &".".repeat(28)]);
    // Removed in red, added in green.
    assert_eq!((f.cells[6 * 30].style.fg, f.cells[7 * 30].style.fg), (Some(Color::Red), Some(Color::Green)));
    assert_eq!(f.cursor, (0, 0));
}

/// `:Git blame` (#15): who last changed each line, in a window on the left
/// as wide as its lines; a line not written yet says so.
#[cfg(feature = "git")]
#[test]
fn git_blame() {
    let dir = std::env::temp_dir().join(format!("kiri-screen-blame-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=Kiri", "-c", "user.email=kiri@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&dir)
            .env("GIT_AUTHOR_DATE", "2026-11-18T23:30:00+0900")
            .env("GIT_COMMITTER_DATE", "2026-11-18T23:30:00+0900")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "a.txt"]);
    git(&["commit", "-q", "-m", "first"]);
    let mut e = ed("", 50, 6, ":set nonu<CR>");
    e.open(&dir.join("a.txt")).unwrap();
    e.feed_str("Gothree<Esc>:Git blame<CR>");
    let f = build(&e, 50, 6);
    let _ = std::fs::remove_dir_all(&dir);
    // (The file's status line shows the end of the temporary path.)
    let rows: Vec<String> = text(&f).lines().take(4).map(String::from).collect();
    assert_eq!(
        rows,
        [
            "7b5a394 Kiri              2026-11-18│one",
            "7b5a394 Kiri              2026-11-18│two",
            "0000000 Not Committed Yet           │three",
            "~                                   │~",
        ]
    );
    assert!(text(&f).lines().nth(4).unwrap().starts_with(" NORMAL  [git blame a.txt]          │"));
    assert_eq!(f.cursor, (0, 2));
}

/// Diff mode (#15): a changed line with its changed text, an added line,
/// and filler rows on the side that lacks lines, the two windows aligned
/// (Neovim draws the same, less its fold column).
#[cfg(feature = "diff")]
#[test]
fn diff_mode() {
    let e = ed("one\ntwo\nthree\nfour\nfive", 30, 8, ":set nonu<CR>:diffthis<CR>:vnew<CR>ione<CR>tw0<CR>new<CR>three<CR>five<Esc>:diffthis<CR>");
    let f = check(
        &e,
        &[
            "one            │one",
            "tw0            │two",
            "new            │--------------",
            "three          │three",
            "---------------│four",
            "five           │five",
            " NORMAL  <] [+]│ [No Name]",
            "",
        ],
        (3, 5),
    );
    // The separator is plain, the rest of a line takes its colour.
    assert_eq!(styles(&f, 1), "ddt".to_string() + &"d".repeat(12) + "c" + "ddt" + &"d".repeat(11));
    assert_eq!(styles(&f, 2), "a".repeat(15) + "c" + &"e".repeat(14));
    assert_eq!(styles(&f, 4), "e".repeat(15) + "c" + &"a".repeat(14));
    assert_eq!(styles(&f, 3), ".".repeat(15) + "c" + &".".repeat(14));
}

/// `:copen` (#16): the quickfix list in a window across the bottom, its
/// lines as Neovim writes them (a line that is no error has no place).
#[cfg(feature = "quickfix")]
#[test]
fn quickfix() {
    let mut e = ed("one\ntwo\nthree", 30, 10, ":set nonu<CR>:vs<CR>");
    e.feed_str(r":set makeprg=printf\ 'x.rs:2:3:\ bad\\nnoise\\ny.rs:4:\ w\\n'<CR>:silent make!<CR>:copen 3<CR>");
    let f = check(&e, &["one            │one", "two            │two", "three          │three", "~              │~", " [No Name]     │ [No Name]", "x.rs|2 col 3| bad", "|| noise", "y.rs|4| w", " NORMAL  [Quickfix List]", ""], (0, 5));
    assert_eq!(styles(&f, 4), "n".repeat(15) + "c" + &"n".repeat(14));
}

/// `:Ghostty` (#91): the input line across the top of kiri, and the
/// pass-through mode on the last row. `osascript` is a stand-in.
#[cfg(feature = "ghostty")]
#[test]
fn ghostty_input_line() {
    let dir = std::env::temp_dir().join(format!("kiri-screen-ghostty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("osascript");
    std::fs::write(&fake, "#!/bin/sh\ncat > /dev/null\necho term-1\n").unwrap();
    let mut perm = std::fs::metadata(&fake).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
    std::fs::set_permissions(&fake, perm).unwrap();
    let mut e = ed("one", 40, 10, ":set nonu<CR>");
    (e.ghostty.term, e.ghostty.tty, e.ghostty.osascript) = (Some("ghostty".into()), Some("/dev/ttys999".into()), fake);
    e.feed_str(":Ghostty<CR>ils");
    let f = check(&e, &["ls", "~", "~", " INSERT  <y input] text  unix  1:3  All", "one", "~", "~", "~", " [No Name]         text  unix  1:1  All", "-- INSERT --"], (2, 0));
    assert_eq!(styles(&f, 8), "n".repeat(40));
    e.feed_str("<CR><Esc>:nmap <Space>p <lt>Plug>(kiri-ghostty-passthrough)<CR><Space>p");
    let f = check(&e, &["", "~", "~", " NORMAL  <y input] text  unix  1:1  All", "one", "~", "~", "~", " [No Name]         text  unix  1:1  All", "-- PASS-THROUGH -- (<C-\\><C-n> to leave)"], (0, 0));
    // In bold, as the mode is.
    assert!(f.cells[9 * 40].style.bold);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The kiri of a cell's input line in the Ghostty grid (#103, `kiri
/// --input-for`): the input line is its one window, named by its cell.
#[cfg(feature = "ghostty")]
#[test]
fn grid_input_line() {
    let mut e = ed("", 40, 5, ":set nonu<CR>");
    kiri::builtin::grid::input_for(&mut e, "A3", Some("/nonexistent/k.sock".into()), Some("3".into()));
    e.feed_str("ifix it");
    check(&e, &["fix it", "~", "~", " INSERT  [input 3] text  unix  1:7  All", "-- INSERT --"], (6, 0));
}

/// The agents connected now (#81): their number on the status line of the
/// active window, none when there are none or with 'noshowagents'.
#[test]
fn agents() {
    let mut e = ed("one", 30, 4, ":set nonu<CR>");
    e.agents = 3;
    check(&e, &["one", "~", " NORMAL  [No Name] 霧 3", ""], (0, 0));
    e.feed_str(":silent! set noshowagents<CR>");
    check(&e, &["one", "~", " NORMAL  [No Name]", ""], (0, 0));
    e.feed_str(":set showagents<CR>");
    e.agents = 0;
    check(&e, &["one", "~", " NORMAL  [No Name]", ""], (0, 0));
    // The Claude Code sessions waiting for the person (#104), in yellow.
    e.agents = 3;
    e.waiting = 2;
    let f = check(&e, &["one", "~", " NORMAL  [No Name] 霧 3 !2", ""], (0, 0));
    assert_eq!(styles(&f, 2), format!("{}{}ss{}", "m".repeat(8), "r".repeat(15), "r".repeat(4)));
    e.feed_str(":silent! set noshowagents<CR>");
    check(&e, &["one", "~", " NORMAL  [No Name]", ""], (0, 0));
}

/// Sessions working as equals in the fog (#88): the status line counts its
/// members once someone has joined, down to `[fog 0]`.
#[test]
fn fog_members() {
    let mut e = ed("one", 30, 4, ":set nonu deepfog<CR>");
    check(&e, &["one", "~", " NORMAL  [No Name] [fog]", ""], (0, 0));
    kiri::rpc::handle_line(&mut e, r#"{"id":1,"method":"fog","params":{"join":true}}"#);
    check(&e, &["one", "~", " NORMAL  [No Name] [fog 1]", ""], (0, 0));
    // The fog was not brought by `join`: it stays when the last one leaves.
    kiri::rpc::handle_line(&mut e, r#"{"id":2,"method":"fog","params":{"leave":true}}"#);
    check(&e, &["one", "~", " NORMAL  [No Name] [fog 0]", ""], (0, 0));
    e.feed_str(":set nodeepfog<CR>");
    check(&e, &["one", "~", " NORMAL  [No Name]", "deep fog cleared: nothing chan"], (0, 0));
}
/// A directory listing (#14): directories first and in blue, a marked
/// entry in bold yellow, the cursor line always in `CursorLine` (#99), a
/// question on the command line, and the tree of `:Lexplore` along the
/// left edge, its cursor line kept when another window is active.
#[cfg(feature = "explorer")]
#[test]
fn explorer() {
    let dir = std::env::temp_dir().join(format!("kiri-screen-explorer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub/deep")).unwrap();
    std::fs::write(dir.join("sub/c.txt"), "c\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    let mut e = ed("", 36, 8, ":set nonu<CR>");
    e.open(&dir).unwrap();
    e.feed_str("jcd");
    let f = build(&e, 36, 8);
    let rows: Vec<String> = text(&f).lines().map(String::from).collect();
    assert_eq!((&rows[..3], rows[7].as_str()), (&["sub/".to_string(), "a.txt".into(), "b.txt".into()][..], "Delete 1 entry (a.txt)? [y/N]"));
    assert_eq!(f.cursor, (30, 7));
    assert_eq!((styles(&f, 0), styles(&f, 2)), ("cccc".to_string() + &".".repeat(32), ".".repeat(36)));
    let cul = Some(Color::AnsiValue(236));
    assert_eq!((f.cells[0].style.fg, f.cells[36].style), (Some(Color::Blue), Style { fg: Some(Color::Yellow), bg: cul, bold: true, ..Default::default() }));
    // The cursor line, the whole width, without 'cursorline'.
    assert!(f.cells[36..72].iter().all(|c| c.style.bg == cul) && f.cells[72..108].iter().all(|c| c.style.bg != cul));
    e.feed_str("n<CR>");
    // The tree: the root's line, two cells of indent a level, `+` / `-`;
    // the current file shown, the cursor on its name.
    e.feed_str(&format!(":set nowrap<CR>:e {}/sub/c.txt<CR>", dir.display()));
    e.feed_str(&format!(":Lexplore {}<CR>", dir.display()));
    let f = build(&e, 36, 8);
    let rows: Vec<String> = text(&f).lines().skip(1).take(5).map(String::from).collect();
    assert_eq!(rows, ["- sub/      │~", "  + deep/   │~", "    c.txt   │~", "  a.txt     │~", "  b.txt     │~"]);
    assert_eq!(f.cursor, (4, 3));
    assert_eq!(f.cells[0].style.fg, Some(Color::Blue));
    assert!(f.cells[3 * 36..3 * 36 + 12].iter().all(|c| c.style.bg == cul));
    // In the file's window, the tree keeps its cursor line.
    e.feed_str("<C-w>l");
    let f = build(&e, 36, 8);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(f.cursor, (13, 0));
    assert!(f.cells[3 * 36..3 * 36 + 12].iter().all(|c| c.style.bg == cul));
    assert!(f.cells[13..36].iter().all(|c| c.style.bg != cul));
}



/// 'showmarks': two more columns before the numbers, with the first mark
/// of each line (lowercase first, then the file marks of this buffer).
#[test]
fn show_marks() {
    let mut e = ed("one\ntwo\nthree\nfour", 20, 7, ":silent! set showmarks<CR>jmbmAjjma");
    let f = check(&e, &["    1 one", "b   2 two", "    3 three", "a   4 four", "~", " NORMAL  [No Name]", ""], (6, 3));
    // The mark is in colour, as the number is.
    assert_eq!(&styles(&f, 1)[..6], "cccccc");
    // Without line numbers only the marks' columns are left.
    e.feed_str(":set nonu<CR>:delm b<CR>");
    check(&e, &["  one", "A two", "  three", "a four", "~", " NORMAL  [No Name]", ""], (2, 3));
    e.feed_str(":set noshowmarks<CR>");
    check(&e, &["one", "two", "three", "four", "~", " NORMAL  [No Name]", ""], (0, 3));
}

/// The sign column (#16): the lines of the quickfix entries get a sign in
/// the two cells before the numbers, which 'showmarks' shares (a sign wins
/// over a mark); 'signcolumn' shows it always, only with signs, or never.
#[cfg(feature = "quickfix")]
#[test]
fn sign_column() {
    let dir = std::env::temp_dir().join(format!("kiri-screen-signs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.txt");
    std::fs::write(&a, "one\ntwo\nthree\nfour\n").unwrap();
    std::fs::write(dir.join("errors"), format!("{0}:1:w:x\n{0}:1:e:bad\n{0}:2:w:warn\n{0}:4:n:note\n", a.display())).unwrap();
    let mut e = ed("", 20, 7, "");
    e.open(&a).unwrap();
    e.feed_str(&format!(":set efm=%f:%l:%t:%m makeprg=cat\\ {}<CR>:silent make!<CR>", dir.join("errors").display()));
    let rows = |f: &Frame, n: usize| text(f).lines().take(n).map(String::from).collect::<Vec<_>>();
    let f = build(&e, 20, 7);
    assert_eq!(rows(&f, 5), ["E>  1 one", "W>  2 two", "    3 three", "I>  4 four", "~"]);
    assert_eq!(f.cursor, (6, 0));
    // Errors red, warnings yellow, the others blue.
    let fg = |f: &Frame, y: usize| (f.cells[y * f.w].style.fg, f.cells[y * f.w + 1].style.fg);
    assert_eq!([fg(&f, 0), fg(&f, 1), fg(&f, 3)], [(Some(Color::Red), Some(Color::Red)), (Some(Color::Yellow), Some(Color::Yellow)), (Some(Color::Blue), Some(Color::Blue))]);
    // Without numbers only the column is left.
    e.feed_str(":set nonu<CR>");
    assert_eq!(rows(&build(&e, 20, 7), 4), ["E>one", "W>two", "  three", "I>four"]);
    // 'showmarks' uses the same two cells; the sign wins on line 1.
    e.feed_str(":set nu<CR>:silent! set showmarks<CR>ma3Gmb");
    let f = build(&e, 20, 7);
    assert_eq!(rows(&f, 4), ["E>  1 one", "W>  2 two", "b   3 three", "I>  4 four"]);
    assert_eq!(f.cursor, (6, 2));
    // 'signcolumn=no': the marks are left.
    e.feed_str(":set scl=no<CR>");
    assert_eq!(rows(&build(&e, 20, 7), 4), ["a   1 one", "    2 two", "b   3 three", "    4 four"]);
    e.feed_str(":set noshowmarks<CR>");
    assert_eq!(rows(&build(&e, 20, 7), 2), ["  1 one", "  2 two"]);
    // A window on a buffer without signs has no column ('signcolumn=auto'),
    // unless 'signcolumn=yes'.
    e.feed_str(":set scl=auto<CR>:vsplit<CR>:enew<CR>");
    let f = build(&e, 20, 7);
    assert_eq!(rows(&f, 2), ["  1       │E>  1 one", "~         │W>  2 two"]);
    e.feed_str(":set scl=yes<CR>");
    assert_eq!(rows(&build(&e, 20, 7), 2), ["    1     │E>  1 one", "~         │W>  2 two"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A popup (#33): a box over the windows, the query with the cursor, the
/// chosen item marked; a wide character half under its edge is blanked.
#[test]
fn popup() {
    let row = format!("a{}", "日本語のテキスト".repeat(3));
    let mut e = ed(&format!("{row}\n{row}\n{row}\n{row}\n{row}\n{row}"), 30, 10, ":set nonu<CR>");
    e.open_popup(kiri::popup::Popup::new("Pick", kiri::popup::Owner::Info, ["apple", "banana", "a/very/long/path/to/a/file.rs"].map(String::from).to_vec()));
    e.feed_str("<C-n>");
    // The box starts at column 2: the 日 under its left edge is blanked
    // (column 1), so is the half after its right edge (column 28).
    let f = check(&e, &[
        "a日本語のテキスト日本語のテキ>",
        "ス┌─ Pick ─────────────────┐",
        "a │ >                      │ >",
        "ス│ apple                  │",
        "a │ banana                 │ >",
        "ス│ …ong/path/to/a/file.rs │",
        "a └────────────────── 3/3 ─┘ >",
        "スト日本語のテキスト",
        " NORMAL  [No Name]",
        "",
    ], (6, 2));
    // The chosen item is marked across the box.
    assert_eq!(&styles(&f, 4)[3..27], "c".repeat(24));
    // Narrowed: "apple" first (a run of two), the box only as high as
    // the items.
    e.feed_str("ap");
    check(&e, &[
        "a日本語のテキスト日本語のテキ>",
        "スト日本語のテキスト",
        "a ┌─ Pick ─────────────────┐ >",
        "ス│ > ap                   │",
        "a │ apple                  │ >",
        "ス│ …ong/path/to/a/file.rs │",
        "a └────────────────── 2/3 ─┘ >",
        "スト日本語のテキスト",
        " NORMAL  [No Name]",
        "",
    ], (8, 3));
}
/// The switches in a popup (#43): a mark on the ones on, the name, what
/// it is; a long line keeps its start. `<CR>` turns one and the popup
/// stays, the mark moved.
#[cfg(feature = "toggles")]
#[test]
fn toggles() {
    let mut e = ed("one\ntwo", 44, 12, ":set nonu<CR>:Toggles<CR>number");
    let screen = |mark: &str| {
        let nu = if mark == " " { "" } else { "  1 " };
        vec![
            format!("{nu}one"),
            format!("{}two", nu.replace('1', "2")),
            "~ ┌─ Toggles ────────────────────────────┐".into(),
            "~ │ > number                             │".into(),
            format!("~ │ {mark} number            line numbers     │"),
            "~ │   relativenumber    relative line n… │".into(),
            "~ │   showmarks         marks beside th… │".into(),
            // How many there are depends on the features built.
            format!("~ └─────────────────────────────── 3/{} ─┘", kiri::builtin::toggles::ROWS.len()),
            "~".into(),
            "~".into(),
            " NORMAL  [No Name]     text  unix  1:1  All".into(),
            "".into(),
        ]
    };
    let lines = screen(" ");
    check(&e, &lines.iter().map(String::as_str).collect::<Vec<_>>(), (12, 3));
    // On: the line numbers are drawn under the popup at once.
    e.feed_str("<CR>");
    let lines = screen("✓");
    check(&e, &lines.iter().map(String::as_str).collect::<Vec<_>>(), (12, 3));
    e.feed_str("<Esc>");
    assert!(e.popup.is_none() && e.set.number);
}

/// `:Diagram` without its program (#36): the Mermaid source in a popup and
/// how to get the program on the message line, not an error. The source
/// has its colours.
#[cfg(feature = "diagram")]
#[test]
fn diagram_missing() {
    let e = ed("graph TD\n  a --> b", 48, 8, ":set nonu ft=mermaid diagramprg=/no/such/mmdc<CR>:Diagram<CR>");
    let f = check(&e, &[
        "graph TD",
        "  a ┌─ Mermaid ────────────────────────────┐",
        "~   │ >                                    │",
        "~   │ graph TD                             │",
        "~   │   a --> b                            │",
        "~   └──────────────────────────────── 2/2 ─┘",
        " NORMAL  [No Name]      mermaid  unix  1:1  All",
        "'diagramprg': /no/such/mmdc is not installed",
    ], (8, 2));
    assert!(!styles(&f, 7).contains('e'));
    assert_eq!(&styles(&f, 0)[..5], "ccccc");
}


/// Tab pages: the tab line appears with the second one, and the windows
/// move down a row. The label has the number of windows, `+` for a modified
/// buffer, and the name with its directories cut short.
#[test]
fn tabline() {
    let mut e = ed("one\ntwo", 34, 7, "");
    e.bufs[0].set_path("src/a.rs".into());
    e.feed_str(":vsplit<CR>:tabnew<CR>ix<Esc>");
    let f = check(&e, &[" 2 s/a.rs  + [No Name]", "  1 x", "~", "~", "~", " NORMAL  [No Name] [+]", ""], (4, 1));
    // The current tab page stands out from the bar.
    assert_eq!(styles(&f, 0), format!("{}{}{}", "n".repeat(10), ".".repeat(13), "n".repeat(11)));
    // Back in the first one: its two windows, one row shorter than before.
    e.feed_str("gT");
    check(&e, &[" 2 s/a.rs  + [No Name]", "  1 one          │  1 one", "  2 two          │  2 two", "~                │~", "~                │~", " NORMAL  src/a.rs│ src/a.rs", ""], (4, 1));
    e.feed_str(":tabonly<CR>:only<CR>");
    check(&e, &["  1 one", "  2 two", "~", "~", "~", " NORMAL  src/a.rs", ""], (4, 0));
}

/// Wrapped: a tab runs on into the next row, and a double-width character
/// that does not fit in the last cell goes to the next row, leaving `>`.
#[test]
fn wide() {
    let e = ed(WIDE, 20, 6, ":set nonu<CR>");
    check(
        &e,
        &[
            "日本語のテキスト",
            "    x^Ay^?",
            "aあいうえおかきくけ>",
            "こさしすせそ",
            " NORMAL  [No Name]",
            "",
        ],
        (0, 0),
    );
}

/// 'nowrap', scrolled right: a double-width character cut by the left edge
/// shows as a space;
/// control characters as `^A`, `^?`.
#[test]
fn wide_scroll() {
    let e = ed(WIDE, 20, 4, ":set nonu nowrap<CR>j$");
    let f = check(
        &e,
        &[
            " スト        x^Ay^?",
            "かきくけこさしすせそ",
            " NORMAL  [No Name]",
            "",
        ],
        (18, 1),
    );
    assert_eq!(styles(&f, 0), "............cc.cc.");
}

/// Relative numbers, absolute on the cursor line, which is highlighted.
#[test]
fn rnu() {
    let e = ed("a\nb\nc\nd\ne", 20, 7, ":set rnu cul<CR>jj");
    let f = check(
        &e,
        &[
            "  2 a",
            "  1 b",
            "  3 c",
            "  1 d",
            "  2 e",
            " NORMAL  [No Name]",
            "",
        ],
        (4, 2),
    );
    assert_eq!(styles(&f, 1), "cccc................");
    assert_eq!(styles(&f, 2), "cccccccccccccccccccc");
}

/// Search matches, and a Visual selection ending on a line break.
#[test]
fn search_visual() {
    let e = ed("foo bar\nbaz foo\nqux", 20, 6, "/foo<CR>vj");
    let f = check(
        &e,
        &[
            "  1 foo bar",
            "  2 baz foo",
            "  3 qux",
            "~",
            " VISUAL  [No Name]",
            "-- VISUAL --",
        ],
        (7, 2),
    );
    assert_eq!(styles(&f, 0), "ccccsss.............");
    assert_eq!(styles(&f, 1), "cccc....sssr........");
    assert_eq!(styles(&f, 2), "ccccrrrr............");
}

/// Incremental search while typing the pattern; the cursor is on the command line.
#[test]
fn incsearch() {
    let e = ed("foo bar\nbaz foo\nqux", 20, 6, "/ba");
    let f = check(
        &e,
        &[
            "  1 foo bar",
            "  2 baz foo",
            "  3 qux",
            "~",
            " COMMAND  [No Name]",
            "/ba",
        ],
        (3, 5),
    );
    assert_eq!(styles(&f, 0), "cccc....ii..........");
    assert_eq!(styles(&f, 4), "mmmmmmmmmrrrrrrrrrrr");
}

/// A long path is cut from the left to keep the position part; modified, `dos`, percentage.
#[test]
fn status() {
    let e = status_editor();
    let f = check(
        &e,
        &[
            " 18 let x17 = 17; // n",
            " 19 let x18 = 18; // n",
            " 20 et x19 = 19; // n",
            " 21 let x20 = 20; // n",
            " NORMAL  <name/main.rs [+] rust  dos  20:1  47%",
            "",
        ],
        (4, 2),
    );
    assert_eq!(styles(&f, 4), "mmmmmmmmrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr");
}

/// An error message, cut at the screen edge.
#[test]
fn error() {
    let e = ed("abc", 20, 4, ":nope<CR>");
    let f = check(
        &e,
        &[
            "  1 abc",
            "~",
            " NORMAL  [No Name]",
            "E492: Not an editor",
        ],
        (4, 0),
    );
    assert_eq!(styles(&f, 3), "eeeeeeeeeeeeeeeeeeee");
}

/// A message of several lines covers the bottom rows and asks for Enter.
#[test]
fn multiline() {
    let e = {
        let mut e = ed("abc", 30, 6, "");
        e.bufs.push(Buffer::from_text("x"));
        e.feed_str(":ls<CR>");
        e
    };
    let f = check(
        &e,
        &[
            "  1 abc",
            "~",
            "~",
            "  1 %a   \"[No Name]\" line 1",
            "  2      \"[No Name]\" line 1",
            "Press ENTER to continue",
        ],
        (4, 0),
    );
    assert_eq!(styles(&f, 5), "ccccccccccccccccccccccc.......");
}

/// Pending keys go right of `recording @a`, not over it.
#[test]
fn pending() {
    let e = ed("abc", 20, 4, "qa2d");
    check(
        &e,
        &[
            "  1 abc",
            "~",
            " NORMAL  [No Name]",
            "recording @a 2d",
        ],
        (4, 0),
    );
}

/// Split windows: separators, the active status line and the inactive ones.
#[test]
fn splits() {
    let e = ed("one\ntwo", 24, 9, ":vs<CR>:sp<CR>");
    let f = check(
        &e,
        &[
            "  1 one     │  1 one",
            "  2 two     │  2 two",
            "~           │~",
            " NORMAL  <e]│~",
            "  1 one     │~",
            "  2 two     │~",
            "~           │~",
            " [No Name]  │ [No Name]",
            "",
        ],
        (4, 0),
    );
    assert_eq!(styles(&f, 3), "mmmmmmmmrrrrcc..........");
    assert_eq!(styles(&f, 7), "nnnnnnnnnnnncnnnnnnnnnnn");
}

/// Too small to draw anything.
#[test]
fn tiny() {
    let e = ed("abc", 3, 2, "");
    check(
        &e,
        &[
            "",
            "",
        ],
        (0, 0),
    );
}

/// The smallest screen with a text row.
#[test]
fn minimal() {
    let e = ed("abc", 8, 3, "");
    check(
        &e,
        &[
            "  1 abc",
            " NORMAL",
            "",
        ],
        (4, 0),
    );
}


/// 'wrap': a long line continues on the next rows, with an empty number
/// column; the cursor line is highlighted on all of its rows.
#[test]
fn wrap_cursorline() {
    let e = ed(&format!("short\n{}\nend", "z".repeat(70)), 24, 8, ":set cul<CR>j");
    let f = check(
        &e,
        &[
            "  1 short",
            "  2 zzzzzzzzzzzzzzzzzzzz",
            "    zzzzzzzzzzzzzzzzzzzz",
            "    zzzzzzzzzzzzzzzzzzzz",
            "    zzzzzzzzzz",
            "  3 end",
            " NORMAL  [No Name]",
            "",
        ],
        (4, 1),
    );
    for y in 1..=4 {
        assert_eq!(styles(&f, y), "c".repeat(24));
    }
    assert_eq!(styles(&f, 5), "cccc....................");
}

/// A line that does not fit at the bottom ends in `@@@` (Neovim's
/// 'display' "lastline").
#[test]
fn wrap_lastline() {
    let e = ed(&format!("short\n{}\nend", "z".repeat(70)), 20, 6, ":set nonu<CR>");
    check(
        &e,
        &[
            "short",
            "zzzzzzzzzzzzzzzzzzzz",
            "zzzzzzzzzzzzzzzzzzzz",
            "zzzzzzzzzzzzzzzzz@@@",
            " NORMAL  [No Name]",
            "",
        ],
        (0, 0),
    );
}

/// A line taller than the window is shown from the row that keeps the
/// cursor in view, marked `<<<` (Neovim's skipcol).
#[test]
fn wrap_tall_line() {
    let e = ed(&format!("a\n{}\nb", "0123456789".repeat(20)), 20, 6, ":set nonu<CR>j$");
    check(
        &e,
        &[
            "<<<34567890123456789",
            "01234567890123456789",
            "01234567890123456789",
            "b",
            " NORMAL  [No Name]",
            "",
        ],
        (19, 2),
    );
}


/// Visual block: only the block's columns are highlighted, on a short line
/// as far as it goes.
#[test]
fn visual_block() {
    let e = ed("abcdef\nab\nabcdef", 20, 6, ":set nonu<CR>l<C-v>jjl");
    let f = check(&e, &["abcdef", "ab", "abcdef", "~", " V-BLOCK  [No Name]", "-- VISUAL BLOCK --"], (2, 2));
    assert_eq!(styles(&f, 0), ".rr.................");
    assert_eq!(styles(&f, 1), ".r..................");
    assert_eq!(styles(&f, 2), ".rr.................");
}

/// Colour schemes (#62): `:highlight` changes a group and what links to
/// it; `:colorscheme desert` in 256 colours and, with 'termguicolors', in
/// 24-bit colour; a group with only a gui colour in 256 colours.
#[test]
fn colours() {
    let mut e = ed("let x = 1; // n\n\u{3000}", 20, 5, ":set ft=rust notgc<CR>");
    let cell = |e: &Editor, x: usize, y: usize| build(e, 20, 5).cells[y * 20 + x].style;
    let rgb = |r, g, b| Some(Color::Rgb { r, g, b });
    // The default look: `let` a keyword, `// n` a comment, `　` shown.
    assert_eq!((cell(&e, 4, 0).fg, cell(&e, 15, 0).fg, cell(&e, 4, 1).bg), (Some(Color::Magenta), Some(Color::DarkGrey), Some(Color::DarkGreen)));
    e.feed_str(":hi Comment ctermfg=1 cterm=italic,underline<CR>:hi! link Statement Type<CR>:hi KiriIdeographicSpace ctermbg=darkmagenta<CR>");
    e.feed_str(":hi StatusLine ctermfg=0 ctermbg=7 cterm=NONE<CR>");
    let c = cell(&e, 15, 0);
    assert_eq!((c.fg, c.italic, c.underline), (Some(Color::DarkRed), true, true));
    // `Keyword` links to `Statement`, which now links to `Type`.
    assert_eq!((cell(&e, 4, 0).fg, cell(&e, 4, 1).bg), (Some(Color::Yellow), Some(Color::DarkMagenta)));
    assert_eq!(cell(&e, 12, 3), Style { fg: Some(Color::Black), bg: Some(Color::Grey), ..Default::default() });
    e.feed_str(":hi Nope<CR>");
    // (The full-width space counts as trailing white space here.)
    check(&e, &["  1 let x = 1; // n", "  2", "~", " NORMAL  [No Name]", "E411: Highlight grou"], (4, 0));
    // desert, in 256 colours: Normal under everything, the text unchanged.
    e.feed_str(":colorscheme desert<CR>:colo<CR>");
    check(&e, &["  1 let x = 1; // n", "  2", "~", " NORMAL  [No Name]", "desert"], (4, 0));
    let a = Color::AnsiValue;
    assert_eq!((cell(&e, 19, 0).fg, cell(&e, 19, 0).bg), (Some(a(231)), Some(a(236))));
    assert_eq!((cell(&e, 15, 0).fg, cell(&e, 15, 0).italic), (Some(a(81)), false));
    assert_eq!((cell(&e, 4, 0).fg, cell(&e, 4, 0).bold, cell(&e, 0, 0).fg), (Some(a(186)), true, Some(a(226))));
    assert_eq!((cell(&e, 0, 2).fg, cell(&e, 0, 2).bg), (Some(a(81)), Some(a(239))));
    assert_eq!((cell(&e, 12, 3).fg, cell(&e, 12, 3).bg), (Some(a(236)), Some(a(144))));
    // The mode badge is kiri's own group, which desert leaves as it is.
    assert_eq!(cell(&e, 1, 3).bg, Some(Color::Blue));
    // 'termguicolors': desert's gui colours.
    e.feed_str(":set tgc<CR>");
    assert_eq!((cell(&e, 19, 0).bg, cell(&e, 15, 0).fg), (rgb(0x33, 0x33, 0x33), rgb(0x6d, 0xce, 0xeb)));
    // default has cterm colours only: the same with 'termguicolors'.
    e.feed_str(":colo default<CR>");
    assert_eq!((cell(&e, 19, 0).bg, cell(&e, 15, 0).fg, cell(&e, 4, 0).fg), (None, Some(Color::DarkGrey), Some(Color::Magenta)));
    // Only a gui colour: as it is, or the nearest of the 256 colours.
    e.feed_str(":hi clear Comment<CR>:hi Comment guifg=#ff8700<CR>");
    assert_eq!(cell(&e, 15, 0).fg, rgb(0xff, 0x87, 0));
    e.feed_str(":set notgc<CR>");
    assert_eq!(cell(&e, 15, 0).fg, Some(a(208)));
    e.feed_str(":colo nosuch<CR>");
    assert_eq!(text(&build(&e, 20, 5)).lines().last(), Some("E185: Cannot find co"));
}


/// Gaslight (#39): the question before writing over a file changed
/// outside, and the warning of a check (Vim's line, then kiri's).
#[cfg(feature = "gaslight")]
#[test]
fn gaslight() {
    let dir = std::env::temp_dir().join(format!("kiri-screen-gaslight-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("a.txt");
    std::fs::write(&p, "one\n").unwrap();
    let mut e = ed("", 100, 6, "");
    e.has_screen = true;
    e.open(&p).unwrap();
    std::fs::write(&p, "outside\n").unwrap();
    e.feed_str("x:w<CR>");
    let f = build(&e, 100, 6);
    assert_eq!(text(&f).lines().last(), Some("WARNING: The file has been changed since reading it!!! Do you really want to write to it (y/n)?"));
    assert_eq!(f.cursor, (95, 5));
    e.feed_str("n:set noar<CR>:checktime<CR>");
    let f = build(&e, 200, 6);
    let (t, w12) = (text(&f), format!("W12: Warning: File \"{}\" has changed and the buffer was changed in Vim as well", p.display()));
    assert_eq!(t.lines().skip(3).collect::<Vec<_>>(), [w12.as_str(), "your memory and the file disagree (1 line): :Gaslight shows how", "Press ENTER to continue"]);
    assert_eq!(styles(&f, 3).chars().next(), Some('e'));
    std::fs::remove_dir_all(&dir).unwrap();
}


/// `:BrainFog` (#40): where things stand, in a split above, its first line
/// saying how much is waiting.
#[cfg(feature = "brainfog")]
#[test]
fn brain_fog() {
    let e = ed("one\ntwo\nthree", 50, 14, ":set nonu<CR>2Gx:BrainFog<CR>");
    let f = build(&e, 50, 14);
    let t = text(&f);
    let rows: Vec<&str> = t.lines().collect();
    assert_eq!(rows[..6], ["1 thing is waiting for you behind the fog", "Last edits", "  [No Name]:2  wo", "Unsaved", "  [No Name]", "Where you were"]);
    assert!(rows[6].starts_with(" NORMAL  [brain fog]"));
    assert_eq!((rows[7], rows[13]), ("one", "1 thing is waiting for you behind the fog"));
    assert_eq!(f.cursor, (0, 0));
}

/// The text of the window that is not the active one (the preview), and
/// its rectangle's left column.
#[cfg(feature = "preview")]
fn preview_pane(e: &Editor, f: &Frame) -> Vec<String> {
    let id = e.wins.iter().find(|w| w.id != e.win).expect("a preview window").id;
    let r = e.win_rect(id);
    (r.y..r.y + r.text_h())
        .map(|y| f.cells[y * f.w + r.x..y * f.w + r.x + r.text_w()].iter().map(|c| c.sym.as_str()).collect::<String>().trim_end().to_string())
        .collect()
}

/// The Markdown preview (#35): headings with their level, nested and
/// numbered lists, on the right of the source.
#[cfg(feature = "preview")]
#[test]
fn preview_headings_and_lists() {
    let mut e = ed("# Title\n## Sub *it*\n- a\n  - b\n1. one\n1. two", 60, 10, ":set nonu<CR>:Preview<CR>");
    kiri::builtin::preview::refresh(&mut e);
    let f = build(&e, 60, 10);
    assert_eq!(preview_pane(&e, &f)[..7], ["# Title", "## Sub it", "• a", "  ◦ b", "1. one", "2. two", "~"]);
    let id = e.wins.iter().find(|w| w.id != e.win).unwrap().id;
    let x = e.win_rect(id).x;
    let cell = |x: usize, y: usize| f.cells[y * 60 + x].style;
    // The heading bold in its level's colour, its `#` grey; the emphasis
    // in italics.
    assert_eq!((cell(x + 2, 0).fg, cell(x + 2, 0).bold), (Some(Color::Magenta), true));
    assert_eq!((cell(x, 0).fg, cell(x + 3, 1).fg), (Some(Color::DarkGrey), Some(Color::Blue)));
    assert!(cell(x + 7, 1).italic && cell(x + 7, 1).bold);
    // The cursor stays in the source.
    assert_eq!(f.cursor, (0, 0));
    assert!(text(&f).contains("[preview [No Name]]"));
}

/// A table with full-width characters lined up, and a code block in its
/// language's colours on a background.
#[cfg(feature = "preview")]
#[test]
fn preview_table_and_code() {
    let mut e = ed("| 名前 | n |\n|--|--:|\n| 日本語 | 1 |\n\n```rust\nlet x = 1;\n```", 60, 10, ":set nonu<CR>:Preview<CR>");
    kiri::builtin::preview::refresh(&mut e);
    let f = build(&e, 60, 10);
    assert_eq!(preview_pane(&e, &f)[..6], ["名前   │ n", "───────┼──", "日本語 │ 1", "", "  rust", "  let x = 1;"]);
    let id = e.wins.iter().find(|w| w.id != e.win).unwrap().id;
    let x = e.win_rect(id).x;
    let cell = |x: usize, y: usize| f.cells[y * 60 + x].style;
    assert!(cell(x, 0).bold);
    assert_eq!((cell(x + 2, 5).fg, cell(x + 2, 5).bg), (Some(Color::Magenta), Some(Color::AnsiValue(235))));
    assert_eq!(cell(x + 13, 5).bg, Some(Color::AnsiValue(235)));
}

/// This repository's README.md and CLAUDE.md: the preview is made, drawn
/// and scrolled without a panic, and its map from source lines never goes
/// back.
#[cfg(feature = "preview")]
#[test]
fn preview_of_this_repository() {
    for name in ["README.md", "CLAUDE.md"] {
        let mut e = ed("", 100, 40, "");
        e.open(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap();
        e.exec_ex("Preview").unwrap();
        let src = e.buf().id;
        let n = e.buf().line_count();
        for keys in ["", "50%", "G", "gg"] {
            e.feed_str(keys);
            kiri::builtin::preview::refresh(&mut e);
            build(&e, 100, 40);
        }
        let id = e.wins.iter().find(|w| w.id != e.win).unwrap().buf;
        let doc = kiri::builtin::preview::doc(&e, e.bufs[id].id).expect("a preview");
        assert_eq!(doc.map.len(), n, "{name}");
        assert!(doc.map.windows(2).all(|w| w[0] <= w[1]), "{name}");
        assert_eq!(e.buf().id, src);
    }
}


/// Pictures in the terminal (#34): a PNG in the Markdown preview and in an
/// image buffer is drawn as placeholder cells in the colour of its image
/// id (with and without 'termguicolors'), sent to the terminal once, and
/// deleted when 'imageprotocol' is none. The size in cells comes from the
/// terminal running the tests, so it is read from the preview.
#[cfg(all(feature = "preview", feature = "image"))]
#[test]
fn pictures() {
    use kiri::builtin::picture;
    let dir = std::env::temp_dir().join(format!("kiri-screen-pictures-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend(400u32.to_be_bytes());
    png.extend(200u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0]);
    std::fs::write(dir.join("a.png"), &png).unwrap();
    std::fs::write(dir.join("doc.md"), "# P\n\n![a](a.png)\n\nafter").unwrap();
    let (w, h) = (60, 16);
    let mut e = ed("", w, h, ":set nonu imageprotocol=kitty<CR>");
    e.has_screen = true;
    e.open(&dir.join("doc.md")).unwrap();
    e.exec_ex("Preview").unwrap();
    kiri::builtin::preview::refresh(&mut e);
    let pid = e.wins.iter().find(|w| w.id != e.win).unwrap().id;
    let pbuf = e.bufs[e.win_state(pid).0].id;
    let (line, path, cols, rows) = kiri::builtin::preview::doc(&e, pbuf).unwrap().pictures[0].clone();
    assert_eq!(path, dir.join("a.png"));
    let r = e.win_rect(pid);
    assert!(cols >= 1 && cols <= r.text_w() && rows >= 1 && rows <= r.text_h() / 2, "{cols}×{rows}");
    // Sent once, before the frame.
    let sent = picture::prepare(&mut e);
    assert_eq!(sent, picture::transmit(1, &path, cols, rows));
    assert_eq!(picture::prepare(&mut e), "");
    for tgc in ["tgc", "notgc"] {
        e.exec_ex(&format!("set {tgc}")).unwrap();
        let f = build(&e, w, h);
        let pane = preview_pane(&e, &f);
        assert!(pane[line - 1].starts_with("image: a.png (400×200)"), "{pane:?}");
        for k in 0..rows {
            let y = r.y + line + k;
            for c in 0..cols {
                let cell = &f.cells[y * w + r.x + c];
                assert_eq!((cell.sym.as_str(), cell.style.fg), (picture::cell(k, c).as_str(), Some(Color::AnsiValue(1))), "{tgc} {k} {c}");
            }
            assert_eq!(f.cells[y * w + r.x + cols].sym, " ");
        }
        // To the terminal: the colour as a 256-colour index.
        let mut out = Vec::new();
        kiri::render::Terminal::default().draw(&mut out, &f).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains(&format!("\x1b[38;5;1m{}", picture::cell(0, 0))), "{tgc}");
        assert!(pane[line + rows..].iter().any(|l| l == "after"), "{pane:?}");
    }
    // An image buffer: the picture in the rows under its text (the id of
    // the preview's, out of view now, is free again).
    e.exec_ex("only").unwrap();
    e.open(&dir.join("a.png")).unwrap();
    let sent = picture::prepare(&mut e);
    assert!(sent.starts_with(&format!("{}\x1b_Ga=t,t=f,f=100,i=1,", picture::delete(1))), "{sent:?}");
    let f = build(&e, w, h);
    // (The first line, a long temporary path, may wrap.)
    let n = (0..h).find(|&y| f.cells[y * w].sym.starts_with('\u{10EEEE}')).unwrap_or_else(|| panic!("{}", text(&f)));
    assert!(n >= e.buf().line_count());
    assert_eq!(f.cells[n * w].style.fg, Some(Color::AnsiValue(1)));
    // 'imageprotocol' none: deleted, and the rows are as before.
    e.exec_ex("set imageprotocol=none").unwrap();
    assert_eq!(picture::prepare(&mut e), picture::delete(1));
    let f = build(&e, w, h);
    assert_eq!(f.row_text(n).trim_end(), "~");
    assert_eq!(picture::quit(&mut e), "");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `:help` (#94): the contents in a window above, named by its language
/// and file, with Markdown's colours.
#[cfg(feature = "help")]
#[test]
fn help() {
    let e = ed("one", 40, 8, ":set helplang=en,ja nonumber<CR>:help<CR>");
    let f = check(
        &e,
        &[
            "# kiri help",
            "",
            "kiri is an editor of its own that you@@@",
            " NORMAL  [help en/index.md]",
            "one",
            "~",
            " [No Name]         text  unix  1:1  All",
            "",
        ],
        (0, 0),
    );
    assert!(styles(&f, 0).starts_with("ccccccccccc"), "{}", styles(&f, 0));
}

/// The status cell of the Ghostty grid (#103, `kiri --status`): the agents
/// by cell (not the viewers), those waiting for the person in the error
/// colour and counted as `!N`; the fog with its members and files; a
/// lookout's problems (#102); a resident (#157) listed, not counted. Paths
/// under kiri's directory are relative.
#[cfg(feature = "ghostty")]
#[test]
fn status_cell() {
    use kiri::builtin::status::Status;
    use serde_json::json;
    let st = Status {
        agents: vec![
            // Not Claude Code: its kind after its name (#167).
            json!({"connection": 3, "name": "work-2", "agent": "agy", "role": "agent", "cell": 2, "state": "working", "file": "/w/src/ex.rs", "idle_s": 3.2}),
            json!({"connection": 2, "name": "worker-1", "role": "agent", "cell": "1", "state": "permission", "file": "/w/src/editor.rs", "idle_s": 12.0}),
            json!({"connection": 5, "name": "kiri status", "role": "viewer", "idle_s": 0.0}),
            json!({"connection": 6, "name": "check", "role": "lookout", "idle_s": 1.0, "report": [
                {"path": "/w/src/ex.rs", "line": 12, "col": 5, "severity": "error", "text": "mismatched types"},
                {"path": null, "line": null, "col": null, "severity": "warning", "text": "slow"},
            ]}),
            json!({"connection": 7, "role": "agent", "file": "/elsewhere/a/very/long/path/notes.md", "idle_s": 75.0}),
            json!({"connection": 8, "name": "hana", "role": "resident", "file": "/w/README.md", "idle_s": 2.0}),
            // A session the hooks told of, whose bridge has not connected.
            json!({"connection": null, "name": null, "role": "agent", "agent_pid": 4242, "agent": "claude", "cell": null, "state": "reply", "state_s": 30.0, "idle_s": null, "file": null}),
        ],
        fog: json!({"deepfog": true, "members": 2, "files": [{"path": "/w/src/ex.rs", "added": 12, "removed": 3}]}),
        cwd: Some("/w".into()),
    };
    let pal = kiri::builtin::highlight::Highlights::default().palette(false);
    let f = st.frame(44, 14, &pal, 0.5);
    assert_eq!(
        text(&f),
        [
            "agents 4  !2  [fog 2]",
            " 1 worker-1    permission src/editor.rs  12s",
            " 2 work-2 agy  working    src/ex.rs       3s",
            " - check       lookout                    1s",
            " - #7          -          …ath/notes.md   1m",
            " - hana        resident   README.md       2s",
            " - claude 4242 reply                     30s",
            "",
            "fog: 1 file changed",
            "  +12 -3 src/ex.rs",
            "",
            "check: 2 problems",
            "  E src/ex.rs:12:5 mismatched types",
            "  W slow",
        ]
        .join("\n")
    );
    assert_eq!(styles(&f, 1), "e".repeat(26) + &".".repeat(13) + "ccccc");
    assert!(styles(&f, 2).starts_with(&".".repeat(26)), "{}", styles(&f, 2));
    assert!(styles(&f, 5).starts_with(&".".repeat(26)), "{}", styles(&f, 5));
    assert!(styles(&f, 6).starts_with(&"e".repeat(26)), "{}", styles(&f, 6));
    assert_eq!(&styles(&f, 0)[10..12], "ee");
    assert_eq!(&styles(&f, 12)[2..3], "c");
    // Too many lines for the cell: the last row counts the rest.
    let f = st.frame(44, 4, &pal, 0.5);
    assert_eq!(f.row_text(3).trim_end(), "… 11 more");
    // Nobody, no fog.
    let f = Status::default().frame(20, 2, &pal, 0.0);
    assert_eq!(text(&f), "agents 0\nno agents");
    // A connection's note (#256), a viewer's too, first; cut to the width.
    let st = Status {
        agents: vec![
            json!({"connection": 5, "name": "kiri hub", "role": "viewer", "idle_s": 0.0, "note": "エディタ見直し ▸ Qiita記事作成"}),
            json!({"connection": 2, "name": "w", "role": "agent", "cell": "1", "idle_s": 1.0, "note": null}),
        ],
        ..Status::default()
    };
    let f = st.frame(24, 3, &pal, 0.0);
    assert_eq!(text(&f), "エディタ見直し ▸ Qiita…\nagents 1\n 1 w    -             1s");
}

