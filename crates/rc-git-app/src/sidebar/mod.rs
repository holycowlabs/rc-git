//! The sidebar (`SidebarViewController`, `RefBannerView`): the navigation of whichever mode is
//! showing. History shows the ref list alone; Files and Changes show the banner over the
//! mode's section. What the banner says comes from [`BranchBanner`] and nowhere else. Under
//! every mode sits the Pull Requests section, which draws nothing for a repository whose
//! remote names no GitHub repository. Under that sits Background Tasks, which draws nothing
//! while the window has no task to show. With View ▸ Compact Layout on, the worktree status block
//! and the mode shortcuts sit on top of every mode.

pub mod refs;
pub mod tasks;
pub mod worktree;

use gpui::{
    AnyElement, AppContext, Context, Entity, EventEmitter, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon};
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::branch_banner::{BranchBanner, Symbol};
use rc_git_kit::branch_counts::BranchCountsModel;
use rc_git_kit::browser::BrowserModel;
use rc_git_kit::worktree_status::{
    ModeShortcut, WorktreeStatus, WorktreeStatusModel, branch_tooltip, mode_shortcuts,
};

use crate::changes::list::ChangeListView;
use crate::files::tree::FileTreeView;
use crate::icons::{Glyph, banner_glyph, icon, ref_tint};
use crate::pull_requests::section::PullRequestSection;
use crate::sidebar::refs::RefListView;
use crate::sidebar::tasks::TaskSection;
use crate::sidebar::worktree::WorktreeSources;
use crate::style;

/// What the Changes section says while the window shows no repository.
pub const CHANGES_PENDING: &str = "Open a repository to see its changes.";

/// What the sidebar tells its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarEvent {
    /// The banner was clicked in Files: open the ref picker.
    BannerClicked,
    /// A mode shortcut row was clicked: show its mode.
    ModeClicked(ContentMode),
}

/// The sidebar of one window.
pub struct Sidebar {
    model: Entity<BrowserModel>,
    mode: ContentMode,
    tree: Entity<FileTreeView>,
    refs: Entity<RefListView>,
    changes: Option<Entity<ChangeListView>>,
    pull_requests: Entity<PullRequestSection>,
    tasks: Entity<TaskSection>,
    worktree_status: Entity<WorktreeStatusModel>,
    branch_counts: Entity<BranchCountsModel>,
    worktree: WorktreeSources,
}

