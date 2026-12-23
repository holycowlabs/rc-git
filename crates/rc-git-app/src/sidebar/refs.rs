//! The ref list (`RefsViewController`): a filter field over the Working Tree row, the refs
//! grouped by namespace in natural order, and the refs whose target could not be read. History
//! shows it in the sidebar as a folder tree whose nodes collapse and hide; Files shows it flat
//! in the ⌘B picker under the banner. Grouping, order, matching and the Return pick come from
//! [`RefList`], the tree from [`ref_tree`](rc_git_kit::ref_tree).

use std::ops::Range;

use gpui::MouseButton;
use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, StyledText, Subscription,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, uniform_list,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_component::scroll::Scrollbar;
use gpui_component::{ActiveTheme, Icon, Sizable};
use rc_git_core::{EntryKind, Head, RefEntry, RefKind};
use rc_git_kit::branch_counts::BranchCountsModel;
use rc_git_kit::browser::{BrowserEvent, BrowserModel};
use rc_git_kit::picker;
use rc_git_kit::platform::stores::RefTreeStore;
use rc_git_kit::ref_filter::{
    OutlineKey, OutlineStep, RefList, RefRow as Row, outline_step, query, ref_rows,
};
use rc_git_kit::ref_menu::{self, RefMenu, RefMenuAction, ref_menu};
use rc_git_kit::ref_tree::{RefNode, RefTreeRow, RefTreeState};

use crate::cut_text::name_tooltip;
use crate::icons::{Glyph, icon, is_accented, ref_tint};
use crate::menus::NextPane;
use crate::search::{PanelKey, keys};
use crate::style;

/// The text of the tooltip on the branch row `HEAD` is on, read when the row draws.
pub type HeadTooltip = std::rc::Rc<dyn Fn(&gpui::App) -> Option<String>>;

/// The label of the Working Tree row; also what its filter matches.
pub const WORKING_TREE: &str = "Working Tree";

/// What the list tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefListEvent {
    /// A ref was picked.
    Picked(RefEntry),
    /// The Working Tree row was picked.
    WorkingTree,
    /// Escape in the filter: the picker closes.
    Dismissed,
    /// The context menu asked for a mutating action on a ref.
    Action(RefMenuAction, RefEntry),
    /// Tab in the focused tree: the keyboard moves on to the History list.
    TabOut,
}

