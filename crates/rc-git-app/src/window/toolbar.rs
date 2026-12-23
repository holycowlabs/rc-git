//! The toolbar row drawn in the transparent titlebar: sidebar toggle, back and forward, the
//! Files/History/Changes switch, then Back to Default and Sync at the trailing edge. With
//! View ▸ Compact Layout on it is a bar of labeled buttons instead (`compact_toolbar`). The sync
//! controls follow `SyncModel`'s availability and titles; while a workflow runs, Sync becomes
//! the way to cancel it and stays on screen.

use gpui::{
    ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Disableable, Icon, Selectable, Sizable};
use rc_git_core::RefKind;
use rc_git_kit::back_forward::{ContentMode, Direction};
use rc_git_kit::compact_bar::{BarAction, BarButton, BarTitle, branch_base, leading_buttons};
use rc_git_kit::guard_copy::{back_to_default_tooltip, sync_tooltip};
use rc_git_kit::ref_menu::RefMenuAction;
use rc_git_kit::sync::back_to_default_title;

use crate::changes::list::ChangeListView;
use crate::icons::{Glyph, icon};
use crate::menus::sidebar_title;
use crate::style;
use crate::window::sync::SyncCommand;
use crate::window::{RepoWindow, WindowEvent};

/// The mode switch's segments, in order.
const MODES: [(ContentMode, &str); 3] = [
    (ContentMode::Files, "Files"),
    (ContentMode::History, "History"),
    (ContentMode::Changes, "Changes"),
];

