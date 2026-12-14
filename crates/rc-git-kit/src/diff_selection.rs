//! Text selection in a diff pane: a drag from one character of a line to another, possibly
//! rows apart, and the text a copy of it puts on the pasteboard.
//!
//! A point is a row of [`crate::diff_rows::rows`] and a byte column into that row's code: the
//! line's text decoded lossily, without its sign or line-end marker. A copy holds only code:
//! no line numbers, no signs, no `@@` header rows. Copying walks the selected rows only, so a
//! small selection in a huge diff costs what it covers.

use std::ops::Range;

use rc_git_core::DiffHunk;
use rc_git_core::bstr::ByteSlice;

use crate::diff_rows::DiffRow;

/// A place between two characters of a diff row's code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiffPoint {
    /// The row, an index into the pane's rows.
    pub row: usize,
    /// The byte offset into the row's code; past its end means its end.
    pub column: usize,
}

/// A selection: where the drag started and where it is now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DiffSelection {
    /// Where the selection started.
    pub anchor: DiffPoint,
    /// Where it ends now; before `anchor` when the drag went backwards.
    pub head: DiffPoint,
}

impl DiffSelection {
    /// An empty selection at `point`.
    #[must_use]
    pub fn at(point: DiffPoint) -> Self {
        Self {
            anchor: point,
            head: point,
        }
    }

    /// Every row of `rows`, from the first character to the last; `None` for no rows.
    #[must_use]
    pub fn all(rows: &[DiffRow]) -> Option<Self> {
        let last = rows.len().checked_sub(1)?;
        Some(Self {
            anchor: DiffPoint::default(),
            head: DiffPoint {
                row: last,
                column: usize::MAX,
            },
        })
    }

    /// The selection's two ends, start before end.
    #[must_use]
    pub fn ordered(&self) -> (DiffPoint, DiffPoint) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// Whether nothing is selected.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The rows the selection touches, first to last.
    #[must_use]
    pub fn rows(&self) -> Range<usize> {
        let (start, end) = self.ordered();
        start.row..end.row + 1
    }

    /// The selected bytes of `row`'s code, `length` bytes long; `None` when the selection
    /// does not cover any of it.
    #[must_use]
    pub fn within(&self, row: usize, length: usize) -> Option<Range<usize>> {
        let (start, end) = self.ordered();
        if self.is_empty() || row < start.row || row > end.row {
            return None;
        }
        let from = if row == start.row { start.column } else { 0 };
        let to = if row == end.row { end.column } else { length };
        let range = from.min(length)..to.min(length);
        (!range.is_empty()).then_some(range)
    }
}

/// The text a copy of `selection` puts on the pasteboard: the selected code of each line row
/// of `rows` (laid out from `hunks`), joined by `\n`, header rows left out. Empty for an
/// empty selection.
#[must_use]
pub fn selected_code(hunks: &[DiffHunk], rows: &[DiffRow], selection: &DiffSelection) -> String {
    if selection.is_empty() {
        return String::new();
    }
    let (start, end) = selection.ordered();
    let mut pieces = Vec::new();
    for row in selection.rows() {
        let Some(DiffRow::Line { hunk, line, .. }) = rows.get(row).copied() else {
            continue;
        };
        let Some(diff_line) = hunks.get(hunk).and_then(|hunk| hunk.lines.get(line)) else {
            continue;
        };
        let code = diff_line.text.to_str_lossy();
        let from = if row == start.row { start.column } else { 0 };
        let to = if row == end.row {
            end.column
        } else {
            code.len()
        };
        pieces.push(slice(&code, from, to).to_owned());
    }
    pieces.join("\n")
}

fn slice(text: &str, from: usize, to: usize) -> &str {
    let mut start = from.min(text.len());
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = to.min(text.len()).max(start);
    while !text.is_char_boundary(end) {
        end += 1;
    }
    text.get(start..end).unwrap_or_default()
}