/// The ref list of one window.
pub struct RefListView {
    model: Entity<BrowserModel>,
    filter: Entity<InputState>,
    rows: Vec<Row>,
    /// The row the context menu was opened on.
    menu_target: Option<Row>,
    /// Where the sidebar tree's collapsed and hidden nodes are saved; `None` in the picker and
    /// before a repository opens, which list flat.
    tree: Option<RefTreeStore>,
    tree_state: RefTreeState,
    /// The row the arrows moved to: in the picker it only highlights, and Return picks it; in
    /// the sidebar it is the row browsed.
    highlight: Option<usize>,
    /// Whether this list is the ⌘B picker rather than the History sidebar.
    picker: bool,
    scroll: UniformListScrollHandle,
    /// The sidebar tree's own focus under View ▸ Compact Layout, for the arrows and Return.
    tree_focus: FocusHandle,
    branch_counts: Option<Entity<BranchCountsModel>>,
    head_tooltip: Option<HeadTooltip>,
    shown_branches: Vec<String>,
    /// The last range the list drew this frame. gpui's list also renders `0..1` to measure a
    /// row before its own call, and only order tells the calls apart: the last one wins.
    drawn_range: Option<Range<usize>>,
    publish_scheduled: bool,
    #[cfg(test)]
    told: Vec<Vec<String>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<RefListEvent> for RefListView {}

impl Focusable for RefListView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl RefListView {
    /// A list over `model`'s refs.
    pub fn new(model: Entity<BrowserModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter refs"));
        let subscriptions = vec![
            cx.subscribe(&model, |this, _, event: &BrowserEvent, cx| {
                if *event == BrowserEvent::RefsChanged {
                    this.reload(cx);
                }
            }),
            cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.reload(cx);
                }
            }),
        ];
        let mut view = Self {
            model,
            filter,
            rows: Vec::new(),
            menu_target: None,
            tree: None,
            tree_state: RefTreeState::default(),
            highlight: None,
            picker: false,
            scroll: UniformListScrollHandle::new(),
            tree_focus: cx.focus_handle(),
            branch_counts: None,
            head_tooltip: None,
            shown_branches: Vec::new(),
            drawn_range: None,
            publish_scheduled: false,
            #[cfg(test)]
            told: Vec::new(),
            _subscriptions: subscriptions,
        };
        view.reload(cx);
        view
    }

    /// The labels on screen, in order, for tests: a section as `# title`, a tree row indented
    /// two spaces a level, ` +` after a collapsed node and ` (hidden)` after a hidden one.
    #[cfg(test)]
    pub(crate) fn labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::WorkingTree => WORKING_TREE.to_owned(),
                Row::Header(title) => format!("# {title}"),
                Row::Ref(entry) => entry.short_name.clone(),
                Row::Node(node) => {
                    let collapsed = !node.expanded && !matches!(node.node, RefNode::Ref(_));
                    format!(
                        "{}{}{}{}",
                        if node.depth == 0 { "# " } else { "" },
                        "  ".repeat(node.depth.saturating_sub(1)),
                        node.label,
                        if collapsed { " +" } else { "" },
                    ) + if node.hidden { " (hidden)" } else { "" }
                }
                Row::Unreadable(broken) => broken.full_name.clone(),
            })
            .collect()
    }

    /// Where the tooltip of the branch row `HEAD` is on comes from.
    pub fn set_head_tooltip(&mut self, tooltip: HeadTooltip) {
        self.head_tooltip = Some(tooltip);
    }

    /// Shows `counts`' ahead/behind labels beside the local branches, and tells it which
    /// branches are on screen.
    pub fn set_branch_counts(&mut self, counts: Entity<BranchCountsModel>, cx: &mut Context<Self>) {
        self.branch_counts = Some(counts);
        cx.notify();
    }

    fn report_shown_branches(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.drawn_range = Some(range);
        if self.publish_scheduled {
            return;
        }
        self.publish_scheduled = true;
        let view = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = view.update(cx, Self::publish_shown_branches);
        });
    }

    fn publish_shown_branches(&mut self, cx: &mut Context<Self>) {
        self.publish_scheduled = false;
        let Some(range) = self.drawn_range.take() else {
            return;
        };
        let Some(counts) = self.branch_counts.clone() else {
            return;
        };
        if self.picker || !style::CompactLayout::on(cx) {
            return;
        }
        let shown: Vec<String> = self.rows
            [range.start.min(self.rows.len())..range.end.min(self.rows.len())]
            .iter()
            .filter_map(Row::entry)
            .filter(|entry| entry.kind == RefKind::LocalBranch)
            .map(|entry| entry.full_name.clone())
            .collect();
        if shown == self.shown_branches {
            return;
        }
        self.shown_branches.clone_from(&shown);
        #[cfg(test)]
        self.told.push(shown.clone());
        counts
            .update(cx, |counts, cx| counts.set_visible(shown, cx))
            .detach();
    }

    /// Each list of branches told to the counts model as on screen since the last call.
    #[cfg(test)]
    pub(crate) fn take_told(&mut self) -> Vec<Vec<String>> {
        std::mem::take(&mut self.told)
    }

    /// Calls the row renderer's range report as gpui's list does, once per `ranges` item in
    /// one frame.
    #[cfg(test)]
    pub(crate) fn draw_ranges(&mut self, ranges: &[Range<usize>], cx: &mut Context<Self>) {
        for range in ranges {
            self.report_shown_branches(range.clone(), cx);
        }
    }

    /// The ahead/behind label beside the local branch `full_name`, as drawn.
    #[cfg(test)]
    pub(crate) fn branch_count(&self, full_name: &str, cx: &gpui::App) -> Option<String> {
        self.branch_counts.as_ref()?.read(cx).label(full_name)
    }

    /// Shows the refs as a folder tree whose state `store` keeps: the sidebar's list once a
    /// repository is open.
    pub fn show_tree(&mut self, store: RefTreeStore, cx: &mut Context<Self>) {
        self.tree_state = store.load();
        self.tree = Some(store);
        self.share_tree_state(cx);
        self.reload(cx);
    }

    fn share_tree_state(&self, cx: &mut Context<Self>) {
        if self.tree.is_some() {
            let state = self.tree_state.clone();
            self.model
                .update(cx, |model, cx| model.set_ref_tree_state(state, cx));
        }
    }

    fn change_tree(&mut self, change: impl FnOnce(&mut RefTreeState), cx: &mut Context<Self>) {
        change(&mut self.tree_state);
        if let Some(store) = &self.tree
            && let Err(error) = store.save(&self.tree_state)
        {
            self.model.update(cx, |_, cx| {
                cx.emit(BrowserEvent::Error(error.to_string()));
            });
        }
        self.share_tree_state(cx);
        self.reload(cx);
    }

    /// Picks the row at `index`, as a click does. A section or folder row collapses or
    /// expands, except while a filter is typed: the tree then shows every match expanded.
    pub fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        match self.rows.get(index) {
            Some(Row::WorkingTree) => cx.emit(RefListEvent::WorkingTree),
            Some(Row::Node(node)) if !matches!(node.node, RefNode::Ref(_)) => {
                if query(&self.filter.read(cx).value()).is_some() {
                    return;
                }
                let key = node.key.clone();
                self.change_tree(|state| state.toggle_collapsed(&key), cx);
            }
            Some(row) => {
                if let Some(entry) = row.entry() {
                    cx.emit(RefListEvent::Picked(entry.clone()));
                }
            }
            None => {}
        }
    }

    /// Hides the node at `index` when it shows, shows it when it is hidden.
    pub fn toggle_hidden(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Row::Node(node)) = self.rows.get(index) else {
            return;
        };
        let (key, hidden) = (node.key.clone(), node.hidden);
        self.change_tree(
            |state| {
                if hidden {
                    state.reveal(&key);
                } else {
                    state.toggle_hidden(&key);
                }
            },
            cx,
        );
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value().to_string();
        let model = self.model.read(cx);
        let list = RefList::new(model.refs().clone());
        let has_work_dir = has_work_dir(model);
        self.rows = ref_rows(
            &list,
            has_work_dir,
            &filter,
            self.tree.as_ref().map(|_| &self.tree_state),
        );
        self.highlight = self.initial_highlight(&list, &filter, cx);
        if let Some(row) = self.highlight {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Makes this list the ⌘B picker: the arrows only highlight, Return picks the highlighted
    /// row, and Escape closes it.
    pub fn set_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = true;
        self.reload(cx);
    }

    /// The highlighted row.
    #[cfg(test)]
    pub(crate) fn highlight(&self) -> Option<usize> {
        self.highlight
    }

    /// Where the highlight starts: in the picker with a filter typed, the best match, or the
    /// Working Tree row when only it matches; otherwise the row browsed now.
    fn initial_highlight(&self, list: &RefList, filter: &str, cx: &Context<Self>) -> Option<usize> {
        if self.picker && query(filter).is_some() {
            let best = list.best_match(filter).and_then(|entry| {
                self.rows.iter().position(|row| {
                    row.entry()
                        .is_some_and(|found| found.full_name == entry.full_name)
                })
            });
            return best.or_else(|| self.rows.iter().position(|row| *row == Row::WorkingTree));
        }
        self.rows.iter().position(|row| self.is_current(row, cx))
    }

    fn is_pickable(&self, index: usize) -> bool {
        self.rows
            .get(index)
            .is_some_and(|row| *row == Row::WorkingTree || row.entry().is_some())
    }

    /// The arrows, Return and Escape from the filter.
    fn key(&mut self, key: PanelKey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            PanelKey::Up | PanelKey::Down => {
                // the row browsed sits in a collapsed folder => no start row; moving would pick the first ref
                if !self.picker
                    && self.highlight.is_none()
                    && query(&self.filter.read(cx).value()).is_none()
                {
                    return;
                }
                let step = if key == PanelKey::Up { -1 } else { 1 };
                let next = picker::next_pickable(self.highlight, step, self.rows.len(), |row| {
                    self.is_pickable(row)
                });
                let Some(row) = next else {
                    return;
                };
                self.highlight = Some(row);
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                if !self.picker {
                    self.pick(row, cx);
                }
                cx.notify();
            }
            PanelKey::Enter if self.picker => {
                let filtered = query(&self.filter.read(cx).value()).is_some();
                let first = (0..self.rows.len()).find(|row| self.is_pickable(*row));
                if let Some(row) = picker::ref_picker_return(self.highlight, filtered, first) {
                    self.pick_or_close(row, cx);
                }
            }
            PanelKey::Enter => self.pick_best(cx),
            PanelKey::Escape if self.picker => cx.emit(RefListEvent::Dismissed),
            PanelKey::Escape => {
                self.filter
                    .update(cx, |filter, cx| filter.set_value("", window, cx));
                self.reload(cx);
            }
        }
    }

    fn clicked(&mut self, index: usize, event: &gpui::ClickEvent, cx: &mut Context<Self>) {
        self.click(index, event.click_count(), cx);
    }

    /// Whether the sidebar tree takes the keyboard itself: View ▸ Compact Layout, not the picker.
    fn keyed_tree(&self, cx: &gpui::App) -> bool {
        !self.picker && style::CompactLayout::on(cx)
    }

    /// Puts the keyboard in the sidebar tree, as Tab from the History list does.
    pub fn focus_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.tree_focus, cx);
        cx.notify();
    }

    /// Whether the sidebar tree has the keyboard.
    #[cfg(test)]
    pub(crate) fn tree_focused(&self, window: &Window) -> bool {
        self.tree_focus.is_focused(window)
    }

    /// The focused tree's keys, as a Finder outline: Up and Down select the row above or
    /// below and browse it when it is a ref, Left and Right fold and unfold, and Return checks
    /// out as a double-click does. Tab is [`NextPane`].
    fn tree_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = match event.keystroke.key.as_str() {
            "up" => OutlineKey::Up,
            "down" => OutlineKey::Down,
            "left" => OutlineKey::Left,
            "right" => OutlineKey::Right,
            "enter" => {
                cx.stop_propagation();
                self.tree_return(cx);
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        match outline_step(&self.rows, self.highlight, key) {
            Some(OutlineStep::Move(row)) => {
                self.highlight = Some(row);
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                if self.is_pickable(row) {
                    self.pick(row, cx);
                }
                cx.notify();
            }
            Some(OutlineStep::Toggle(key)) => self.fold(&key, cx),
            None => {}
        }
    }

    /// Folds or unfolds the node `key` and keeps it selected; a typed filter shows every match
    /// unfolded, so it does nothing then.
    fn fold(&mut self, key: &str, cx: &mut Context<Self>) {
        if query(&self.filter.read(cx).value()).is_some() {
            return;
        }
        self.change_tree(|state| state.toggle_collapsed(key), cx);
        self.highlight = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Node(node) if node.key == key));
        cx.notify();
    }

    /// Return in the focused tree: a ref checks out as its double-click does, a section or
    /// folder folds or unfolds.
    fn tree_return(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.highlight else {
            return;
        };
        if let Some((action, entry)) = self.double_click_action(index, cx) {
            cx.emit(RefListEvent::Action(action, entry));
        } else if let Some(Row::Node(node)) = self.rows.get(index)
            && !matches!(node.node, RefNode::Ref(_))
        {
            let key = node.key.clone();
            self.fold(&key, cx);
        }
    }

    pub(crate) fn click(&mut self, index: usize, count: usize, cx: &mut Context<Self>) {
        // == 2, not >= 2: a triple click would queue a second checkout behind the first
        if count == 2
            && let Some((action, entry)) = self.double_click_action(index, cx)
        {
            cx.emit(RefListEvent::Action(action, entry));
            return;
        }
        if self.is_pickable(index) {
            self.highlight = Some(index);
        }
        if self.picker {
            self.pick_or_close(index, cx);
        } else {
            self.pick(index, cx);
        }
        cx.notify();
    }

    fn double_click_action(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> Option<(RefMenuAction, RefEntry)> {
        if self.picker {
            return None;
        }
        let entry = self.rows.get(index)?.entry()?.clone();
        let model = self.model.read(cx);
        ref_menu::double_click(&entry, model.head(), has_work_dir(model))
            .map(|action| (action, entry))
    }

    /// The picker's pick: the row browsed now closes it with nothing to reload, so the tree
    /// keeps its expanded folders.
    fn pick_or_close(&mut self, index: usize, cx: &mut Context<Self>) {
        let current = self
            .rows
            .get(index)
            .is_some_and(|row| self.is_current(row, cx));
        if current {
            cx.emit(RefListEvent::Dismissed);
        } else {
            self.pick(index, cx);
        }
    }

    /// Return in the sidebar's filter: the best match by [`RefList::best_match`], else the
    /// Working Tree row when it is the only one left.
    fn pick_best(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value().to_string();
        let list = RefList::new(self.model.read(cx).refs().clone());
        if let Some(entry) = list.best_match(&filter) {
            cx.emit(RefListEvent::Picked(entry));
        } else if self.rows.first() == Some(&Row::WorkingTree) {
            cx.emit(RefListEvent::WorkingTree);
        }
    }

    fn is_current(&self, row: &Row, cx: &Context<Self>) -> bool {
        let model = self.model.read(cx);
        row.is_current(model.browsing_working_tree(), model.selected_ref())
    }

    /// The tooltip text the branch row `HEAD` is on shows now.
    #[cfg(test)]
    pub(crate) fn head_tooltip_text(&self, cx: &gpui::App) -> Option<String> {
        self.head_tooltip.as_ref().and_then(|tooltip| tooltip(cx))
    }

    fn head_tooltip_for(&self, head: bool, cx: &gpui::App) -> Option<String> {
        self.head_tooltip.as_ref().filter(|_| head)?(cx)
    }

    fn branch_count_label(
        &self,
        row: Option<&Row>,
        blue: bool,
        cx: &gpui::App,
    ) -> Option<gpui::Div> {
        let entry = row?.entry()?;
        let text = self
            .branch_counts
            .as_ref()?
            .read(cx)
            .label(&entry.full_name)?;
        Some(
            div()
                .flex_none()
                .text_size(style::TEXT_CAPTION)
                .text_color(on_blue(blue, cx.theme().muted_foreground))
                .child(SharedString::from(text)),
        )
    }

    /// `focused`: whether the sidebar tree has the keyboard, so its selected row turns blue.
    fn render_row(
        &self,
        index: usize,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let row = self.rows.get(index).cloned();
        let current = row.as_ref().is_some_and(|row| self.is_current(row, cx));
        let head = row
            .as_ref()
            .is_some_and(|row| row.is_head(self.model.read(cx).head()));
        let mode_row_holds_it =
            style::CompactLayout::on(cx) && !self.picker && matches!(row, Some(Row::WorkingTree));
        let lit = !mode_row_holds_it
            && self
                .highlight
                .map_or(current, |highlight| highlight == index);
        let blue = lit && focused && self.keyed_tree(cx);
        let tertiary = on_blue(blue, crate::theme::tertiary(cx));
        let look = row.map(RowLook::for_row).unwrap_or_default();
        let group = SharedString::from(format!("ref-row-{index}"));
        let mut element = div()
            .id(index)
            .group(group.clone())
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .rounded(style::RADIUS);
        element = if self.picker {
            element.h(style::PANEL_ROW_HEIGHT).px(style::MARGIN)
        } else {
            element
                .h(style::row_height(style::SIDEBAR_ROW_HEIGHT, cx))
                .pr(style::ROW_GAP)
                .pl(style::ROW_GAP + style::FOLDER_INDENT * f32::from(look.indent))
        };
        element = text_style(
            element,
            look.heading,
            style::CompactLayout::on(cx) && !self.picker,
            cx,
        );
        if look.clickable() {
            let compact = style::CompactLayout::on(cx) && !self.picker;
            element = crate::theme::row_hover(element, compact, theme.list_hover)
                .on_click(cx.listener(move |this, event, window, cx| {
                    if this.keyed_tree(cx) {
                        window.focus(&this.tree_focus, cx);
                    }
                    this.clicked(index, event, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, _| {
                        this.menu_target = this
                            .rows
                            .get(index)
                            .filter(|row| matches!(row, Row::Ref(_) | Row::Node(_)))
                            .cloned();
                    }),
                );
        }
        element = selected_fill(element, lit, blue, theme);
        if let Some(expanded) = look.disclosure {
            element = element.child(disclosure(expanded, tertiary));
        } else if look.tree {
            element = element.child(div().w(style::ICON_SIZE).flex_none());
        }
        if let Some(glyph) = look.glyph {
            let compact = style::CompactLayout::on(cx) && !self.picker;
            let tint = on_blue(blue, glyph_tint(glyph, head, compact, theme));
            element = element.child(
                Icon::new(icon(glyph))
                    .size(style::ICON_SIZE)
                    .flex_none()
                    .text_color(tint)
                    .when(look.hidden, |icon| icon.opacity(HIDDEN_OPACITY)),
            );
        }
        let text = StyledText::new(look.label.clone());
        let note = self.head_tooltip_for(head && !self.picker, cx);
        let mut element = element
            .tooltip(name_tooltip(
                text.layout().clone(),
                look.label,
                look.full_name,
                note,
            ))
            .child(label(text, look.hidden, head))
            .children(self.branch_count_label(self.rows.get(index), blue, cx))
            .when(head, |row| row.child(tick(on_blue(blue, theme.foreground))));
        if look.tree {
            element = element.child(eye(index, look.hidden, group, theme.muted_foreground, cx));
        }
        div()
            .w_full()
            .when(!self.picker, |row| row.px(style::MARGIN))
            .child(element)
    }
}

const HIDDEN_OPACITY: f32 = 0.45;

/// A selected row's fill: the blue selection with white text in a focused tree, else grey.
fn selected_fill(
    row: gpui::Stateful<gpui::Div>,
    lit: bool,
    blue: bool,
    theme: &gpui_component::Theme,
) -> gpui::Stateful<gpui::Div> {
    if blue {
        row.debug_selector(|| "ref-selection-fill".to_owned())
            .bg(crate::theme::selection_fill(theme))
            .text_color(gpui::white())
    } else if lit {
        row.bg(theme.list_active)
    } else {
        row
    }
}

/// `color`, or white on the blue fill of a focused tree's selected row.
fn on_blue(blue: bool, color: gpui::Hsla) -> gpui::Hsla {
    if blue { gpui::white() } else { color }
}

fn disclosure(expanded: bool, color: gpui::Hsla) -> Icon {
    let glyph = if expanded {
        Glyph::Expanded
    } else {
        Glyph::Collapsed
    };
    Icon::new(icon(glyph))
        .size(style::ICON_SIZE)
        .flex_none()
        .text_color(color)
}

fn tick(color: gpui::Hsla) -> Icon {
    Icon::new(icon(Glyph::TickOn))
        .size(style::ICON_SIZE)
        .flex_none()
        .text_color(color)
}

fn has_work_dir(model: &BrowserModel) -> bool {
    model
        .repository()
        .is_some_and(|repository| repository.work_dir().is_some())
}

fn label(text: StyledText, hidden: bool, head: bool) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .when(hidden, |label| label.opacity(HIDDEN_OPACITY))
        .when(head, |label| label.font_weight(FontWeight::BOLD))
        .child(text)
}

fn text_style<E: Styled>(row: E, heading: bool, compact: bool, cx: &gpui::App) -> E {
    let theme = cx.theme();
    if heading {
        let (size, weight, color) =
            heading_look(compact, crate::theme::tertiary(cx), theme.muted_foreground);
        row.text_size(size).font_weight(weight).text_color(color)
    } else {
        row.text_size(style::TEXT_BODY).text_color(theme.foreground)
    }
}

/// A sidebar section heading's size, weight and color.
pub(crate) fn heading_look(
    compact: bool,
    tertiary: gpui::Hsla,
    secondary: gpui::Hsla,
) -> (gpui::Rems, FontWeight, gpui::Hsla) {
    if compact {
        (style::TEXT_SECTION, FontWeight::SEMIBOLD, secondary)
    } else {
        (style::TEXT_CAPTION, FontWeight::MEDIUM, tertiary)
    }
}

fn glyph_tint(
    glyph: Glyph,
    head: bool,
    compact: bool,
    theme: &gpui_component::Theme,
) -> gpui::Hsla {
    if compact && glyph != Glyph::Warning {
        return if head {
            crate::theme::selection_fill(theme)
        } else {
            theme.muted_foreground
        };
    }
    if let Glyph::Ref(kind) = glyph {
        ref_tint(kind, theme)
    } else if is_accented(glyph) {
        theme.muted_foreground
    } else {
        theme.warning
    }
}

fn eye(
    index: usize,
    hidden: bool,
    group: SharedString,
    color: gpui::Hsla,
    cx: &mut Context<RefListView>,
) -> impl IntoElement + use<> {
    let glyph = if hidden { Glyph::Hidden } else { Glyph::Shown };
    div()
        .id(("ref-eye", index))
        .flex_none()
        .when(!hidden, |eye| {
            eye.opacity(0.).group_hover(group, |eye| eye.opacity(1.))
        })
        .child(
            Icon::new(icon(glyph))
                .size(style::ICON_SIZE)
                .text_color(color),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_hidden(index, cx);
            }),
        )
}

