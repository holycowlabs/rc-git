//! The mode shortcuts the compact layout puts at the top of the sidebar in every mode: Local
//! Changes with the changed-file count, All Commits and Files. The worktree status
//! ([`WorktreeStatus`]) feeds the count and the tooltip of the branch row `HEAD` is on; this
//! module reads it and draws the shortcuts ([`ModeShortcut`]).

use std::path::PathBuf;

use gpui::{
    AnyElement, App, Div, Entity, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder,
};
use gpui_component::{ActiveTheme, Icon};
use rc_git_core::EntryKind;
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::browser::BrowserModel;
use rc_git_kit::changes::{ChangesModel, ChangesState};
use rc_git_kit::sync::SyncModel;
use rc_git_kit::worktree_status::{
    LocalChanges, ModeShortcut, WorktreeInputs, WorktreeStatus, WorktreeStatusModel,
};

use crate::icons::{Glyph, icon};
use crate::style;

/// What the block reads besides the browser: set when a repository opens.
#[derive(Clone, Default)]
pub struct WorktreeSources {
    /// The working directory; `None` for a bare repository.
    pub work_dir: Option<PathBuf>,
    /// Whether it is a linked worktree.
    pub linked: bool,
    /// The upstream counts.
    pub sync: Option<Entity<SyncModel>>,
    /// The change list, whose last scan gives the count.
    pub changes: Option<Entity<ChangesModel>>,
}

/// The block's text now.
pub fn status(
    sources: &WorktreeSources,
    browser: &Entity<BrowserModel>,
    model: &Entity<WorktreeStatusModel>,
    cx: &App,
) -> Option<WorktreeStatus> {
    let changes = sources
        .changes
        .as_ref()
        .map_or(LocalChanges::Unknown, |changes| {
            let changes = changes.read(cx);
            match changes.status_state() {
                ChangesState::Loaded(report) => LocalChanges::Counted {
                    count: report.entries.len(),
                    complete: !report.truncated,
                    current: !changes.is_stale(),
                },
                ChangesState::Idle | ChangesState::Loading | ChangesState::Failed(_) => {
                    LocalChanges::Unknown
                }
            }
        });
    WorktreeStatus::new(&WorktreeInputs {
        work_dir: sources.work_dir.as_deref(),
        linked: sources.linked,
        head: browser.read(cx).head(),
        upstream: sources
            .sync
            .as_ref()
            .and_then(|sync| sync.read(cx).remote_status()),
        mainline: model.read(cx).mainline(),
        changes,
    })
}

/// The mode shortcut rows; `on_click` runs with the mode of the row clicked.
pub fn render_shortcuts(
    shortcuts: Vec<ModeShortcut>,
    on_click: impl Fn(ContentMode, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, foreground) = (theme.muted_foreground, theme.foreground);
    let (hover, active) = (theme.list_hover, theme.list_active);
    let compact = style::CompactLayout::on(cx);
    let rows = shortcuts.into_iter().map(|shortcut| {
        let on_click = on_click.clone();
        let mode = shortcut.mode;
        let count_color = if shortcut.count_current {
            foreground
        } else {
            muted
        };
        row()
            .id(SharedString::from(format!(
                "mode-shortcut-{}",
                mode.as_str()
            )))
            .px(style::ROW_GAP)
            .map(|row| crate::theme::row_cursor(row, compact))
            .rounded(style::RADIUS)
            .map(|row| crate::theme::row_hover(row, compact, hover))
            .when(shortcut.active, |row| row.bg(active))
            .child(
                Icon::new(icon(shortcut_glyph(mode)))
                    .size(style::ICON_SIZE)
                    .flex_none()
                    .text_color(muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(style::TEXT_BODY)
                    .text_color(foreground)
                    .child(shortcut.label),
            )
            .when_some(shortcut.count, |row, text| {
                row.child(count(text, count_color))
            })
            .on_click(move |_, _, cx| on_click(mode, cx))
    });
    div()
        .id("mode-shortcuts")
        .flex_none()
        .flex()
        .flex_col()
        .px(style::MARGIN)
        .py(style::BAR_PADDING)
        .border_b(style::HAIRLINE)
        .border_color(theme.border)
        .children(rows)
        .into_any_element()
}

fn shortcut_glyph(mode: ContentMode) -> Glyph {
    match mode {
        ContentMode::Changes => Glyph::LocalChanges,
        ContentMode::History => Glyph::AllCommits,
        ContentMode::Files => Glyph::Entry(EntryKind::Tree),
    }
}

pub(super) fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(style::ROW_GAP)
        .h(style::COMPACT_ROW_HEIGHT)
        .overflow_hidden()
}

fn count(text: String, color: Hsla) -> Div {
    div()
        .flex_none()
        .text_size(style::TEXT_CAPTION)
        .text_color(color)
        .child(SharedString::from(text))
}
