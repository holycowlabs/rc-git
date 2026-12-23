//! The rows a diff pane draws (`DiffRendering.swift`): each hunk as its header row
//! followed by one row per line, with the old and new line numbers a gutter shows. The same
//! layout [`crate::diff_text::owning_hunk`] counts on, so a click on any row maps to the hunk
//! that owns it.
//!
//! Built once per diff, in one pass over its lines, so a pane draws any row without walking
//! the hunk above it: a regenerated lockfile can be one hunk of hundreds of thousands of lines.

use rc_git_core::{DiffHunk, DiffLineKind};

use crate::models::line_end_marker;

/// One row of a diff pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRow {
    /// A hunk's [`header`].
    Header {
        /// The hunk's index.
        hunk: usize,
    },
    /// One line of a hunk.
    Line {
        /// The hunk's index.
        hunk: usize,
        /// The line's index inside the hunk.
        line: usize,
        /// The line's number in the old blob; `None` for an added line.
        old: Option<u32>,
        /// The line's number in the new blob; `None` for a removed line.
        new: Option<u32>,
    },
}

impl DiffRow {
    /// The hunk the row belongs to.
    #[must_use]
    pub fn hunk(&self) -> usize {
        match self {
            Self::Header { hunk } | Self::Line { hunk, .. } => *hunk,
        }
    }
}

/// Every row of `hunks`, in pane order.
#[must_use]
pub fn rows(hunks: &[DiffHunk]) -> Vec<DiffRow> {
    let total = hunks.iter().map(|hunk| 1 + hunk.lines.len()).sum();
    let mut rows = Vec::with_capacity(total);
    for (index, hunk) in hunks.iter().enumerate() {
        rows.push(DiffRow::Header { hunk: index });
        let mut old = hunk.old_start;
        let mut new = hunk.new_start;
        for (line, diff_line) in hunk.lines.iter().enumerate() {
            let (old_number, new_number) = match diff_line.kind {
                DiffLineKind::Context => (Some(old), Some(new)),
                DiffLineKind::Removed => (Some(old), None),
                DiffLineKind::Added => (None, Some(new)),
            };
            if old_number.is_some() {
                old += 1;
            }
            if new_number.is_some() {
                new += 1;
            }
            rows.push(DiffRow::Line {
                hunk: index,
                line,
                old: old_number,
                new: new_number,
            });
        }
    }
    rows
}

/// One side of a [`SideRow::Pair`]: a line of the hunk and its number on that side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideLine {
    /// The line's index inside the hunk.
    pub line: usize,
    /// The line's number in the old blob on the left side, in the new blob on the right.
    pub number: u32,
}

/// One row of a side-by-side diff pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideRow {
    /// A hunk's [`header`], across both sides.
    Header {
        /// The hunk's index.
        hunk: usize,
    },
    /// The old line on the left and the new line on the right; `None` is padding on the
    /// shorter side of a change.
    Pair {
        /// The hunk's index.
        hunk: usize,
        /// The old side, a context or removed line.
        old: Option<SideLine>,
        /// The new side, a context or added line.
        new: Option<SideLine>,
    },
}

impl SideRow {
    /// The hunk the row belongs to.
    #[must_use]
    pub fn hunk(&self) -> usize {
        match self {
            Self::Header { hunk } | Self::Pair { hunk, .. } => *hunk,
        }
    }
}

/// `rows` (laid out from `hunks` by [`rows`]) paired for a side-by-side pane: a context line
/// fills both sides, a run of removed lines and the run of added lines after it pair line by
/// line with padding on the shorter side, and a header stays one row. One pass, no more rows
/// than `rows`.
#[must_use]
pub fn side_by_side(hunks: &[DiffHunk], rows: &[DiffRow]) -> Vec<SideRow> {
    let mut paired = Vec::with_capacity(rows.len());
    let mut removed: Vec<SideLine> = Vec::new();
    let mut added: Vec<SideLine> = Vec::new();
    let mut run_hunk = 0;
    for row in rows {
        match *row {
            DiffRow::Header { hunk } => {
                flush_run(&mut paired, run_hunk, &mut removed, &mut added);
                paired.push(SideRow::Header { hunk });
            }
            DiffRow::Line {
                hunk,
                line,
                old,
                new,
            } => {
                let kind = hunks
                    .get(hunk)
                    .and_then(|diff| diff.lines.get(line))
                    .map_or(DiffLineKind::Context, |diff_line| diff_line.kind);
                match (kind, old, new) {
                    (DiffLineKind::Removed, Some(number), _) => {
                        if !added.is_empty() {
                            flush_run(&mut paired, run_hunk, &mut removed, &mut added);
                        }
                        run_hunk = hunk;
                        removed.push(SideLine { line, number });
                    }
                    (DiffLineKind::Added, _, Some(number)) => {
                        run_hunk = hunk;
                        added.push(SideLine { line, number });
                    }
                    _ => {
                        flush_run(&mut paired, run_hunk, &mut removed, &mut added);
                        paired.push(SideRow::Pair {
                            hunk,
                            old: old.map(|number| SideLine { line, number }),
                            new: new.map(|number| SideLine { line, number }),
                        });
                    }
                }
            }
        }
    }
    flush_run(&mut paired, run_hunk, &mut removed, &mut added);
    paired
}