#[derive(Default)]
struct RowLook {
    glyph: Option<Glyph>,
    label: String,
    /// The label, or a ref's whole name where the label is only its part inside a folder.
    full_name: String,
    heading: bool,
    disclosure: Option<bool>,
    indent: u16,
    hidden: bool,
    tree: bool,
}

impl RowLook {
    fn for_row(row: Row) -> Self {
        let (glyph, label) = match row {
            Row::WorkingTree => (Glyph::WorkingTree, WORKING_TREE.to_owned()),
            Row::Header(title) => {
                return Self {
                    label: title.to_owned(),
                    full_name: title.to_owned(),
                    heading: true,
                    ..Self::default()
                };
            }
            Row::Ref(entry) => (Glyph::Ref(entry.kind), entry.short_name),
            Row::Node(node) => return Self::of(node),
            Row::Unreadable(broken) => (Glyph::Warning, broken.full_name),
        };
        Self {
            glyph: Some(glyph),
            full_name: label.clone(),
            label,
            ..Self::default()
        }
    }

    fn of(node: RefTreeRow) -> Self {
        let disclosure = (!matches!(node.node, RefNode::Ref(_))).then_some(node.expanded);
        let full_name = match &node.node {
            RefNode::Ref(entry) => entry.short_name.clone(),
            RefNode::Section { .. } | RefNode::Folder { .. } => node.label.clone(),
        };
        let (glyph, heading) = match node.node {
            RefNode::Section { .. } => (None, true),
            RefNode::Folder { .. } => (Some(Glyph::Entry(EntryKind::Tree)), false),
            RefNode::Ref(entry) => (Some(Glyph::Ref(entry.kind)), false),
        };
        Self {
            glyph,
            label: node.label,
            full_name,
            heading,
            disclosure,
            indent: u16::try_from(node.depth).unwrap_or(u16::MAX),
            hidden: node.hidden,
            tree: true,
        }
    }