impl RepoWindow {
    pub(super) fn render_toolbar(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if style::CompactLayout::on(cx) {
            return self.compact_toolbar(cx).into_any_element();
        }
        let modes = self.mode_switch(cx);
        div()
            .id("toolbar")
            .h(style::TOOLBAR_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .pl(style::TRAFFIC_LIGHT_INSET)
            .pr(style::MARGIN)
            .on_click(|event: &ClickEvent, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
            .children(version_badge(cx))
            .child(
                Button::new("toggle-sidebar")
                    .small()
                    .ghost()
                    .icon(Icon::new(icon(Glyph::Sidebar)))
                    .tooltip(sidebar_title(!self.layout.collapsed()))
                    .disabled(self.diff_fills_window(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            )
            .child(self.navigation(cx))
            .child(div().w(style::GROUP_GAP))
            .child(modes)
            .child(self.all_branches_button(cx))
            .child(div().flex_1())
            .child(self.sync_controls(false, cx))
            .into_any_element()
    }

    /// The compact layout's bar: labeled Fetch, Pull, Push and Stash, the repository and branch
    /// in the middle (a click picks a ref as Go to Branch does), then Branch and the sync
    /// controls. The mode switch and back and forward stay in the menus and keys.
    fn compact_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut leading = div().flex().items_center().gap(style::ROW_GAP);
        for button in self.compact_buttons(cx) {
            leading = leading.child(compact_button(button, cx));
        }
        div()
            .id("toolbar")
            .h(style::TOOLBAR_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .pl(style::TRAFFIC_LIGHT_INSET)
            .pr(style::MARGIN)
            .on_click(|event: &ClickEvent, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
            .children(version_badge(cx))
            .child(
                Button::new("toggle-sidebar")
                    .small()
                    .ghost()
                    .icon(Icon::new(icon(Glyph::Sidebar)))
                    .tooltip(sidebar_title(!self.layout.collapsed()))
                    .disabled(self.diff_fills_window(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            )
            .child(div().w(style::GROUP_GAP))
            .child(leading)
            .child(div().flex_1())
            .child(self.compact_title(cx))
            .child(div().flex_1())
            .child(self.new_branch_button(cx))
            .child(self.sync_controls(true, cx))
    }

    fn compact_buttons(&self, cx: &gpui::App) -> [BarButton; 4] {
        let status = self
            .sync
            .as_ref()
            .and_then(|sync| sync.read(cx).remote_status());
        let can_stash = self
            .changes
            .as_ref()
            .is_some_and(|parts| parts.list.read(cx).can_stash(cx));
        leading_buttons(self.sync_availability(cx).as_ref(), status, can_stash)
    }

    pub(crate) fn compact_action(&mut self, action: BarAction, cx: &mut Context<Self>) {
        match action {
            BarAction::Fetch => self.run_sync(SyncCommand::Fetch, cx),
            BarAction::Pull => self.run_sync(SyncCommand::Pull, cx),
            BarAction::Push => self.run_sync(SyncCommand::Push, cx),
            BarAction::Stash => self.with_change_list(cx, ChangeListView::stash),
        }
    }

    pub(super) fn with_change_list(
        &mut self,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut ChangeListView, &mut Context<ChangeListView>),
    ) {
        if let Some(parts) = &self.changes {
            parts.list.update(cx, run);
        }
    }

    fn compact_title(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let title = self
            .shown
            .as_ref()
            .map(|shown| BarTitle::new(&shown.path, self.model.read(cx).head()));
        div()
            .id("compact-title")
            .debug_selector(|| "compact-title".to_owned())
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(style::TEXT_BODY)
            .when_some(title, |row, title| {
                row.child(
                    div()
                        .debug_selector(|| "compact-repository".to_owned())
                        .flex_none()
                        .max_w(style::COMPACT_REPOSITORY_MAXIMUM)
                        .overflow_hidden()
                        .text_ellipsis_middle()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(foreground)
                        .child(SharedString::from(title.repository)),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis_middle()
                        .text_color(muted)
                        .child(SharedString::from(title.branch)),
                )
                .child(
                    div()
                        .debug_selector(|| "compact-title-arrow".to_owned())
                        .flex_none()
                        .text_color(muted)
                        .child("\u{25be}"),
                )
            })
            .hover(move |row| row.text_color(foreground))
            .tooltip(|window, cx| Tooltip::new("Go to Branch (\u{2318}B)").build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.compact_choose_ref(window, cx)))
    }

    fn compact_choose_ref(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            self.close_picker(cx);
        } else {
            self.choose_ref(window, cx);
        }
    }

    fn new_branch_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let model = self.model.read(cx);
        let enabled =
            self.actions.is_some() && branch_base(&model.refs().refs, model.head()).is_some();
        Button::new("compact-branch")
            .debug_selector(|| "compact-branch".to_owned())
            .small()
            .ghost()
            .icon(Icon::new(icon(Glyph::NewBranch)))
            .map(|button| small_label(button, "Branch"))
            .tooltip("New Branch from the Current Branch")
            .disabled(!enabled)
            .on_click(cx.listener(|this, _, window, cx| this.new_branch_at_head(window, cx)))
    }

    fn new_branch_at_head(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let Some(entry) = branch_base(&model.refs().refs, model.head()).cloned() else {
            return;
        };
        self.run_ref_action(RefMenuAction::NewBranch, &entry, window, cx);
    }

    /// The Files/History/Changes switch: one segmented control, the current mode's segment
    /// filled.
    fn mode_switch(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (fill, track) = (theme.tab_active, theme.tab_bar_segmented);
        let (current, other) = (theme.foreground, theme.muted_foreground);
        let mut segments = div()
            .id("mode-switch")
            .debug_selector(|| "mode-switch".to_owned())
            .flex()
            .items_center()
            .gap(style::SEGMENT_INSET)
            .p(style::SEGMENT_INSET)
            .rounded(style::RADIUS)
            .bg(track)
            .text_size(style::TEXT_BODY);
        for (mode, label) in MODES {
            let selected = self.mode == mode;
            segments = segments.child(
                div()
                    .id(label)
                    .h(style::SEGMENT_HEIGHT)
                    .px(style::MARGIN)
                    .flex()
                    .items_center()
                    .rounded(style::RADIUS - style::SEGMENT_INSET)
                    .when(selected, |segment| {
                        segment
                            .bg(fill)
                            .text_color(current)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!selected, |segment| {
                        segment
                            .text_color(other)
                            .hover(move |segment| segment.text_color(current))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.switch_mode(mode, cx))),
            );
        }
        segments
    }

    fn all_branches_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Button::new("all-branches")
            .small()
            .ghost()
            .icon(Icon::new(icon(Glyph::Ref(RefKind::LocalBranch))))
            .label("All Branches")
            .selected(self.shows_all_branches(cx))
            .disabled(self.all_branches.is_none())
            .tooltip("Show All Branches (\u{2325}\u{2318}A)")
            .on_click(cx.listener(|this, _, _, cx| this.toggle_all_branches(cx)))
    }

    fn navigation(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .debug_selector(|| "navigation".to_owned())
            .flex()
            .items_center()
            .child(
                Button::new("back")
                    .small()
                    .ghost()
                    .icon(Icon::new(icon(Glyph::Back)))
                    .tooltip("Back (\u{2318}[)")
                    .disabled(!self.can_go_back)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(WindowEvent::Navigate(Direction::Back));
                    })),
            )
            .child(
                Button::new("forward")
                    .small()
                    .ghost()
                    .icon(Icon::new(icon(Glyph::Forward)))
                    .tooltip("Forward (\u{2318}])")
                    .disabled(!self.can_go_forward)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(WindowEvent::Navigate(Direction::Forward));
                    })),
            )
    }

    /// Back to Default and Sync; `labeled` names them, as the compact bar labels every button.
    fn sync_controls(&self, labeled: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let availability = self.sync_availability(cx);
        let (tooltip, default_title, busy) = match &self.sync {
            Some(sync) => {
                let sync = sync.read(cx);
                (
                    sync_tooltip(sync.state(), sync.remote_status(), sync.status_error()),
                    back_to_default_title(sync.default_branch()),
                    sync.is_busy(),
                )
            }
            None => ("Sync".to_owned(), back_to_default_title(None), false),
        };
        let can_back = availability.is_some_and(|a| a.can_back_to_default);
        let sync_enabled = availability.is_some_and(|a| a.sync_button_enabled());
        div()
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .child(
                Button::new("back-to-default")
                    .small()
                    .ghost()
                    .icon(Icon::new(icon(Glyph::BackToDefault)))
                    .when(labeled, |button| small_label(button, "Default Branch"))
                    .tooltip(back_to_default_tooltip(&default_title))
                    .disabled(!can_back)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.run_sync(SyncCommand::BackToDefault, cx);
                    })),
            )
            .child(
                Button::new("sync")
                    .small()
                    .ghost()
                    .icon(Icon::new(icon(if busy {
                        Glyph::Busy
                    } else {
                        Glyph::Sync
                    })))
                    .when(labeled, |button| small_label(button, "Sync"))
                    .tooltip(tooltip)
                    .disabled(!sync_enabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if busy {
                            this.cancel_sync(cx);
                        } else {
                            this.run_sync(SyncCommand::Sync, cx);
                        }
                    })),
            )
    }
}