/// The sections under every mode's navigation, top to bottom.
pub struct FooterSections {
    /// Pull Requests.
    pub pull_requests: Entity<PullRequestSection>,
    /// Background Tasks.
    pub tasks: Entity<TaskSection>,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Sidebar {
    /// A sidebar over `model` showing Files.
    pub fn new(
        model: Entity<BrowserModel>,
        tree: Entity<FileTreeView>,
        refs: Entity<RefListView>,
        footer: FooterSections,
        cx: &mut Context<Self>,
    ) -> Self {
        let worktree_status = cx.new(|cx| WorktreeStatusModel::new(model.clone(), cx));
        let compact_layout = style::CompactLayout::on(cx);
        worktree_status
            .update(cx, |status, cx| status.set_enabled(compact_layout, cx))
            .detach();
        let branch_counts = cx.new(|cx| BranchCountsModel::new(model.clone(), cx));
        branch_counts
            .update(cx, |counts, cx| counts.set_enabled(compact_layout, cx))
            .detach();
        let sidebar = cx.entity().downgrade();
        refs.update(cx, |refs, cx| {
            refs.set_branch_counts(branch_counts.clone(), cx);
            refs.set_head_tooltip(std::rc::Rc::new(move |cx| {
                let status = sidebar.upgrade()?.read(cx).worktree_status(cx)?;
                branch_tooltip(&status)
            }));
        });
        let shown_refs = refs.clone();
        cx.observe(&branch_counts, move |_, _, cx| {
            shown_refs.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.observe(&worktree_status, |_, _, cx| cx.notify())
            .detach();
        Self {
            model,
            mode: ContentMode::Files,
            tree,
            refs,
            changes: None,
            pull_requests: footer.pull_requests,
            tasks: footer.tasks,
            worktree_status,
            branch_counts,
            worktree: WorktreeSources::default(),
        }
    }

    /// Turns the worktree status block's and the branch counts' reads on or off with the compact
    /// layout.
    pub fn set_compact_layout(&mut self, on: bool, cx: &mut Context<Self>) {
        self.worktree_status
            .update(cx, |status, cx| status.set_enabled(on, cx))
            .detach();
        self.branch_counts
            .update(cx, |counts, cx| counts.set_enabled(on, cx))
            .detach();
        cx.notify();
    }

    /// The comparisons the worktree status block and the Local Changes page show.
    pub(crate) fn worktree_model(&self) -> &Entity<WorktreeStatusModel> {
        &self.worktree_status
    }

    /// What the worktree status block reads besides the browser, for the repository shown.
    pub fn set_worktree(&mut self, sources: WorktreeSources, cx: &mut Context<Self>) {
        if let Some(sync) = &sources.sync {
            cx.observe(sync, |_, _, cx| cx.notify()).detach();
            let sync = sync.clone();
            self.worktree_status
                .update(cx, |status, cx| status.set_sync(sync.clone(), cx));
            self.branch_counts
                .update(cx, |counts, cx| counts.set_sync(sync, cx));
        }
        if let Some(changes) = &sources.changes {
            cx.observe(changes, |_, _, cx| cx.notify()).detach();
        }
        self.worktree = sources;
        cx.notify();
    }

    /// The worktree status block's text, `None` while the compact layout is off or for a bare
    /// repository.
    #[must_use]
    pub fn worktree_status(&self, cx: &gpui::App) -> Option<WorktreeStatus> {
        if !style::CompactLayout::on(cx) {
            return None;
        }
        worktree::status(&self.worktree, &self.model, &self.worktree_status, cx)
    }

    /// The mode shortcut rows, `None` while the compact layout is off.
    #[must_use]
    pub fn mode_shortcuts(&self, cx: &gpui::App) -> Option<Vec<ModeShortcut>> {
        if !style::CompactLayout::on(cx) {
            return None;
        }
        let ref_selected =
            self.mode == ContentMode::History && !self.model.read(cx).browsing_working_tree();
        let active = (!ref_selected).then_some(self.mode);
        Some(mode_shortcuts(self.worktree_status(cx).as_ref(), active))
    }

    /// The Pull Requests section.
    #[cfg(test)]
    pub(crate) fn pull_requests(&self) -> &Entity<PullRequestSection> {
        &self.pull_requests
    }

    /// The Background Tasks section.
    #[cfg(test)]
    pub(crate) fn tasks(&self) -> &Entity<TaskSection> {
        &self.tasks
    }

    /// The Files tree.
    #[cfg(test)]
    pub(crate) fn tree(&self) -> &Entity<FileTreeView> {
        &self.tree
    }

    /// Puts the repository's Changes section under the banner in Changes.
    pub fn set_changes(&mut self, changes: Option<Entity<ChangeListView>>, cx: &mut Context<Self>) {
        self.changes = changes;
        cx.notify();
    }

    /// Shows the section of `mode`.
    pub fn set_mode(&mut self, mode: ContentMode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    /// The banner's text in the current mode: what Files browses, or the branch Changes
    /// compares with; marked stale when the refs could not be re-read.
    #[must_use]
    pub fn banner(&self, cx: &gpui::App) -> BranchBanner {
        let model = self.model.read(cx);
        let banner = match self.mode {
            ContentMode::Changes => BranchBanner::checked_out(model.head()),
            ContentMode::Files | ContentMode::History => BranchBanner::browsing(
                model.selected_ref(),
                model.browsed_commit(),
                model.browsing_working_tree(),
                model.head(),
            ),
        };
        banner.marking_refs_stale(model.refs_stale())
    }

    fn render_banner_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let banner = self.banner(cx);
        let theme = cx.theme();
        let pickable = self.mode == ContentMode::Files;
        let full_text = SharedString::from(banner.full_text());
        let detail = banner.inline_detail().map(str::to_owned);
        let title_is_a_ref = matches!(banner.symbol, Symbol::Ref(_));
        worktree::row()
            .id("ref-banner")
            .debug_selector(|| "ref-banner".to_owned())
            .flex_none()
            .mx(style::MARGIN)
            .my(style::BAR_PADDING)
            .px(style::ROW_GAP)
            .rounded(style::RADIUS)
            .when_some(banner_glyph(banner.symbol), |row, glyph| {
                row.child(
                    Icon::new(icon(glyph))
                        .size(style::ICON_SIZE)
                        .flex_none()
                        .text_color(theme.muted_foreground),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(style::ROW_GAP)
                    .child(
                        div()
                            .map(|title| {
                                if title_is_a_ref {
                                    title.min_w_0().truncate()
                                } else {
                                    title.flex_none().whitespace_nowrap()
                                }
                            })
                            .text_size(style::TEXT_BODY)
                            .text_color(theme.foreground)
                            .child(SharedString::from(banner.title.clone())),
                    )
                    .when_some(detail, |line, detail| {
                        line.child(
                            div()
                                .debug_selector(|| "ref-banner-detail".to_owned())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(style::TEXT_CAPTION)
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(detail)),
                        )
                    }),
            )
            .tooltip(move |window, cx| Tooltip::new(full_text.clone()).build(window, cx))
            .when(pickable, |row| {
                row.child(
                    Icon::new(icon(Glyph::Disclosure))
                        .size(style::ICON_SIZE)
                        .flex_none()
                        .text_color(theme.muted_foreground),
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::BannerClicked)))
            })
            .into_any_element()
    }

    fn render_banner(&self, cx: &mut Context<Self>) -> AnyElement {
        if style::CompactLayout::on(cx) {
            return self.render_banner_row(cx);
        }
        let banner = self.banner(cx);
        let theme = cx.theme();
        let pickable = self.mode == ContentMode::Files;
        let glyph = banner_glyph(banner.symbol);
        div()
            .id("ref-banner")
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .mx(style::MARGIN)
            .my(style::BAR_PADDING)
            .px(style::MARGIN)
            .py(style::BAR_PADDING)
            .rounded(style::RADIUS)
            .when_some(glyph, |row, glyph| {
                row.child(Icon::new(icon(glyph)).size(style::ICON_SIZE).text_color(
                    if let Glyph::Ref(kind) = glyph {
                        ref_tint(kind, theme)
                    } else {
                        theme.muted_foreground
                    },
                ))
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(style::TEXT_BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(SharedString::from(banner.title.clone())),
                    )
                    .when_some(banner.detail.clone(), |column, detail| {
                        column.child(
                            div()
                                .text_size(style::TEXT_CAPTION)
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(detail)),
                        )
                    }),
            )
            .when(pickable, |row| {
                crate::theme::row_cursor(row, false)
                    .hover(|style| style.bg(theme.list_hover))
                    .child(
                        Icon::new(icon(Glyph::Disclosure))
                            .size(style::ICON_SIZE)
                            .text_color(theme.muted_foreground),
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::BannerClicked)))
            })
            .into_any_element()
    }
}