    fn clickable(&self) -> bool {
        !self.heading || self.tree
    }
}

impl Render for RefListView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = if self.picker {
            crate::search::field(Input::new(&self.filter).appearance(false), cx)
        } else {
            div()
                .px(style::MARGIN)
                .pt(style::BAR_PADDING)
                .child(Input::new(&self.filter).small())
        };
        let list = if self.picker {
            crate::search::body()
        } else {
            div().flex_1().min_h_0()
        };
        let list = if self.keyed_tree(cx) {
            list.track_focus(&self.tree_focus)
                .key_context("RefTree")
                .on_key_down(cx.listener(Self::tree_key))
                .on_action(cx.listener(|_, _: &NextPane, _, cx| cx.emit(RefListEvent::TabOut)))
        } else {
            list
        };
        let root = div()
            .id("ref-list")
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.menu_target = None))
            .size_full()
            .flex()
            .flex_col()
            .when(!self.picker, |root| root.gap(style::ROW_GAP))
            .child(filter)
            .child(
                list.relative()
                    .child(
                        uniform_list(
                            "refs",
                            self.rows.len(),
                            cx.processor(|this, range: Range<usize>, window, cx| {
                                this.report_shown_branches(range.clone(), cx);
                                let focused = this.tree_focus.is_focused(window);
                                let mut rows = Vec::with_capacity(range.len());
                                for index in range {
                                    rows.push(this.render_row(index, focused, cx));
                                }
                                rows
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .child(Scrollbar::vertical(&self.scroll)),
            );
        keys(root, cx, Self::key).context_menu({
            let weak = cx.entity().downgrade();
            move |menu, _, cx| {
                let Some(list) = weak.upgrade() else {
                    return menu;
                };
                let list = list.read(cx);
                let Some(target) = list.menu_target.clone() else {
                    return menu;
                };
                let menu = match &target {
                    Row::Node(node) => {
                        let menu = tree_menu(menu, node, &list.tree_state, &weak);
                        if target.entry().is_some() {
                            menu.separator()
                        } else {
                            menu
                        }
                    }
                    Row::WorkingTree | Row::Header(_) | Row::Ref(_) | Row::Unreadable(_) => menu,
                };
                let model = list.model.read(cx);
                let (head, has_work_dir) = (model.head(), has_work_dir(model));
                ref_context_menu(menu, target.entry().cloned(), head, has_work_dir, &weak)
            }
        })
    }
}

fn tree_menu(
    menu: gpui_component::menu::PopupMenu,
    node: &RefTreeRow,
    state: &RefTreeState,
    list: &gpui::WeakEntity<RefListView>,
) -> gpui_component::menu::PopupMenu {
    let hide = if node.hidden { "Show" } else { "Hide" };
    let only = if state.shown_only.contains(&node.key) {
        "Stop Showing Only This"
    } else {
        "Show Only This"
    };
    let (key, hidden) = (node.key.clone(), node.hidden);
    let change = move |change: Box<dyn Fn(&mut RefTreeState)>| {
        let list = list.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
            list.update(cx, |list, cx| list.change_tree(|state| change(state), cx))
                .ok();
        }
    };
    let toggle_key = key.clone();
    let mut menu = menu
        .item(
            PopupMenuItem::new(hide).on_click(change(Box::new(move |state| {
                if hidden {
                    state.reveal(&toggle_key);
                } else {
                    state.toggle_hidden(&toggle_key);
                }
            }))),
        )
        .item(
            PopupMenuItem::new(only).on_click(change(Box::new(move |state| {
                state.toggle_shown_only(&key);
            }))),
        );
    if state.filters_refs() {
        menu = menu.item(
            PopupMenuItem::new("Show All Refs").on_click(change(Box::new(RefTreeState::show_all))),
        );
    }
    menu
}

/// The ref list's context menu for `target`, as kit's [`ref_menu()`] lays it out.
fn ref_context_menu(
    mut menu: gpui_component::menu::PopupMenu,
    target: Option<RefEntry>,
    head: Option<&Head>,
    has_work_dir: bool,
    list: &gpui::WeakEntity<RefListView>,
) -> gpui_component::menu::PopupMenu {
    let Some(entry) = target else {
        return menu;
    };
    match ref_menu(&entry, head, has_work_dir) {
        RefMenu::NotExact(note) => menu.item(PopupMenuItem::new(note).disabled(true)),
        RefMenu::Items(items) => {
            for (separated, action, title) in items {
                if separated {
                    menu = menu.separator();
                }
                let (list, entry) = (list.clone(), entry.clone());
                menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
                    list.update(cx, |_, cx| {
                        cx.emit(RefListEvent::Action(action, entry.clone()));
                    })
                    .ok();
                }));
            }
            menu
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_section_headings_are_11_pt_semibold_secondary() {
        let (tertiary, secondary) = (gpui::black(), gpui::white());
        assert_eq!(
            heading_look(true, tertiary, secondary),
            (style::TEXT_SECTION, FontWeight::SEMIBOLD, secondary)
        );
        assert_eq!(
            heading_look(false, tertiary, secondary),
            (style::TEXT_CAPTION, FontWeight::MEDIUM, tertiary)
        );
    }

    #[test]
    fn compact_ref_glyphs_are_grey_but_the_head_branch() {
        let theme = gpui_component::Theme::default();
        let grey = theme.muted_foreground;
        for kind in [
            RefKind::LocalBranch,
            RefKind::RemoteBranch,
            RefKind::Tag,
            RefKind::Other,
        ] {
            assert_eq!(glyph_tint(Glyph::Ref(kind), false, true, &theme), grey);
        }
        assert_eq!(
            glyph_tint(Glyph::Entry(EntryKind::Tree), false, true, &theme),
            grey
        );
        assert_eq!(
            glyph_tint(Glyph::Ref(RefKind::LocalBranch), true, true, &theme),
            crate::theme::selection_fill(&theme)
        );
        assert_eq!(
            glyph_tint(Glyph::Warning, false, true, &theme),
            theme.warning
        );
        assert_eq!(
            glyph_tint(Glyph::Ref(RefKind::Tag), false, false, &theme),
            ref_tint(RefKind::Tag, &theme)
        );
    }
}