/// The index of the row of `sides` (paired from `rows` by [`side_by_side`]) that shows
/// `rows[row]`, so a switch to side by side keeps the same line on top; 0 when none does.
#[must_use]
pub fn side_row_of(sides: &[SideRow], rows: &[DiffRow], row: usize) -> usize {
    rows.get(row)
        .and_then(|row| sides.iter().position(|side| shows(*side, *row)))
        .unwrap_or(0)
}

/// The index of the first of `rows` that `sides[side]` shows, so a switch back to unified
/// keeps the same line on top; 0 when none does.
#[must_use]
pub fn unified_row_of(sides: &[SideRow], rows: &[DiffRow], side: usize) -> usize {
    sides
        .get(side)
        .and_then(|side| rows.iter().position(|row| shows(*side, *row)))
        .unwrap_or(0)
}

fn shows(side: SideRow, row: DiffRow) -> bool {
    match (side, row) {
        (SideRow::Header { hunk }, DiffRow::Header { hunk: other }) => hunk == other,
        (
            SideRow::Pair { hunk, old, new },
            DiffRow::Line {
                hunk: other, line, ..
            },
        ) => {
            hunk == other
                && [old, new]
                    .into_iter()
                    .flatten()
                    .any(|side| side.line == line)
        }
        _ => false,
    }
}

fn flush_run(
    paired: &mut Vec<SideRow>,
    hunk: usize,
    removed: &mut Vec<SideLine>,
    added: &mut Vec<SideLine>,
) {
    for index in 0..removed.len().max(added.len()) {
        paired.push(SideRow::Pair {
            hunk,
            old: removed.get(index).copied(),
            new: added.get(index).copied(),
        });
    }
    removed.clear();
    added.clear();
}

/// The index of the widest of `rows` (laid out from `hunks`), which a pane measures to size
/// its horizontal scroll; `None` for no rows. Width is the byte length of the drawn text:
/// the font is monospaced and a multi-byte character is usually a wide one, so bytes rank
/// rows without decoding a line. The first of equally wide rows wins.
#[must_use]
pub fn widest_row(hunks: &[DiffHunk], rows: &[DiffRow]) -> Option<usize> {
    let mut widest: Option<(usize, usize)> = None;
    for (index, row) in rows.iter().enumerate() {
        let width = match *row {
            DiffRow::Header { hunk } => hunks.get(hunk).map_or(0, |hunk| header(hunk).len()),
            DiffRow::Line { hunk, line, .. } => hunks
                .get(hunk)
                .and_then(|hunk| hunk.lines.get(line))
                .map_or(0, |line| {
                    1 + line.text.len() + line_end_marker(line.eol).map_or(0, str::len)
                }),
        };
        if widest.is_none_or(|(_, most)| width > most) {
            widest = Some((index, width));
        }
    }
    widest.map(|(index, _)| index)
}

/// The header text of `hunk`: the lines it covers in the new file, `Lines 52-58`, or in the
/// old one when the new file has none of them, `Old lines 52-58`.
#[must_use]
pub fn header(hunk: &DiffHunk) -> String {
    let (one, many, start, count) = if hunk.new_lines > 0 {
        ("Line", "Lines", hunk.new_start, hunk.new_lines)
    } else {
        ("Old line", "Old lines", hunk.old_start, hunk.old_lines)
    };
    if count <= 1 {
        format!("{one} {start}")
    } else {
        format!("{many} {start}-{}", start.saturating_add(count - 1))
    }
}

/// The sign a line is drawn with: a space, `+` or `-`.
#[must_use]
pub fn sign(kind: DiffLineKind) -> char {
    match kind {
        DiffLineKind::Context => ' ',
        DiffLineKind::Added => '+',
        DiffLineKind::Removed => '-',
    }
}

#[cfg(test)]
mod tests {
    use rc_git_core::{DiffLine, LineEnd};

    use super::*;
    use crate::diff_text::owning_hunk;