impl Render for Sidebar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let column = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground);
        let part = div().flex_1().min_h_0().flex().flex_col();
        let part = match self.mode {
            ContentMode::History => part.child(div().flex_1().min_h_0().child(self.refs.clone())),
            ContentMode::Files => part
                .child(self.render_banner(cx))
                .child(div().flex_1().min_h_0().child(self.tree.clone())),
            ContentMode::Changes => match self.changes.clone() {
                Some(changes) => part
                    .child(self.render_banner(cx))
                    .child(div().flex_1().min_h_0().child(changes)),
                None => part.child(self.render_banner(cx)).child(
                    div()
                        .p(style::MARGIN)
                        .text_size(style::TEXT_BODY)
                        .text_color(muted)
                        .child(CHANGES_PENDING),
                ),
            },
        };
        let shortcuts = self.mode_shortcuts(cx).map(|shortcuts| {
            let sidebar = cx.entity().downgrade();
            worktree::render_shortcuts(
                shortcuts,
                move |mode, cx| {
                    sidebar
                        .update(cx, |_, cx| cx.emit(SidebarEvent::ModeClicked(mode)))
                        .ok();
                },
                cx,
            )
        });
        column
            .children(shortcuts)
            .child(part)
            .child(div().flex_none().child(self.pull_requests.clone()))
            .child(div().flex_none().child(self.tasks.clone()))
    }
}
