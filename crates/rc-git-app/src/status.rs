//! The one place a change kind becomes a color (`StatusPalette.swift`), and the mark a status
//! letter is drawn in: the History, Changes and pull request file lists read them. Resolved
//! from the active theme at render, so a light/dark switch recolors on the next frame.

use gpui::{App, Div, Hsla, InteractiveElement, ParentElement, Styled, div};
use gpui_component::ActiveTheme;
use rc_git_core::{ChangeKind, WorktreeStatus};

use crate::style;

/// Puts a status `letter` in `cell`: drawn in `color`, or in the compact layout as a small square
/// of `color` with the letter cut out in the background color. A blank letter stays blank.
#[must_use]
pub fn status_mark(cell: Div, letter: &'static str, color: Hsla, cx: &App) -> Div {
    if !style::CompactLayout::on(cx) || letter.trim().is_empty() {
        return cell.text_color(color).child(letter);
    }
    cell.child(
        div()
            .debug_selector(|| "status-square".to_owned())
            .flex_none()
            .size(style::STATUS_SQUARE_SIZE)
            .flex()
            .items_center()
            .justify_center()
            .rounded(style::BADGE_RADIUS)
            .bg(color)
            .text_size(style::TEXT_STATUS_SQUARE)
            .text_color(cx.theme().background)
            .child(letter),
    )
}

/// The color of a change kind's letter: added green, deleted red, modified orange (the
/// theme's yellow), renamed blue.
#[must_use]
pub fn change_color(kind: ChangeKind, cx: &App) -> Hsla {
    let theme = cx.theme();
    match kind {
        ChangeKind::Added => theme.green,
        ChangeKind::Deleted => theme.red,
        ChangeKind::Modified => theme.yellow,
        ChangeKind::Renamed => theme.blue,
    }
}

/// The color of a working-tree status letter in the Changes list: modified orange (the
/// theme's yellow), untracked green, deleted red, ignored muted, unchanged plain.
#[must_use]
pub fn worktree_color(status: WorktreeStatus, cx: &App) -> Hsla {
    let theme = cx.theme();
    match status {
        WorktreeStatus::Unchanged => theme.foreground,
        WorktreeStatus::Modified => theme.yellow,
        WorktreeStatus::Untracked => theme.green,
        WorktreeStatus::Ignored => theme.muted_foreground,
        WorktreeStatus::Deleted => theme.red,
    }
}
