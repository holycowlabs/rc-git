//! The change list's rows: a disclosure on folders, a tick box, the status letter in its
//! color and the name. A press selects (⌘ toggles, ⇧ extends), a double press opens or
//! closes a folder, a press on the tick box ticks or unticks everything beneath the row, and
//! the context menu discards. With the keyboard in the list the arrows move and fold as in a
//! Finder outline (⇧ extends), Space ticks or unticks the selection and Delete discards it.

use std::ops::Range;

use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Styled, div, prelude::FluentBuilder, uniform_list,
};
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_component::scroll::Scrollbar;
use gpui_component::{ActiveTheme, Icon};
use rc_git_core::StatusEntry;
use rc_git_kit::change_tree::{ChangeNode, ChangeStep, change_step, discard_paths};
use rc_git_kit::changes_view::tick_target;
use rc_git_kit::diff_text::worktree_letter;
use rc_git_kit::ref_filter::OutlineKey;

use crate::changes::list::ChangeListView;
use crate::changes::{ChangesRequest, placeholder, tick_box};
use crate::cut_text::cut_path;
use crate::icons::{Glyph, icon};
use crate::status::{status_mark, worktree_color};
use crate::style;

/// The node of `key` in `nodes`, children included.
fn find<'a>(
    nodes: &'a [ChangeNode<StatusEntry>],
    key: &str,
) -> Option<&'a ChangeNode<StatusEntry>> {
    let mut stack: Vec<&ChangeNode<StatusEntry>> = nodes.iter().collect();
    while let Some(node) = stack.pop() {
        if node.key() == key {
            return Some(node);
        }
        stack.extend(node.children.iter());
    }
    None
}

impl ChangeListView {
    /// The files a press on row `index`'s tick box acts on, and which way.
    pub(crate) fn toggle_tick(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let tick = self.model.read(cx).row_tick(&row.node);
        if !tick.is_enabled {
            return;
        }
        let Some(node) = find(&self.nodes, &row.key) else {
            return;
        };
        let paths = node.file_paths();
        let ticked = tick_target(tick);
        self.model
            .update(cx, |model, cx| model.set_ticked(&paths, ticked, cx));
    }

