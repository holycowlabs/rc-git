//! The Changes mode (`ChangesViewController.swift`), split across the window as Swift split
//! it: the sidebar section under the banner ([`list::ChangeListView`]: the sync row, the
//! change list with its tick boxes, the stash list and the commit box) and the content pane
//! ([`pane::WorktreeDiffPane`]: one file's diff against `HEAD` with a tick box per hunk). With
//! View ▸ Compact Layout on, [`status_page::StatusPage`] sits above the diff and the sync row is
//! hidden, as the toolbar has its buttons.
//!
//! Both render the window's `ChangesModel` and forward every mutating request out as a
//! [`ChangesRequest`]; the window runs it through the guard. Neither classifies or performs
//! an action itself.

pub mod list;
pub mod pane;
mod rows;
mod stash;
pub mod status_page;

use gpui::{App, Hsla, InteractiveElement, IntoElement, ParentElement, Styled, div};
use gpui_component::{ActiveTheme, Icon, Theme};
use rc_git_core::StashEntry;
use rc_git_kit::changes::TickState;
use rc_git_kit::guard_bridge::HunkStamp;

use crate::icons::{Glyph, icon};
use crate::sidebar::refs::heading_look;
use crate::style;

/// A mutating request from the Changes views, for the window to run through the guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangesRequest {
    /// Commit the ticked selection with this message.
    Commit(String),
    /// Stash the ticked files, with the commit box's text as the message when it has one.
    StashPush(Option<String>),
    /// Apply this stash, keeping it.
    StashApply(StashEntry),
    /// Apply this stash and drop it.
    StashPop(StashEntry),
    /// Drop this stash.
    StashDrop(StashEntry),
    /// Discard every change in these files.
    Discard(Vec<String>),
    /// Discard one hunk of a file.
    DiscardHunk {
        /// The file.
        path: String,
        /// The hunk.
        stamp: HunkStamp,
    },
    /// The sync row's Fetch.
    Fetch,
    /// The sync row's Pull.
    Pull,
    /// The sync row's Push.
    Push,
}

/// A tick box of `state`, dimmed when it takes no click: grey, or with View ▸ Compact Layout on
/// the selection's blue, and white on a `lit` row, whose fill is that blue.
pub fn tick_box(state: TickState, enabled: bool, lit: bool, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    let (ground, mark, empty) = tick_colors(lit, style::CompactLayout::on(cx), theme);
    let (fill, glyph): (Option<Hsla>, Option<Glyph>) = match state {
        TickState::Off => (None, None),
        TickState::Mixed => (Some(ground), Some(Glyph::TickMixed)),
        TickState::On => (Some(ground), Some(Glyph::TickOn)),
    };
    let mut tick = div()
        .flex_none()
        .size(style::TICK_SIZE)
        .flex()
        .items_center()
        .justify_center()
        .rounded(style::TICK_RADIUS)
        .border(style::HAIRLINE)
        .border_color(fill.unwrap_or(empty));
    if let Some(fill) = fill {
        tick = tick.bg(fill);
    }
    if let Some(glyph) = glyph {
        tick = tick.child(
            Icon::new(icon(glyph))
                .size(style::TICK_SIZE - style::HAIRLINE * 4.)
                .text_color(mark),
        );
    }
    if !enabled {
        tick = tick.opacity(DISABLED_OPACITY);
    }
    tick
}

/// A tick box's fill, its mark and the border of an empty one.
pub(crate) fn tick_colors(lit: bool, compact: bool, theme: &Theme) -> (Hsla, Hsla, Hsla) {
    let blue = crate::theme::selection_fill(theme);
    if lit {
        (gpui::white(), blue, gpui::white())
    } else if compact {
        (blue, gpui::white(), theme.muted_foreground)
    } else {
        (
            theme.muted_foreground,
            theme.background,
            crate::theme::tertiary_of(theme),
        )
    }
}

/// How far a control that takes no click fades.
const DISABLED_OPACITY: f32 = 0.4;

/// A one-line muted note in place of a list.
fn placeholder(text: impl Into<gpui::SharedString>, cx: &App) -> gpui::Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .px(style::MARGIN)
        .text_size(style::TEXT_CAPTION)
        .text_color(crate::theme::tertiary(cx))
        .child(text.into())
}

/// A section heading in the sidebar.
fn heading(text: &'static str, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (size, weight, color) = heading_look(
        style::CompactLayout::on(cx),
        crate::theme::tertiary_of(theme),
        theme.muted_foreground,
    );
    div()
        .id(text)
        .text_size(size)
        .font_weight(weight)
        .text_color(color)
        .child(text)
}