fn compact_button(button: BarButton, cx: &mut Context<RepoWindow>) -> impl IntoElement + use<> {
    let (id, glyph) = match button.action {
        BarAction::Fetch => ("compact-fetch", Glyph::Fetch),
        BarAction::Pull => ("compact-pull", Glyph::Pull),
        BarAction::Push => ("compact-push", Glyph::Push),
        BarAction::Stash => ("compact-stash", Glyph::Stash),
    };
    let action = button.action;
    let badge = (button.count > 0).then(|| count_badge(button.count, cx.theme()));
    Button::new(id)
        .debug_selector(move || id.to_owned())
        .small()
        .ghost()
        .icon(Icon::new(icon(glyph)))
        .map(|this| small_label(this, button.label))
        .children(badge)
        .tooltip(button.tooltip)
        .disabled(!button.enabled)
        .on_click(cx.listener(move |this, _, _, cx| this.compact_action(action, cx)))
}

// gpui-component: Button::label ignores the button's own text_size => size a child instead
fn small_label(button: Button, text: &'static str) -> Button {
    button.accessibility_label(text).child(
        div()
            .debug_selector(move || format!("toolbar-label-{text}"))
            .text_size(style::TEXT_CAPTION)
            .child(text),
    )
}

fn count_badge(count: usize, theme: &gpui_component::Theme) -> impl IntoElement + use<> {
    div()
        .debug_selector(|| "count-badge".to_owned())
        .flex()
        .items_center()
        .justify_center()
        .h(style::COUNT_BADGE_HEIGHT)
        .min_w(style::COUNT_BADGE_HEIGHT)
        .px(style::COUNT_BADGE_INSET)
        .rounded_full()
        .bg(crate::theme::selection_fill(theme))
        .text_size(style::TEXT_COUNT_BADGE)
        .font_weight(FontWeight::BOLD)
        .text_color(gpui::white())
        .child(SharedString::from(count.to_string()))
}

/// The version the bundle was stamped with, right of the traffic lights
/// (`MainWindowController.buildVersionBadge`): the short version, then the build label in its
/// own color when one was stamped, with the full version line as its tooltip. `None` before
/// the stamp was read (tests).
fn version_badge(cx: &gpui::App) -> Option<impl IntoElement + use<>> {
    let build = crate::update::BuildInfo::build(cx)?;
    let line = SharedString::from(build.version_line());
    Some(
        div()
            .id("version-badge")
            .text_size(style::TEXT_CAPTION)
            .text_color(cx.theme().muted_foreground)
            .child(SharedString::from(build.short_version()))
            .when_some(build.label.clone(), |badge, label| {
                badge.flex().items_center().gap(style::ROW_GAP).child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::rgb(label.color))
                        .child(SharedString::from(label.text)),
                )
            })
            .tooltip(move |window, cx| Tooltip::new(line.clone()).build(window, cx)),
    )
}