    fn line(kind: DiffLineKind, text: &str) -> DiffLine {
        DiffLine {
            kind,
            text: text.into(),
            eol: LineEnd::Lf,
        }
    }

    fn hunks() -> Vec<DiffHunk> {
        vec![
            DiffHunk {
                old_start: 3,
                old_lines: 3,
                new_start: 3,
                new_lines: 3,
                lines: vec![
                    line(DiffLineKind::Context, "a"),
                    line(DiffLineKind::Removed, "b"),
                    line(DiffLineKind::Added, "B"),
                    line(DiffLineKind::Context, "c"),
                ],
            },
            DiffHunk {
                old_start: 0,
                old_lines: 0,
                new_start: 20,
                new_lines: 1,
                lines: vec![line(DiffLineKind::Added, "z")],
            },
        ]
    }

    #[test]
    fn each_hunk_is_its_header_then_its_numbered_lines() {
        let rows = rows(&hunks());
        assert_eq!(
            rows,
            [
                DiffRow::Header { hunk: 0 },
                DiffRow::Line {
                    hunk: 0,
                    line: 0,
                    old: Some(3),
                    new: Some(3)
                },
                DiffRow::Line {
                    hunk: 0,
                    line: 1,
                    old: Some(4),
                    new: None
                },
                DiffRow::Line {
                    hunk: 0,
                    line: 2,
                    old: None,
                    new: Some(4)
                },
                DiffRow::Line {
                    hunk: 0,
                    line: 3,
                    old: Some(5),
                    new: Some(5)
                },
                DiffRow::Header { hunk: 1 },
                DiffRow::Line {
                    hunk: 1,
                    line: 0,
                    old: None,
                    new: Some(20)
                },
            ]
        );
    }

    #[test]
    fn every_row_belongs_to_the_hunk_owning_hunk_names() {
        let hunks = hunks();
        let rows = rows(&hunks);
        for (index, row) in rows.iter().enumerate() {
            let owner = owning_hunk(index, &hunks);
            assert_eq!(owner, hunks.get(row.hunk()), "row {index}");
        }
        assert_eq!(owning_hunk(rows.len(), &hunks), None);
    }

    #[test]
    fn no_hunks_is_no_rows() {
        assert!(rows(&[]).is_empty());
    }

    #[test]
    fn the_widest_row_counts_the_sign_and_the_line_end_marker() {
        let mut hunks = hunks();
        assert_eq!(
            widest_row(&hunks, &rows(&hunks)),
            Some(0),
            "`Lines 3-5` outruns the other header and the one-letter lines"
        );
        hunks[1].lines[0].text = "a line longer than the header".into();
        assert_eq!(widest_row(&hunks, &rows(&hunks)), Some(6));
        hunks[0].lines[1].text = "a line shorter than that one".into();
        hunks[0].lines[1].eol = LineEnd::None;
        assert_eq!(
            widest_row(&hunks, &rows(&hunks)),
            Some(2),
            "the no-newline marker is drawn, so it counts"
        );
    }

    #[test]
    fn a_header_names_the_lines_of_the_new_file() {
        let range = |old_start, old_lines, new_start, new_lines| {
            header(&DiffHunk {
                old_start,
                old_lines,
                new_start,
                new_lines,
                lines: Vec::new(),
            })
        };
        assert_eq!(range(50, 6, 52, 7), "Lines 52-58");
        assert_eq!(range(0, 0, 20, 1), "Line 20");
        assert_eq!(range(3, 4, 2, 0), "Old lines 3-6", "only removed lines");
        assert_eq!(range(3, 1, 2, 0), "Old line 3");
    }

    #[test]
    fn no_rows_has_no_widest() {
        assert_eq!(widest_row(&[], &[]), None);
    }

    fn pair(hunk: usize, old: Option<(usize, u32)>, new: Option<(usize, u32)>) -> SideRow {
        let side = |(line, number)| SideLine { line, number };
        SideRow::Pair {
            hunk,
            old: old.map(side),
            new: new.map(side),
        }
    }

    fn one_hunk(start: u32, lines: Vec<DiffLine>) -> DiffHunk {
        DiffHunk {
            old_start: start,
            old_lines: 0,
            new_start: start,
            new_lines: 0,
            lines,
        }
    }

    fn paired(hunks: &[DiffHunk]) -> Vec<SideRow> {
        side_by_side(hunks, &rows(hunks))
    }

