//! The worktree status block the Fork layout puts at the top of the sidebar in every mode:
//! the folder, the branch, the upstream and mainline counts. Under it sit the mode shortcuts:
//! Local Changes with the changed-file count, All Commits and Files. What they say is
//! [`WorktreeStatus`] and [`ModeShortcut`]; this module only draws them.

use std::path::PathBuf;

use gpui::{
    AnyElement, App, Div, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder,
};
use gpui_component::{ActiveTheme, Icon};
use rc_git_core::EntryKind;
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::browser::BrowserModel;
use rc_git_kit::changes::{ChangesModel, ChangesState};
use rc_git_kit::sync::SyncModel;
use rc_git_kit::worktree_status::{
    LocalChanges, ModeShortcut, StatusRow, WorktreeInputs, WorktreeStatus, WorktreeStatusModel,
};

use crate::icons::{Glyph, icon};
use crate::style;

/// The tag beside the folder of a linked worktree.
pub const LINKED_TAG: &str = "worktree";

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

/// The block for `status`.
pub fn render(status: WorktreeStatus, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let foreground = theme.foreground;
    let folder = row()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(style::TEXT_BODY)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(foreground)
                .child(SharedString::from(status.folder)),
        )
        .when(status.linked, |row| {
            row.child(
                div()
                    .flex_none()
                    .px(style::SEGMENT_INSET * 2.)
                    .rounded(style::RADIUS)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(style::TEXT_CAPTION)
                    .text_color(muted)
                    .child(LINKED_TAG),
            )
        });
    let branch = row().child(caption(status.branch, foreground));
    div()
        .id("worktree-status")
        .flex_none()
        .flex()
        .flex_col()
        .px(style::MARGIN)
        .py(style::BAR_PADDING)
        .border_b(style::HAIRLINE)
        .border_color(theme.border)
        .child(folder)
        .child(branch)
        .when_some(status.upstream, |block, upstream| {
            block.child(comparison(upstream, muted, foreground))
        })
        .when_some(status.mainline, |block, mainline| {
            block.child(comparison(mainline, muted, foreground))
        })
        .into_any_element()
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
    let fork = style::ForkLayout::on(cx);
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
            .map(|row| crate::theme::row_cursor(row, fork))
            .rounded(style::RADIUS)
            .map(|row| crate::theme::row_hover(row, fork, hover))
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

fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(style::ROW_GAP)
        .h(style::FORK_ROW_HEIGHT)
        .overflow_hidden()
}

fn caption(text: String, color: Hsla) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(style::TEXT_CAPTION)
        .text_color(color)
        .child(SharedString::from(text))
}

fn count(text: String, color: Hsla) -> Div {
    div()
        .flex_none()
        .text_size(style::TEXT_CAPTION)
        .text_color(color)
        .child(SharedString::from(text))
}

fn comparison(row_text: StatusRow, muted: Hsla, foreground: Hsla) -> Div {
    row()
        .child(caption(row_text.label, muted))
        .child(count(format!("\u{2191}{}", row_text.ahead), foreground))
        .child(count(format!("\u{2193}{}", row_text.behind), foreground))
}
