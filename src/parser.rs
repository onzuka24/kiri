//! Incremental parser for Normal / Visual mode key sequences:
//! `["x][count]operator[count](motion|textobject|operator)` and simple commands.

use crate::key::{self, Key};
use crate::register;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    LineStart,
    FirstNonBlank,
    LineEnd,
    WordFwd(bool),
    WordBack(bool),
    WordEnd(bool),
    WordEndBack(bool),
    GotoLine,
    GotoFirst,
    Find { c: char, fwd: bool, till: bool },
    RepeatFind(bool),
    MatchPair,
    ParaFwd,
    ParaBack,
    ScreenTop,
    ScreenMid,
    ScreenBottom,
    SearchNext(bool),
    SearchWord(bool),
    NextLine,
    PrevLine,
    CurLine,
    Mark(char, bool),
    /// `/` or `?` after an operator (or in Visual mode): prompts for a pattern.
    SearchPrompt(bool),
    /// `gj` / `gk`: down / up a screen row ('wrap').
    ScreenDown,
    ScreenUp,
    /// `g0` / `g$`: start / end of the screen row.
    ScreenLineStart,
    ScreenLineEnd,
    /// `]c` / `[c`: the next / previous change in diff mode.
    DiffChange(bool),
    /// `zj` / `zk` (`updown`), `]z` / `[z`: to a fold's start or end (#61).
    Fold { updown: bool, fwd: bool },
}

impl Motion {
    pub fn is_jump(self) -> bool {
        use Motion::*;
        matches!(
            self,
            GotoLine | GotoFirst | MatchPair | ParaFwd | ParaBack | ScreenTop | ScreenMid | ScreenBottom | SearchNext(_) | SearchWord(_) | Mark(..) | SearchPrompt(_) | DiffChange(_) | Fold { .. }
        )
    }

