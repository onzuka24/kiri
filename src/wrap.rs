//! Soft wrapping ('wrap'): where each character of a line goes on screen
//! when the line is broken into rows of `width` cells. Rules as in Neovim:
//! tab stops count from the start of the line (a tab may continue on the
//! next row), and a double-width character that does not fit in the last
//! cell of a row moves to the next row, leaving that cell as a filler.

use crate::buffer::{char_width, Buffer};

/// Where one character starts, and how many cells it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub row: usize,
    pub col: usize,
    pub width: usize,
}

/// Walk the characters of `line`, giving each one's index, char and place.
/// A double-width character that is moved to the next row reports the
/// filler cell it leaves through `filler(row, col)`. Stop when `f` returns
/// false. Returns where the line ends (the place of the line break).
pub fn walk(
    b: &Buffer,
    line: usize,
    width: usize,
    ts: usize,
    mut filler: impl FnMut(usize, usize),
    mut f: impl FnMut(usize, char, Cell) -> bool,
) -> (usize, usize) {
    let width = width.max(2);
    let (mut row, mut col, mut vcol) = (0, 0, 0);
    for (i, c) in b.line_slice(line).chars().enumerate() {
        let w = char_width(c, vcol, ts);
        if col == width {
            row += 1;
            col = 0;
        }
        if w == 2 && col + 2 > width {
            filler(row, col);
            row += 1;
            col = 0;
        }
        if !f(i, c, Cell { row, col, width: w }) {
            return (row, col);
        }
        // A tab (or `^X`) may run on to the next rows.
        col += w;
        while col > width {
            row += 1;
            col -= width;
        }
        vcol += w;
    }
    if col == width && b.line_len(line) > 0 {
        // The line break is the first cell of the next row (Insert mode
        // at the end of a line that fills its last row).
        (row + 1, 0)
    } else {
        (row, col)
    }
}

/// Screen rows the line takes.
pub fn rows(b: &Buffer, line: usize, width: usize, ts: usize) -> usize {
    let mut last = 0;
    walk(b, line, width, ts, |_, _| {}, |_, _, c| {
        last = c.row + (c.col + c.width).saturating_sub(1) / width.max(2);
        true
    });
    last + 1
}

/// Row and column of char `col` of `line` (the line break if `col` is the
/// line length).
pub fn place(b: &Buffer, line: usize, col: usize, width: usize, ts: usize) -> (usize, usize) {
    let mut at = None;
    let end = walk(b, line, width, ts, |_, _| {}, |i, _, c| {
        if i == col {
            at = Some((c.row, c.col));
            return false;
        }
        true
    });
    at.unwrap_or(end)
}

/// The char of `line` covering screen `row`, column `scol`; on a shorter
/// row the last char before that cell. `None` if the line has no such row.
pub fn char_at(b: &Buffer, line: usize, row: usize, scol: usize, width: usize, ts: usize) -> Option<usize> {
    if row >= rows(b, line, width, ts) {
        return None;
    }
    // Compare cells counted from the start of the line: a tab may run on
    // into this row without any char starting on it.
    let w = width.max(2);
    let target = row * w + scol.min(w - 1);
    let mut found = 0;
    walk(b, line, width, ts, |_, _| {}, |i, _, c| {
        if c.row * w + c.col > target {
            return false;
        }
        found = i;
        true
    });
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(text: &str, width: usize) -> Vec<(char, usize, usize)> {
        let b = Buffer::from_text(text);
        let mut v = Vec::new();
        walk(&b, 0, width, 8, |_, _| {}, |_, c, p| {
            v.push((c, p.row, p.col));
            true
        });
        v
    }

    #[test]
    fn wraps_at_width() {
        let b = Buffer::from_text("abcdefghij");
        assert_eq!(rows(&b, 0, 4, 8), 3);
        assert_eq!(place(&b, 0, 5, 4, 8), (1, 1));
        assert_eq!(place(&b, 0, 10, 4, 8), (2, 2)); // the line break
        assert_eq!(rows(&Buffer::from_text("abcd"), 0, 4, 8), 1);
        assert_eq!(place(&Buffer::from_text("abcd"), 0, 4, 4, 8), (1, 0));
        assert_eq!(rows(&Buffer::from_text(""), 0, 4, 8), 1);
    }

    #[test]
    fn wide_chars_move_to_the_next_row() {
        // "aあい" in 4 cells: あ fits at 1-2, い does not fit in cell 3.
        assert_eq!(cells("aあい", 4), vec![('a', 0, 0), ('あ', 0, 1), ('い', 1, 0)]);
        let mut fill = Vec::new();
        let b = Buffer::from_text("aあい");
        walk(&b, 0, 4, 8, |r, c| fill.push((r, c)), |_, _, _| true);
        assert_eq!(fill, vec![(0, 3)]);
        assert_eq!(rows(&b, 0, 4, 8), 2);
    }

    #[test]
    fn tabs_count_from_the_line_start() {
        // A tab at column 3 with ts=8 runs to column 8: over two rows of 6.
        assert_eq!(cells("abc\tx", 6), vec![('a', 0, 0), ('b', 0, 1), ('c', 0, 2), ('\t', 0, 3), ('x', 1, 2)]);
        assert_eq!(rows(&Buffer::from_text("\t\t\t"), 0, 10, 8), 3);
    }

    #[test]
    fn char_at_a_screen_cell() {
        let b = Buffer::from_text("abcdefghij");
        assert_eq!(char_at(&b, 0, 1, 2, 4, 8), Some(6));
        assert_eq!(char_at(&b, 0, 2, 3, 4, 8), Some(9)); // past the end of a short row
        assert_eq!(char_at(&b, 0, 3, 0, 4, 8), None);
        // A line that exactly fills its rows has no extra row for the break.
        assert_eq!(char_at(&Buffer::from_text("abcd"), 0, 1, 0, 4, 8), None);
        // The middle row holds only the end of a tab.
        let t = Buffer::from_text("\t\t\tx");
        assert_eq!(char_at(&t, 0, 2, 0, 10, 8), Some(2));
        assert_eq!(char_at(&t, 0, 2, 9, 10, 8), Some(3));
        let w = Buffer::from_text("aあい");
        assert_eq!(char_at(&w, 0, 0, 2, 4, 8), Some(1)); // right half of あ
        assert_eq!(char_at(&w, 0, 0, 3, 4, 8), Some(1)); // the filler: last on the row
    }
}