    /// Opens or closes the folder at row `index`.
    pub(super) fn toggle_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        if !row.node.is_folder() {
            return;
        }
        let key = row.key.clone();
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        self.relayout();
        cx.notify();
    }

    /// Selects as a press at row `index` does, and shows a pressed file's diff.
    pub(crate) fn press(&mut self, index: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        if event.click_count == 2 {
            self.toggle_folder(index, cx);
            return;
        }
        if event.modifiers.platform {
            let key = row.key.clone();
            self.cursor = Some(key.clone());
            if !self.selected.remove(&key) {
                self.selected.insert(key);
            }
            self.show_diff(index, cx);
        } else {
            self.select_to(index, event.modifiers.shift, cx);
        }
    }

    fn select_to(&mut self, index: usize, extend: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        self.cursor = Some(row.key.clone());
        if let Some(anchor) = self.row_of(self.anchor.as_deref()).filter(|_| extend) {
            let (start, end) = (anchor.min(index), anchor.max(index));
            self.selected = self.rows[start..=end]
                .iter()
                .map(|row| row.key.clone())
                .collect();
        } else {
            self.selected = std::iter::once(row.key.clone()).collect();
            self.anchor = Some(row.key.clone());
        }
        self.show_diff(index, cx);
    }

    #[cfg(feature = "render")]
    pub(crate) fn select_first_file(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.rows.iter().position(|row| row.node.entry.is_some()) {
            self.select_to(index, false, cx);
        }
    }

    fn row_of(&self, key: Option<&str>) -> Option<usize> {
        let key = key?;
        self.rows.iter().position(|row| row.key == key)
    }

    fn show_diff(&mut self, index: usize, cx: &mut Context<Self>) {
        let entry = self.rows.get(index).and_then(|row| row.node.entry.clone());
        cx.notify();
        if let Some(entry) = entry {
            self.model
                .update(cx, |model, cx| model.select(entry, cx))
                .detach();
        }
    }

    /// The focused list's keys. A chord with ⌘, ⌃ or ⌥ belongs to a menu, so it passes through.
    /// A row's open context menu passes its unhandled keys up here; they are not for the selection.
    fn list_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        if !self.focus.is_focused(window) {
            return;
        }
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        let key = match event.keystroke.key.as_str() {
            "up" => OutlineKey::Up,
            "down" => OutlineKey::Down,
            "left" => OutlineKey::Left,
            "right" => OutlineKey::Right,
            "space" => {
                cx.stop_propagation();
                self.toggle_selected(cx);
                return;
            }
            "backspace" | "delete" => {
                cx.stop_propagation();
                self.discard(None, cx);
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        let at = self.row_of(self.cursor.as_deref());
        let step = change_step(self.rows.len(), at, key, |index| {
            let row = &self.rows[index];
            (row.depth, row.node.is_folder().then_some(row.expanded))
        });
        match step {
            Some(ChangeStep::Move(index)) => {
                self.scroll
                    .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
                self.select_to(index, modifiers.shift, cx);
            }
            Some(ChangeStep::Toggle(index)) => self.toggle_folder(index, cx),
            None => {}
        }
    }

    fn selected_nodes(&self) -> Vec<&ChangeNode<StatusEntry>> {
        let mut selected = Vec::new();
        let mut stack: Vec<&ChangeNode<StatusEntry>> = self.nodes.iter().collect();
        while let Some(node) = stack.pop() {
            if self.selected.contains(&node.key()) {
                selected.push(node);
            }
            stack.extend(node.children.iter());
        }
        selected
    }

    fn toggle_selected(&mut self, cx: &mut Context<Self>) {
        let nodes = self.selected_nodes();
        let model = self.model.read(cx);
        let ticks: Vec<_> = nodes
            .iter()
            .map(|node| model.row_tick(node))
            .filter(|tick| tick.is_enabled)
            .collect();
        if ticks.is_empty() {
            return;
        }
        let ticked = ticks.into_iter().any(tick_target);
        let paths = discard_paths(&nodes, None);
        self.model
            .update(cx, |model, cx| model.set_ticked(&paths, ticked, cx));
    }

    pub(crate) fn tick_all(&mut self, ticked: bool, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            let paths = model.listed_paths();
            model.set_ticked(&paths, ticked, cx);
        });
    }

    /// Discards what the rows cover: the clicked row alone when it is outside the selection,
    /// else the whole selection.
    fn discard(&mut self, clicked: Option<&str>, cx: &mut Context<Self>) {
        let clicked = clicked.and_then(|key| find(&self.nodes, key));
        let paths = discard_paths(&self.selected_nodes(), clicked);
        if paths.is_empty() {
            return;
        }
        Self::request(ChangesRequest::Discard(paths), cx);
    }

    fn render_disclosure(
        index: usize,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let glyph = if expanded {
            Glyph::Expanded
        } else {
            Glyph::Collapsed
        };
        div()
            .id(("disclosure", index))
            .child(Icon::new(icon(glyph)).size(style::ICON_SIZE))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_folder(index, cx);
                }),
            )
    }

    fn render_row(&self, index: usize, focused: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(row) = self.rows.get(index) else {
            return div().into_any_element();
        };
        let compact = style::CompactLayout::on(cx);
        let folder = row.node.is_folder();
        let disclosure = folder.then(|| Self::render_disclosure(index, row.expanded, cx));
        let theme = cx.theme();
        let tick = self.model.read(cx).row_tick(&row.node);
        let selected = self.selected.contains(&row.key);
        let lit = compact && selected && focused;
        let depth = f32::from(u16::try_from(row.depth).unwrap_or(u16::MAX));
        let indent = style::MARGIN + style::FOLDER_INDENT * depth;
        let letter = row.node.entry.as_ref().map(|entry| {
            let cell = div()
                .w(style::ICON_SIZE)
                .flex_none()
                .flex()
                .justify_center()
                .text_size(style::TEXT_STATUS_MARK)
                .font_weight(FontWeight::SEMIBOLD);
            let letter = worktree_letter(entry.status).unwrap_or(" ");
            status_mark(cell, letter, worktree_color(entry.status, cx), cx)
        });
        let name_color = if folder {
            theme.muted_foreground
        } else {
            theme.foreground
        };
        let key = row.key.clone();
        div()
            .id(("change", index))
            .w_full()
            .h(style::row_height(style::CHANGE_ROW_HEIGHT, cx))
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .pl(indent)
            .pr(style::ROW_GAP)
            .rounded(style::RADIUS)
            .text_size(style::changes_text(cx))
            .map(|row| crate::theme::row_fill(row, selected, lit, compact, theme))
            .children(disclosure)
            .child(
                div()
                    .id(("tick", index))
                    .child(tick_box(tick.state, tick.is_enabled, lit, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_tick(index, cx);
                        }),
                    ),
            )
            .children(letter)
            .child(
                cut_path(&row.node.name)
                    .flex_1()
                    .when(!lit, |name| name.text_color(name_color)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| {
                    window.focus(&this.focus, cx);
                    this.press(index, event, cx);
                }),
            )
            .context_menu({
                let weak = cx.entity().downgrade();
                move |menu, _, _| {
                    let weak = weak.clone();
                    let key = key.clone();
                    menu.item(PopupMenuItem::new("Discard Changes\u{2026}").on_click(
                        move |_, _, cx| {
                            weak.update(cx, |this, cx| this.discard(Some(&key), cx))
                                .ok();
                        },
                    ))
                }
            })
            .into_any_element()
    }

    /// The list, with the notice's line over it when there is one.
    pub(super) fn render_files(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let notice = self.notice.placeholder.clone();
        let theme = cx.theme();
        div()
            .id("change-list")
            .debug_selector(|| "change-list".to_owned())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::list_key))
            .relative()
            .flex_1()
            .min_h(style::CHANGES_FILES_FLOOR)
            .rounded(style::RADIUS)
            .border(style::HAIRLINE)
            .border_color(theme.border)
            .child(
                uniform_list(
                    "change-rows",
                    self.rows.len(),
                    cx.processor(|this, range: Range<usize>, window, cx| {
                        let focused = this.focus.is_focused(window);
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
            .child(Scrollbar::vertical(&self.scroll))
            .when_some(notice, |list, notice| {
                list.child(div().absolute().inset_0().child(placeholder(notice, cx)))
            })
    }
}
