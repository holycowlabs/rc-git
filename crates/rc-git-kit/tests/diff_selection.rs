//! Diff text selection: which code a drag covers and what a copy of it holds.

use rc_git_core::{DiffHunk, DiffLine, DiffLineKind, LineEnd};
use rc_git_kit::diff_rows::rows;
use rc_git_kit::diff_selection::{DiffPoint, DiffSelection, selected_code};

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
            old_start: 1,
            old_lines: 2,
            new_start: 1,
            new_lines: 2,
            lines: vec![
                line(DiffLineKind::Context, "fn keep() {}"),
                line(DiffLineKind::Removed, "const T = 10;"),
                line(DiffLineKind::Added, "const T = 30;"),
            ],
        },
        DiffHunk {
            old_start: 9,
            old_lines: 0,
            new_start: 9,
            new_lines: 1,
            lines: vec![line(DiffLineKind::Added, "type Rule struct {")],
        },
    ]
}

fn point(row: usize, column: usize) -> DiffPoint {
    DiffPoint { row, column }
}

fn selection(anchor: DiffPoint, head: DiffPoint) -> DiffSelection {
    DiffSelection { anchor, head }
}

fn copy(selection: &DiffSelection) -> String {
    let hunks = hunks();
    selected_code(&hunks, &rows(&hunks), selection)
}

#[test]
fn a_drag_inside_one_line_copies_just_those_characters() {
    assert_eq!(copy(&selection(point(3, 6), point(3, 12))), "T = 30");
}

#[test]
fn a_backwards_drag_copies_the_same_text() {
    assert_eq!(copy(&selection(point(3, 12), point(3, 6))), "T = 30");
}

#[test]
fn a_drag_across_lines_copies_code_without_signs_numbers_or_headers() {
    let copied = copy(&selection(point(1, 3), point(5, 4)));
    assert_eq!(copied, "keep() {}\nconst T = 10;\nconst T = 30;\ntype");
}

#[test]
fn select_all_copies_every_line_of_code() {
    let hunks = hunks();
    let rows = rows(&hunks);
    let all = DiffSelection::all(&rows).unwrap_or_else(|| panic!("rows to select"));
    assert_eq!(
        selected_code(&hunks, &rows, &all),
        "fn keep() {}\nconst T = 10;\nconst T = 30;\ntype Rule struct {"
    );
}

#[test]
fn select_all_of_nothing_is_nothing() {
    assert_eq!(DiffSelection::all(&[]), None);
}

#[test]
fn a_click_without_a_drag_copies_nothing() {
    assert_eq!(copy(&DiffSelection::at(point(2, 4))), "");
}

#[test]
fn a_drag_ending_at_a_line_start_keeps_the_break_before_it() {
    assert_eq!(copy(&selection(point(2, 10), point(3, 0))), "10;\n");
}

#[test]
fn a_column_inside_a_character_widens_to_the_whole_character() {
    let hunks = vec![DiffHunk {
        old_start: 0,
        old_lines: 0,
        new_start: 1,
        new_lines: 1,
        lines: vec![line(DiffLineKind::Added, "a\u{e9}b")],
    }];
    let copied = selected_code(&hunks, &rows(&hunks), &selection(point(1, 2), point(1, 3)));
    assert_eq!(copied, "\u{e9}");
}

#[test]
fn within_names_the_selected_bytes_of_each_row() {
    let drag = selection(point(3, 6), point(5, 4));
    assert_eq!(drag.within(2, 13), None);
    assert_eq!(drag.within(3, 13), Some(6..13));
    assert_eq!(drag.within(4, 15), Some(0..15));
    assert_eq!(drag.within(5, 18), Some(0..4));
    assert_eq!(drag.within(6, 5), None);
}

#[test]
fn within_clamps_to_the_row_and_skips_an_empty_part() {
    let drag = selection(point(1, 50), point(2, 0));
    assert_eq!(drag.within(1, 12), None);
    assert_eq!(drag.within(2, 13), None);
    assert_eq!(DiffSelection::at(point(1, 3)).within(1, 12), None);
    assert_eq!(drag.rows(), 1..3);
}