    /// Goes to the first non-blank only with 'startofline'; otherwise keeps
    /// the desired column (Neovim's default).
    pub fn honours_sol(self) -> bool {
        use Motion::*;
        matches!(self, GotoLine | GotoFirst | ScreenTop | ScreenMid | ScreenBottom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Dedent,
    Lower,
    Upper,
    Toggle,
    /// `gq`: format, cursor on the last formatted line.
    Format,
    /// `gw`: format, cursor stays on its text.
    FormatKeep,
    /// `<Plug>(kiri-comment)` (`gc`): toggle comments, always by lines.
    Comment,
    /// `zf`: make a fold of the lines (#61). Not a change.
    Fold,
    /// `zd` / `zD` (recursive) in Visual mode: delete the folds there.
    FoldDelete(bool),
}

impl Op {
    /// Changes the text (`.` repeats it, it makes an undo step).
    pub fn changes(self) -> bool {
        !matches!(self, Op::Yank | Op::Fold | Op::FoldDelete(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextObj {
    Word(bool),
    Quote(char),
    Bracket(char, char),
    Para,
    /// `<Plug>(kiri-comment-object)`: the comment lines around the cursor.
    Comment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Motion(Motion),
    Object(TextObj, bool),
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertAt {
    Before,
    After,
    LineStart,
    LineEnd,
    Below,
    Above,
    Col0,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    HalfDown,
    HalfUp,
    PageDown,
    PageUp,
    LineDown,
    LineUp,
    Center,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Move(Motion),
    Op { op: Op, count2: Option<usize>, target: Target },
    Insert(InsertAt),
    ReplaceChar(char),
    ReplaceMode,
    ToggleCaseChar,
    Put { after: bool },
    Join { spaces: bool },
    Undo,
    Redo,
    Repeat,
    Visual,
    VisualLine,
    VisualBlock,
    Reselect,
    CmdLine,
    Search { fwd: bool },
    Scroll(Scroll),
    WriteQuit,
    QuitForce,
    SetMark(char),
    Increment(i64),
    FileInfo,
    Interrupt,
    Record(char),
    StopRecord,
    PlayMacro(char),
    /// `g-` / `g+`: to the text state before / after, in time.
    Earlier,
    Later,
    /// `g;` / `g,`: back / forward in the change list (#40).
    #[cfg(feature = "brainfog")]
    ChangeOlder,
    #[cfg(feature = "brainfog")]
    ChangeNewer,
    /// `gt` / `gT`: the next tab page (or number `count`) / `count` back.
    TabNext,
    TabPrev,
    /// `CTRL-W {c}`: window command (`CTRL-W CTRL-x` and arrows normalised to `x`).
    Window(char),
    /// `CTRL-O` / `CTRL-I` (`<Tab>`): back / forward in the jump list.
    JumpOlder,
    JumpNewer,
    /// `CTRL-^`: the alternate file.
    AltFile,
    /// `do` / `dp` (`true`): `:diffget` / `:diffput` at the cursor.
    DiffGetPut(bool),
    /// `zo` `zc` `za` `zR` ...: the fold command after `z` (#61).
    Fold(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub count: Option<usize>,
    pub reg: Option<char>,
    pub act: Act,
}

impl Cmd {
    /// Commands that modify text and are therefore repeatable with `.`.
    pub fn is_change(&self) -> bool {
        match self.act {
            Act::Op { op, .. } => op.changes(),
            Act::Insert(_)
            | Act::ReplaceChar(_)
            | Act::ReplaceMode
            | Act::ToggleCaseChar
            | Act::Put { .. }
            | Act::Join { .. }
            | Act::Increment(_) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VAct {
    Move(Motion),
    Object(TextObj, bool),
    Op(Op, VForce),
    /// `o`: to the other end of the area.
    Swap,
    /// `O`: in a block, to the other corner on the same line (else like `o`).
    SwapCorner,
    Mode(VMode),
    /// `I` / `A` in a block (`true`: append).
    BlockInsert(bool),
    /// `gv`: swap with the previous Visual area.
    Reselect,
    Exit,
    ReplaceChar(char),
    Join(bool),
    /// `p` (`false`) or `P` (`true`, keeps the registers as they are).
    Put(bool),
    CmdLine,
    Scroll(Scroll),
    /// A fold command after `z` (#61): `zo` `zO` `zc` `zC` on the selected
    /// lines, the others as in Normal mode.
    Fold(char),
}

/// How an uppercase Visual operator widens the area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VForce {
    No,
    /// `S`, `R`: whole lines.
    Line,
    /// `X`, `Y`: whole lines; a block stays a block (Neovim).
    LineOrBlock,
    /// `D`, `C`: whole lines; a block runs to the end of each line.
    LineOrEol,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VMode {
    Char,
    Line,
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VCmd {
    pub count: Option<usize>,
    pub reg: Option<char>,
    pub act: VAct,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Parsed<T> {
    Incomplete,
    Invalid,
    Done(T),
}

enum P<T> {
    Inc,
    Bad,
    Ok(T),
}

fn count_at(keys: &[Key], i: &mut usize) -> Option<usize> {
    let mut n: Option<usize> = None;
    while let Some(Key::Char(c @ '0'..='9')) = keys.get(*i) {
        if *c == '0' && n.is_none() {
            break;
        }
        n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add(*c as usize - '0' as usize));
        *i += 1;
    }
    n
}

/// Leading `"x` and count prefixes, in any order.
fn prefix(keys: &[Key], i: &mut usize) -> P<(Option<usize>, Option<char>)> {
    let mut reg = None;
    let mut count = None;
    loop {
        if let Some(Key::Char('"')) = keys.get(*i) {
            match keys.get(*i + 1) {
                None => return P::Inc,
                Some(Key::Char(c)) if register::valid_name(*c) => {
                    reg = Some(*c);
                    *i += 2;
                    continue;
                }
                _ => return P::Bad,
            }
        }
        let save = *i;
        if let Some(n) = count_at(keys, i) {
            count = Some(count.unwrap_or(1) * n);
        }
        if *i == save {
            return P::Ok((count, reg));
        }
    }
}

fn char_arg(k: Option<&Key>) -> P<char> {
    match k {
        None => P::Inc,
        Some(Key::Char(c)) => P::Ok(*c),
        Some(Key::Tab) => P::Ok('\t'),
        Some(Key::Enter) => P::Ok('\n'),
        _ => P::Bad,
    }
}

fn parse_motion(keys: &[Key], i: usize) -> P<Motion> {
    use Key::*;
    use Motion as M;
    let Some(&k) = keys.get(i) else { return P::Inc };
    P::Ok(match k {
        Char('h') | Left | Backspace | Ctrl('h') => M::Left,
        Char('l') | Right | Char(' ') => M::Right,
        Char('j') | Down | Ctrl('n') | Ctrl('j') => M::Down,
        Char('k') | Up | Ctrl('p') => M::Up,
        Char('0') | Home => M::LineStart,
        Char('^') => M::FirstNonBlank,
        Char('$') | End => M::LineEnd,
        Char('w') => M::WordFwd(false),
        Char('W') => M::WordFwd(true),
        Char('b') => M::WordBack(false),
        Char('B') => M::WordBack(true),
        Char('e') => M::WordEnd(false),
        Char('E') => M::WordEnd(true),
        Char('G') => M::GotoLine,
        Char('%') => M::MatchPair,
        Char('}') => M::ParaFwd,
        Char('{') => M::ParaBack,
        Char('H') => M::ScreenTop,
        Char('M') => M::ScreenMid,
        Char('L') => M::ScreenBottom,
        Char('n') => M::SearchNext(false),
        Char('N') => M::SearchNext(true),
        Char('*') => M::SearchWord(true),
        Char('#') => M::SearchWord(false),
        Char('+') | Enter => M::NextLine,
        Char('-') => M::PrevLine,
        Char('_') => M::CurLine,
        Char('/') => M::SearchPrompt(true),
        Char('?') => M::SearchPrompt(false),
        Char(';') => M::RepeatFind(false),
        Char(',') => M::RepeatFind(true),
        Char(c @ ('f' | 'F' | 't' | 'T')) => match char_arg(keys.get(i + 1)) {
            P::Ok(t) => M::Find { c: t, fwd: c == 'f' || c == 't', till: c == 't' || c == 'T' },
            P::Inc => return P::Inc,
            P::Bad => return P::Bad,
        },
        Char(c @ ('\'' | '`')) => match keys.get(i + 1) {
            None => return P::Inc,
            Some(Char(m)) => M::Mark(*m, c == '\''),
            _ => return P::Bad,
        },
        Char(c @ (']' | '[')) => match keys.get(i + 1) {
            None => return P::Inc,
            Some(Char('c')) if cfg!(feature = "diff") => M::DiffChange(c == ']'),
            Some(Char('z')) => M::Fold { updown: false, fwd: c == ']' },
            _ => return P::Bad,
        },
        Char('g') => match keys.get(i + 1) {
            None => return P::Inc,
            Some(Char('g')) => M::GotoFirst,
            Some(Char('j') | Down) => M::ScreenDown,
            Some(Char('k') | Up) => M::ScreenUp,
            Some(Char('0') | Home) => M::ScreenLineStart,
            Some(Char('$') | End) => M::ScreenLineEnd,
            Some(Char('e')) => M::WordEndBack(false),
            Some(Char('E')) => M::WordEndBack(true),
            _ => return P::Bad,
        },
        Char('z') => match keys.get(i + 1) {
            None => return P::Inc,
            Some(Char(c @ ('j' | 'k'))) => M::Fold { updown: true, fwd: *c == 'j' },
            _ => return P::Bad,
        },
        _ => return P::Bad,
    })
}

fn parse_textobj(keys: &[Key], i: usize) -> P<(TextObj, bool)> {
    let around = keys[i] == Key::Char('a');
    let obj = match keys.get(i + 1) {
        None => return P::Inc,
        Some(Key::Char(c)) => match c {
            'w' => TextObj::Word(false),
            'W' => TextObj::Word(true),
            '"' | '\'' | '`' => TextObj::Quote(*c),
            '(' | ')' | 'b' => TextObj::Bracket('(', ')'),
            '{' | '}' | 'B' => TextObj::Bracket('{', '}'),
            '[' | ']' => TextObj::Bracket('[', ']'),
            '<' | '>' => TextObj::Bracket('<', '>'),
            'p' => TextObj::Para,
            _ => return P::Bad,
        },
        _ => return P::Bad,
    };
    P::Ok((obj, around))
}

fn scroll_key(k: Key) -> Option<Scroll> {
    Some(match k {
        Key::Ctrl('d') => Scroll::HalfDown,
        Key::Ctrl('u') => Scroll::HalfUp,
        Key::Ctrl('f') | Key::PageDown => Scroll::PageDown,
        Key::Ctrl('b') | Key::PageUp => Scroll::PageUp,
        Key::Ctrl('e') => Scroll::LineDown,
        Key::Ctrl('y') => Scroll::LineUp,
        _ => return None,
    })
}

/// What the keys typed so far wait for: this decides which mappings apply
/// to the next key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// A command (a count or a register may have been typed).
    Command,
    /// The motion or text object of an operator.
    Operator,
    /// The rest of a command or an argument (`f{char}`, `g…`, `"x`): never
    /// mapped.
    Char,
}

pub fn waits_for(keys: &[Key], visual: bool) -> Wait {
    use Key::*;
    let mut i = 0;
    if !matches!(prefix(keys, &mut i), P::Ok(_)) {
        return Wait::Char;
    }
    let Some(&k) = keys.get(i) else { return Wait::Command };
    if visual {
        return Wait::Char;
    }
    let oplen = match (k, keys.get(i + 1)) {
        (Char('d' | 'c' | 'y' | '>' | '<') | Key::Builtin(key::Builtin::Comment), _) => 1,
        (Char('g'), Some(Char('u' | 'U' | '~' | 'q' | 'w'))) | (Char('z'), Some(Char('f'))) => 2,
        _ => return Wait::Char,
    };
    let mut j = i + oplen;
    count_at(keys, &mut j);
    if j == keys.len() {
        Wait::Operator
    } else {
        Wait::Char
    }
}

pub fn parse_normal(keys: &[Key]) -> Parsed<Cmd> {
    use Key::*;
    let mut i = 0;
    let (count, reg) = match prefix(keys, &mut i) {
        P::Inc => return Parsed::Incomplete,
        P::Bad => return Parsed::Invalid,
        P::Ok(x) => x,
    };
    let Some(&k) = keys.get(i) else { return Parsed::Incomplete };
    let done = |act| Parsed::Done(Cmd { count, reg, act });
    let op_target = |op, target| done(Act::Op { op, count2: None, target });

    // Operators.
    let op = match k {
        Char('d') => Some((Op::Delete, 1)),
        Char('c') => Some((Op::Change, 1)),
        Char('y') => Some((Op::Yank, 1)),
        Char('>') => Some((Op::Indent, 1)),
        Char('<') => Some((Op::Dedent, 1)),
        Key::Builtin(key::Builtin::Comment) => Some((Op::Comment, 1)),
        Key::Builtin(key::Builtin::CommentLine) => return op_target(Op::Comment, Target::Line),
        Char('g') => match keys.get(i + 1) {
            None => return Parsed::Incomplete,
            Some(Char('u')) => Some((Op::Lower, 2)),
            Some(Char('U')) => Some((Op::Upper, 2)),
            Some(Char('~')) => Some((Op::Toggle, 2)),
            Some(Char('q')) => Some((Op::Format, 2)),
            Some(Char('w')) => Some((Op::FormatKeep, 2)),
            _ => None,
        },
        Char('z') => match keys.get(i + 1) {
            None => return Parsed::Incomplete,
            Some(Char('f')) => Some((Op::Fold, 2)),
            // `zF`: like `zfzf`, for count lines.
            Some(Char('F')) => return op_target(Op::Fold, Target::Line),
            _ => None,
        },
        _ => None,
    };
    if let Some((op, oplen)) = op {
        let mut j = i + oplen;
        let count2 = count_at(keys, &mut j);
        let Some(&k2) = keys.get(j) else { return Parsed::Incomplete };
        let line = Parsed::Done(Cmd { count, reg, act: Act::Op { op, count2, target: Target::Line } });
        // (`zff` is `zf` and `f{char}`: only `zfzf` takes lines.)
        if k2 == keys[i + oplen - 1] && op != Op::Fold {
            return line;
        }
        if oplen == 2 && k2 == keys[i] {
            match keys.get(j + 1) {
                None => return Parsed::Incomplete,
                Some(k3) if *k3 == keys[i + 1] => return line,
                _ => {}
            }
        }
        // `do` / `dp` are not a delete (Vim's `nv_diffgetput`).
        if cfg!(feature = "diff") && op == Op::Delete && count2.is_none() && matches!(k2, Char('o' | 'p')) {
            return done(Act::DiffGetPut(k2 == Char('p')));
        }
        if k2 == Key::Builtin(key::Builtin::CommentObject) {
            return Parsed::Done(Cmd { count, reg, act: Act::Op { op, count2, target: Target::Object(TextObj::Comment, false) } });
        }
        if let Char('i' | 'a') = k2 {
            return match parse_textobj(keys, j) {
                P::Inc => Parsed::Incomplete,
                P::Bad => Parsed::Invalid,
                P::Ok((o, a)) => Parsed::Done(Cmd { count, reg, act: Act::Op { op, count2, target: Target::Object(o, a) } }),
            };
        }
        return match parse_motion(keys, j) {
            P::Inc => Parsed::Incomplete,
            P::Bad => Parsed::Invalid,
            P::Ok(m) => Parsed::Done(Cmd { count, reg, act: Act::Op { op, count2, target: Target::Motion(m) } }),
        };
    }

    if let Some(s) = scroll_key(k) {
        return done(Act::Scroll(s));
    }
    if k == Ctrl('w') {
        // A count may also follow CTRL-W (`CTRL-W 5 +`), as in Vim.
        let mut j = i + 1;
        let count2 = count_at(keys, &mut j);
        let c = match keys.get(j) {
            None => return Parsed::Incomplete,
            Some(Char(c)) => *c,
            Some(Ctrl(c)) if *c != 'c' => *c,
            Some(Up) => 'k',
            Some(Down) => 'j',
            Some(Left | Backspace) => 'h',
            Some(Right) => 'l',
            Some(_) => return Parsed::Invalid,
        };
        return Parsed::Done(Cmd { count: count2.or(count), reg, act: Act::Window(c) });
    }
    let next = keys.get(i + 1);
    let act = match k {
        Char('i') => Act::Insert(InsertAt::Before),
        Char('a') => Act::Insert(InsertAt::After),
        Char('I') => Act::Insert(InsertAt::LineStart),
        Char('A') => Act::Insert(InsertAt::LineEnd),
        Char('o') => Act::Insert(InsertAt::Below),
        Char('O') => Act::Insert(InsertAt::Above),
        Char('x') | Delete => return op_target(Op::Delete, Target::Motion(Motion::Right)),
        Char('X') => return op_target(Op::Delete, Target::Motion(Motion::Left)),
        Char('s') => return op_target(Op::Change, Target::Motion(Motion::Right)),
        Char('S') => return op_target(Op::Change, Target::Line),
        Char('D') => return op_target(Op::Delete, Target::Motion(Motion::LineEnd)),
        Char('C') => return op_target(Op::Change, Target::Motion(Motion::LineEnd)),
        Char('Y') => return op_target(Op::Yank, Target::Line),
        Char('r') => match char_arg(next) {
            P::Inc => return Parsed::Incomplete,
            P::Bad => return Parsed::Invalid,
            P::Ok(c) => Act::ReplaceChar(c),
        },
        Char('R') => Act::ReplaceMode,
        Char('~') => Act::ToggleCaseChar,
        Char('p') => Act::Put { after: true },
        Char('P') => Act::Put { after: false },
        Char('J') => Act::Join { spaces: true },
        Char('u') => Act::Undo,
        Ctrl('r') => Act::Redo,
        Ctrl('o') => Act::JumpOlder,
        Ctrl('^') => Act::AltFile,
        Ctrl('i') | Tab => Act::JumpNewer,
        Char('.') => Act::Repeat,
        Char('v') => Act::Visual,
        Char('V') => Act::VisualLine,
        Ctrl('v') => Act::VisualBlock,
        Char(':') => Act::CmdLine,
        Char('/') => Act::Search { fwd: true },
        Char('?') => Act::Search { fwd: false },
        Ctrl('a') => Act::Increment(1),
        Ctrl('x') => Act::Increment(-1),
        Ctrl('g') => Act::FileInfo,
        Ctrl('c') => Act::Interrupt,
        Char('z') => match next {
            None => return Parsed::Incomplete,
            Some(Char('z' | '.')) => Act::Scroll(Scroll::Center),
            Some(Char('t') | Enter) => Act::Scroll(Scroll::Top),
            Some(Char('b' | '-')) => Act::Scroll(Scroll::Bottom),
            Some(Char(c @ ('o' | 'O' | 'c' | 'C' | 'a' | 'A' | 'v' | 'M' | 'R' | 'm' | 'r' | 'i' | 'n' | 'N' | 'x' | 'X' | 'd' | 'D' | 'E'))) => Act::Fold(*c),
            Some(Char('j' | 'k')) => match parse_motion(keys, i) {
                P::Ok(m) => Act::Move(m),
                _ => return Parsed::Invalid,
            },
            _ => return Parsed::Invalid,
        },
        Char('Z') => match next {
            None => return Parsed::Incomplete,
            Some(Char('Z')) => Act::WriteQuit,
            Some(Char('Q')) => Act::QuitForce,
            _ => return Parsed::Invalid,
        },
        // A count or register before `q` is ignored, as in Vim (`2qa`).
        Char('q') => match next {
            None => return Parsed::Incomplete,
            Some(Char(c)) if c.is_ascii_alphanumeric() || *c == '"' => Act::Record(*c),
            _ => return Parsed::Invalid,
        },
        Char('@') => match next {
            None => return Parsed::Incomplete,
            Some(Char(c)) if c.is_ascii_alphanumeric() || *c == '@' || *c == ':' || *c == '"' => Act::PlayMacro(*c),
            _ => return Parsed::Invalid,
        },
        Char('m') => match next {
            None => return Parsed::Incomplete,
            Some(Char(c)) if c.is_ascii_alphabetic() || *c == '\'' || *c == '`' => Act::SetMark(*c),
            _ => return Parsed::Invalid,
        },
        Char('g') => match next {
            Some(Char('J')) => Act::Join { spaces: false },
            Some(Char('I')) => Act::Insert(InsertAt::Col0),
            Some(Char('v')) => Act::Reselect,
            Some(Char('-')) => Act::Earlier,
            Some(Char('+')) => Act::Later,
            #[cfg(feature = "brainfog")]
            Some(Char(';')) => Act::ChangeOlder,
            #[cfg(feature = "brainfog")]
            Some(Char(',')) => Act::ChangeNewer,
            Some(Char('t')) => Act::TabNext,
            Some(Char('T')) => Act::TabPrev,
            _ => match parse_motion(keys, i) {
                P::Inc => return Parsed::Incomplete,
                P::Bad => return Parsed::Invalid,
                P::Ok(m) => Act::Move(m),
            },
        },
        _ => match parse_motion(keys, i) {
            P::Inc => return Parsed::Incomplete,
            P::Bad => return Parsed::Invalid,
            P::Ok(m) => Act::Move(m),
        },
    };
    done(act)
}

pub fn parse_visual(keys: &[Key]) -> Parsed<VCmd> {
    use Key::*;
    let mut i = 0;
    let (count, reg) = match prefix(keys, &mut i) {
        P::Inc => return Parsed::Incomplete,
        P::Bad => return Parsed::Invalid,
        P::Ok(x) => x,
    };
    let Some(&k) = keys.get(i) else { return Parsed::Incomplete };
    let done = |act| Parsed::Done(VCmd { count, reg, act });
    if let Some(s) = scroll_key(k) {
        return done(VAct::Scroll(s));
    }
    let next = keys.get(i + 1);
    let act = match k {
        Esc | Ctrl('c') => VAct::Exit,
        Char('d' | 'x') | Delete => VAct::Op(Op::Delete, VForce::No),
        Char('X') => VAct::Op(Op::Delete, VForce::LineOrBlock),
        Char('D') => VAct::Op(Op::Delete, VForce::LineOrEol),
        Char('y') => VAct::Op(Op::Yank, VForce::No),
        Char('Y') => VAct::Op(Op::Yank, VForce::LineOrBlock),
        Char('c' | 's') => VAct::Op(Op::Change, VForce::No),
        Char('C') => VAct::Op(Op::Change, VForce::LineOrEol),
        Char('S' | 'R') => VAct::Op(Op::Change, VForce::Line),
        Char('>') => VAct::Op(Op::Indent, VForce::No),
        Char('<') => VAct::Op(Op::Dedent, VForce::No),
        Char('~') => VAct::Op(Op::Toggle, VForce::No),
        Char('u') => VAct::Op(Op::Lower, VForce::No),
        Char('U') => VAct::Op(Op::Upper, VForce::No),
        Key::Builtin(key::Builtin::Comment) => VAct::Op(Op::Comment, VForce::No),
        Char('J') => VAct::Join(true),
        Char('o') => VAct::Swap,
        Char('O') => VAct::SwapCorner,
        Char('v') => VAct::Mode(VMode::Char),
        Char('V') => VAct::Mode(VMode::Line),
        Ctrl('v') => VAct::Mode(VMode::Block),
        Char('I') => VAct::BlockInsert(false),
        Char('A') => VAct::BlockInsert(true),
        Char('p') => VAct::Put(false),
        Char('P') => VAct::Put(true),
        Char(':') => VAct::CmdLine,
        Char('r') => match char_arg(next) {
            P::Inc => return Parsed::Incomplete,
            P::Bad => return Parsed::Invalid,
            P::Ok(c) => VAct::ReplaceChar(c),
        },
        Char('z') if matches!(next, Some(Char('f' | 'F'))) => VAct::Op(Op::Fold, VForce::No),
        Char('z') if matches!(next, Some(Char('d' | 'D'))) => VAct::Op(Op::FoldDelete(next == Some(&Char('D'))), VForce::No),
        Char('z') if matches!(next, Some(Char('o' | 'O' | 'c' | 'C' | 'a' | 'A' | 'v' | 'M' | 'R' | 'm' | 'r' | 'i' | 'n' | 'N' | 'x' | 'X'))) => match next {
            Some(Char(c)) => VAct::Fold(*c),
            _ => return Parsed::Invalid,
        },
        Char('g') => match next {
            None => return Parsed::Incomplete,
            Some(Char('J')) => VAct::Join(false),
            Some(Char('v')) => VAct::Reselect,
            Some(Char('u')) => VAct::Op(Op::Lower, VForce::No),
            Some(Char('U')) => VAct::Op(Op::Upper, VForce::No),
            Some(Char('~')) => VAct::Op(Op::Toggle, VForce::No),
            Some(Char('q')) => VAct::Op(Op::Format, VForce::No),
            Some(Char('w')) => VAct::Op(Op::FormatKeep, VForce::No),
            _ => match parse_motion(keys, i) {
                P::Inc => return Parsed::Incomplete,
                P::Bad => return Parsed::Invalid,
                P::Ok(m) => VAct::Move(m),
            },
        },
        Char('i' | 'a') => match parse_textobj(keys, i) {
            P::Inc => return Parsed::Incomplete,
            P::Bad => return Parsed::Invalid,
            P::Ok((o, a)) => VAct::Object(o, a),
        },
        _ => match parse_motion(keys, i) {
            P::Inc => return Parsed::Incomplete,
            P::Bad => return Parsed::Invalid,
            P::Ok(m) => VAct::Move(m),
        },
    };
    done(act)
}

/// Every key kiri takes, by the name of its help topic (#94): Normal mode
/// bare (`dd`, `<C-w>s`), Visual mode with `v_`, Insert mode with `i_`, the
/// command line with `c_`; text objects bare (`iw`); `{…}` stands for one
/// key of any kind (`f{char}`). The keys of `map.rs`'s default mappings are
/// not here (they are mappings). `builtin::help`'s tests keep this list the
/// same as what `parse_normal`, `parse_visual`, Insert mode and the command
/// line take, and check that the help has a topic for each, in both
/// languages: a key added here (or to the parser) needs its topic too.
pub const KEYS: &[&str] = &[
    // Motions.
    "h", "<Left>", "<BS>", "<C-h>", "l", "<Right>", "<Space>", "j", "<Down>", "<C-n>", "<C-j>", "k", "<Up>", "<C-p>",
    "0", "<Home>", "^", "$", "<End>", "w", "W", "b", "B", "e", "E", "ge", "gE", "G", "gg", "%", "{", "}", "H", "M", "L",
    "n", "N", "*", "#", "+", "<CR>", "-", "_", "/", "?", ";", ",", "f{char}", "F{char}", "t{char}", "T{char}",
    "'{mark}", "`{mark}", "]c", "[c", "]z", "[z", "zj", "zk", "gj", "g<Down>", "gk", "g<Up>", "g0", "g<Home>", "g$", "g<End>",
    // Operators, and the same on whole lines.
    "d", "c", "y", ">", "<", "gu", "gU", "g~", "gq", "gw", "zf", "dd", "cc", "yy", ">>", "<<", "zF",
    // Text objects (after an operator, or in Visual mode).
    "iw", "aw", "iW", "aW", "i\"", "a\"", "i'", "a'", "i`", "a`", "i(", "a(", "i)", "a)", "ib", "ab",
    "i{", "a{", "i}", "a}", "iB", "aB", "i[", "a[", "i]", "a]", "i<", "a<", "i>", "a>", "ip", "ap",
    // Changes and other commands.
    "i", "a", "I", "A", "o", "O", "gI", "x", "<Del>", "X", "s", "S", "D", "C", "Y", "r{char}", "R", "~", "p", "P",
    "J", "gJ", "u", "<C-r>", "g-", "g+", "g;", "g,", ".", "v", "V", "<C-v>", "gv", ":", "<C-a>", "<C-x>", "<C-g>",
    "<C-c>", "<C-o>", "<C-i>", "<Tab>", "<C-^>", "gt", "gT", "q{reg}", "@{reg}", "m{mark}", "\"{reg}", "ZZ", "ZQ", "do", "dp",
    // Scrolling.
    "<C-d>", "<C-u>", "<C-f>", "<PageDown>", "<C-b>", "<PageUp>", "<C-e>", "<C-y>", "zz", "z.", "zt", "z<CR>", "zb", "z-",
    // Folds.
    "zo", "zO", "zc", "zC", "za", "zA", "zv", "zM", "zR", "zm", "zr", "zi", "zn", "zN", "zx", "zX", "zd", "zD", "zE",
    // Windows.
    "<C-w>s", "<C-w>S", "<C-w>v", "<C-w>n", "<C-w>c", "<C-w>q", "<C-w>o", "<C-w>w", "<C-w>W", "<C-w>t", "<C-w>b",
    "<C-w>T", "<C-w>p", "<C-w>h", "<C-w>j", "<C-w>k", "<C-w>l", "<C-w>=", "<C-w>+", "<C-w>-", "<C-w>>", "<C-w><",
    "<C-w>_", "<C-w>|",
    // Visual mode.
    "v_<Esc>", "v_<C-c>", "v_d", "v_x", "v_<Del>", "v_X", "v_D", "v_y", "v_Y", "v_c", "v_s", "v_C", "v_S", "v_R",
    "v_>", "v_<", "v_~", "v_u", "v_U", "v_J", "v_gJ", "v_o", "v_O", "v_v", "v_V", "v_<C-v>", "v_I", "v_A", "v_p",
    "v_P", "v_:", "v_r{char}", "v_gv", "v_gu", "v_gU", "v_g~", "v_gq", "v_gw", "v_zf", "v_zF", "v_zd", "v_zD",
    // Insert mode.
    "i_<Esc>", "i_<C-c>", "i_<CR>", "i_<C-j>", "i_<C-m>", "i_<Tab>", "i_<C-i>", "i_<BS>", "i_<C-h>", "i_<Del>",
    "i_<C-w>", "i_<C-u>", "i_<C-t>", "i_<C-d>", "i_<C-r>", "i_<Left>", "i_<Right>", "i_<Up>", "i_<Down>", "i_<Home>", "i_<End>",
    // The command line.
    "c_<Esc>", "c_<C-c>", "c_<CR>", "c_<C-m>", "c_<C-j>", "c_<BS>", "c_<C-h>", "c_<C-u>", "c_<C-w>", "c_<Up>", "c_<Down>",
    "c_<Tab>", "c_<C-r>",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> Parsed<Cmd> {
        parse_normal(&Key::parse_seq(s))
    }

    #[test]
    fn grammar() {
        assert_eq!(n("d"), Parsed::Incomplete);
        assert_eq!(n("2"), Parsed::Incomplete);
        assert_eq!(n("\"a"), Parsed::Incomplete);
        assert!(matches!(n("\"a3dd"), Parsed::Done(Cmd { count: Some(3), reg: Some('a'), act: Act::Op { op: Op::Delete, target: Target::Line, .. } })));
        assert!(matches!(n("d2w"), Parsed::Done(Cmd { act: Act::Op { count2: Some(2), target: Target::Motion(Motion::WordFwd(false)), .. }, .. })));
        assert!(matches!(n("ci("), Parsed::Done(Cmd { act: Act::Op { op: Op::Change, target: Target::Object(TextObj::Bracket('(', ')'), false), .. }, .. })));
        assert!(matches!(n("gUU"), Parsed::Done(Cmd { act: Act::Op { op: Op::Upper, target: Target::Line, .. }, .. })));
        assert!(matches!(n("gugu"), Parsed::Done(Cmd { act: Act::Op { op: Op::Lower, target: Target::Line, .. }, .. })));
        assert!(matches!(n("dgg"), Parsed::Done(Cmd { act: Act::Op { target: Target::Motion(Motion::GotoFirst), .. }, .. })));
        assert!(matches!(n("dt)"), Parsed::Done(Cmd { act: Act::Op { target: Target::Motion(Motion::Find { c: ')', fwd: true, till: true }), .. }, .. })));
        assert!(matches!(n("0"), Parsed::Done(Cmd { count: None, act: Act::Move(Motion::LineStart), .. })));
        assert!(matches!(n("10j"), Parsed::Done(Cmd { count: Some(10), act: Act::Move(Motion::Down), .. })));
        assert_eq!(n("dq"), Parsed::Invalid);
        assert_eq!(n("z"), Parsed::Incomplete);
        // Diff mode's keys (#15) are unknown keys in a build without it.
        for s in ["]c", "[c", "do", "dp"] {
            assert_eq!(n(s) == Parsed::Invalid, !cfg!(feature = "diff"), "{s}");
        }
    }

    fn done(s: &str) -> Cmd {
        match n(s) {
            Parsed::Done(c) => c,
            other => panic!("{s}: {other:?}"),
        }
    }

    #[test]
    fn counts_and_registers() {
        // Both counts are kept; the editor multiplies them.
        assert!(matches!(done("2d3w").act, Act::Op { count2: Some(3), .. }));
        assert_eq!(done("2d3w").count, Some(2));
        // Register and count in either order.
        for s in ["3\"ayy", "\"a3yy"] {
            let c = done(s);
            assert_eq!((c.count, c.reg), (Some(3), Some('a')), "{s}");
        }
        assert_eq!(n("\""), Parsed::Incomplete);
        assert_eq!(n("\"%"), Parsed::Invalid);
        // `0` is a motion, except inside a count.
        assert_eq!(n("1"), Parsed::Incomplete);
        assert_eq!(n("10"), Parsed::Incomplete);
        assert_eq!(done("d0").act, Act::Op { op: Op::Delete, count2: None, target: Target::Motion(Motion::LineStart) });
    }

    #[test]
    fn incomplete_and_invalid() {
        for s in ["d", "di", "df", "g", "gu", "r", "q", "Z", "m", "@", "\"a", "<C-w>", "<C-w>3", "z"] {
            assert_eq!(n(s), Parsed::Incomplete, "{s}");
        }
        for s in ["dix", "Zx", "z?", "m!", "<C-w><Esc>", "<C-w><C-c>"] {
            assert_eq!(n(s), Parsed::Invalid, "{s}");
        }
        assert_eq!(done("rx").act, Act::ReplaceChar('x'));
        assert_eq!(done("qa").act, Act::Record('a'));
        assert_eq!(done("2qa").act, Act::Record('a'));
        assert_eq!(done("\"bqc").act, Act::Record('c'));
        assert_eq!(done("ZZ").act, Act::WriteQuit);
        let w = |s: &str, visual| waits_for(&Key::parse_seq(s), visual);
        for s in ["", "3", "\"a", "\"a2", "2\"a3"] {
            assert_eq!(w(s, false), Wait::Command, "{s}");
            assert_eq!(w(s, true), Wait::Command, "{s}");
        }
        for s in ["d", "2d3", "\"ay", "gu", "gq2", ">"] {
            assert_eq!(w(s, false), Wait::Operator, "{s}");
        }
        for s in ["\"", "g", "f", "df", "di", "dg", "z", "r", "q", "@", "m", "<C-w>", "<C-w>2", "'", "2g"] {
            assert_eq!(w(s, false), Wait::Char, "{s}");
        }
        assert_eq!(w("d", true), Wait::Char);
        assert_eq!(w("i", true), Wait::Char);
        assert_eq!(done("@@").act, Act::PlayMacro('@'));
    }

    #[test]
    fn window_commands() {
        assert_eq!(done("<C-w>s").act, Act::Window('s'));
        assert_eq!(done("<C-w><C-w>").act, Act::Window('w'));
        assert_eq!(done("<C-w><Down>").act, Act::Window('j'));
        assert_eq!(done("<C-w><BS>").act, Act::Window('h'));
        // A count before or after CTRL-W.
        assert_eq!(done("2<C-w>+").count, Some(2));
        let c = done("<C-w>12_");
        assert_eq!((c.count, c.act), (Some(12), Act::Window('_')));
    }

    #[test]
    fn visual_grammar() {
        let v = |s: &str| parse_visual(&Key::parse_seq(s));
        let act = |s: &str| match v(s) {
            Parsed::Done(c) => c.act,
            other => panic!("{s}: {other:?}"),
        };
        assert_eq!(v("i"), Parsed::Incomplete);
        assert_eq!(act("iw"), VAct::Object(TextObj::Word(false), false));
        assert_eq!(act("a{"), VAct::Object(TextObj::Bracket('{', '}'), true));
        assert_eq!(act("p"), VAct::Put(false));
        assert_eq!(act("P"), VAct::Put(true));
        assert_eq!(act("d"), VAct::Op(Op::Delete, VForce::No));
        assert_eq!(act("D"), VAct::Op(Op::Delete, VForce::LineOrEol));
        assert_eq!(act("<C-v>"), VAct::Mode(VMode::Block));
        assert_eq!(act("O"), VAct::SwapCorner);
        assert_eq!(act("A"), VAct::BlockInsert(true));
        assert_eq!(act("o"), VAct::Swap);
        assert_eq!(act("<Esc>"), VAct::Exit);
        assert_eq!(act("$"), VAct::Move(Motion::LineEnd));
    }
}