    #[test]
    fn a_pure_add_leaves_the_old_side_padded() {
        let hunks = [one_hunk(
            7,
            vec![
                line(DiffLineKind::Added, "x"),
                line(DiffLineKind::Added, "y"),
            ],
        )];
        assert_eq!(
            paired(&hunks),
            [
                SideRow::Header { hunk: 0 },
                pair(0, None, Some((0, 7))),
                pair(0, None, Some((1, 8))),
            ]
        );
    }

    #[test]
    fn a_pure_delete_leaves_the_new_side_padded() {
        let hunks = [one_hunk(
            2,
            vec![
                line(DiffLineKind::Removed, "x"),
                line(DiffLineKind::Removed, "y"),
            ],
        )];
        assert_eq!(
            paired(&hunks),
            [
                SideRow::Header { hunk: 0 },
                pair(0, Some((0, 2)), None),
                pair(0, Some((1, 3)), None),
            ]
        );
    }

    #[test]
    fn an_uneven_replace_pairs_line_by_line_and_pads_the_short_side() {
        let hunks = [one_hunk(
            1,
            vec![
                line(DiffLineKind::Removed, "a"),
                line(DiffLineKind::Added, "A"),
                line(DiffLineKind::Added, "B"),
                line(DiffLineKind::Added, "C"),
            ],
        )];
        assert_eq!(
            paired(&hunks),
            [
                SideRow::Header { hunk: 0 },
                pair(0, Some((0, 1)), Some((1, 1))),
                pair(0, None, Some((2, 2))),
                pair(0, None, Some((3, 3))),
            ]
        );
    }

    #[test]
    fn a_switch_keeps_the_same_line_on_top_both_ways() {
        let hunks = [
            one_hunk(
                1,
                vec![
                    line(DiffLineKind::Removed, "a"),
                    line(DiffLineKind::Added, "A"),
                    line(DiffLineKind::Added, "B"),
                ],
            ),
            one_hunk(9, vec![line(DiffLineKind::Context, "c")]),
        ];
        let unified = rows(&hunks);
        let sides = side_by_side(&hunks, &unified);
        let to_side: Vec<usize> = (0..unified.len())
            .map(|row| side_row_of(&sides, &unified, row))
            .collect();
        assert_eq!(to_side, [0, 1, 1, 2, 3, 4]);
        let to_unified: Vec<usize> = (0..sides.len())
            .map(|side| unified_row_of(&sides, &unified, side))
            .collect();
        assert_eq!(to_unified, [0, 1, 3, 4, 5]);
        assert_eq!(side_row_of(&sides, &unified, 99), 0);
        assert_eq!(unified_row_of(&sides, &unified, 99), 0);
    }

    #[test]
    fn context_splits_runs_and_fills_both_sides() {
        let hunks = [one_hunk(
            10,
            vec![
                line(DiffLineKind::Removed, "a"),
                line(DiffLineKind::Removed, "b"),
                line(DiffLineKind::Added, "A"),
                line(DiffLineKind::Context, "same"),
                line(DiffLineKind::Added, "z"),
                line(DiffLineKind::Removed, "y"),
            ],
        )];
        assert_eq!(
            paired(&hunks),
            [
                SideRow::Header { hunk: 0 },
                pair(0, Some((0, 10)), Some((2, 10))),
                pair(0, Some((1, 11)), None),
                pair(0, Some((3, 12)), Some((3, 11))),
                pair(0, None, Some((4, 12))),
                pair(0, Some((5, 13)), None),
            ],
            "an add before a remove is its own run, as git would never pair it"
        );
    }

    #[test]
    fn every_hunk_keeps_its_header_and_its_own_rows() {
        let hunks = hunks();
        assert_eq!(
            paired(&hunks),
            [
                SideRow::Header { hunk: 0 },
                pair(0, Some((0, 3)), Some((0, 3))),
                pair(0, Some((1, 4)), Some((2, 4))),
                pair(0, Some((3, 5)), Some((3, 5))),
                SideRow::Header { hunk: 1 },
                pair(1, None, Some((0, 20))),
            ]
        );
        for row in paired(&hunks) {
            assert!(row.hunk() < hunks.len());
        }
    }

    #[test]
    fn pairing_never_adds_rows() {
        let hunks = hunks();
        let unified = rows(&hunks);
        assert!(side_by_side(&hunks, &unified).len() <= unified.len());
        assert!(side_by_side(&[], &[]).is_empty());
    }

    #[test]
    fn a_header_names_its_line_and_signs_read_like_git() {
        assert_eq!(header(&hunks()[1]), "Line 20");
        assert_eq!(sign(DiffLineKind::Context), ' ');
        assert_eq!(sign(DiffLineKind::Added), '+');
        assert_eq!(sign(DiffLineKind::Removed), '-');
    }
}
