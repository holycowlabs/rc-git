//! The commit list half of the History pane: the search area, the scope and error bars, and
//! the commit rows with their graph cells, paged as the list nears its end.

use std::borrow::Cow;
use std::ops::Range;

use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::Input;
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_component::scroll::Scrollbar;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, Selectable, Sizable};
use rc_git_core::{CommitSummary, Oid, RefKind};
use rc_git_kit::back_forward::HistoryScope;
use rc_git_kit::browser::BrowserModel;
use rc_git_kit::dates::{format_compact_date_time, format_list_date_time};
use rc_git_kit::history_refs::{BadgeKind, RefBadge, join_remotes};
use rc_git_kit::history_text::{
    ListSource, author_color_index, author_initials, history_error_label, list_placeholder,
    scope_label, search_progress, short_hash, skipped_branches_label,
};
use rc_git_kit::picker;
use rc_git_kit::ref_filter::{CommitSearchScope, listed_time};
use rc_git_kit::uncommitted_row::{self, ListRow};

use super::search::{Reveal, SearchControls};
use super::{HistoryEvent, HistoryPane, UNCOMMITTED_MENU, graph};
use crate::icons::{self, Glyph};
use crate::menus::NextPane;
use crate::style;

impl HistoryPane {
    /// The search area, the scope and error bars, and the list or its placeholder.
    pub(super) fn render_commits(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shown = !style::CompactLayout::on(cx)
            || self.search.reveal == Reveal::Shown
            || self.model.read(cx).search_filter().is_some();
        let search = shown.then(|| self.render_search(cx));
        let scope = self.render_scope_bar(cx);
        let skipped = self.render_skipped_bar(cx);
        let reveal = self.render_reveal_bar(cx);
        let error = self.render_error_bar(cx);
        let body = self.render_list_body(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(search)
            .children(scope)
            .children(skipped)
            .children(reveal)
            .children(error)
            .child(div().flex_1().min_h_0().child(body))
    }

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let scope = self.search.scope;
        let model = self.model.read(cx);
        let progress = model.search_filter().map(|_| {
            search_progress(
                model.search_results().len(),
                model.search_scanned(),
                model.is_searching(),
                model.search_error(),
            )
        });
        let muted = theme.muted_foreground;
        div()
            .debug_selector(|| "history-search".to_owned())
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && style::CompactLayout::on(cx) {
                    cx.stop_propagation();
                    this.close_search(window, cx);
                }
            }))
            .flex()
            .flex_col()
            .gap(style::ROW_GAP)
            .px(style::MARGIN)
            .py(style::BAR_PADDING)
            .border_b(style::HAIRLINE)
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(style::ROW_GAP)
                    .child(
                        div()
                            .flex_1()
                            .min_w(style::SEARCH_FIELD_MIN_WIDTH)
                            .child(Input::new(&self.search.query).small()),
                    )
                    .map(|row| {
                        if style::CompactLayout::on(cx) {
                            row.child(Self::scope_switch(scope, cx))
                        } else {
                            row.child(Self::scope_button("search-message", "Message", scope, cx))
                                .child(Self::scope_button("search-author", "Author", scope, cx))
                        }
                    })
                    .child(
                        Button::new("search-dates")
                            .small()
                            .ghost()
                            .label("Dates")
                            .selected(self.search.dates_open)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.search.toggle_dates(now(), window, cx);
                                this.emit_filter(cx);
                                cx.notify();
                            })),
                    )
                    .children(progress.map(|progress| {
                        div()
                            .flex_none()
                            .text_size(style::TEXT_CAPTION)
                            .text_color(muted)
                            .child(SharedString::from(progress))
                    })),
            )
            .when(self.search.dates_open, |area| {
                area.child(self.render_dates(cx))
            })
    }

    /// Message and Author as one segmented control: a track, equal segments, the picked one
    /// filled, as the toolbar's mode switch draws them.
    fn scope_switch(scope: CommitSearchScope, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (fill, track) = (theme.tab_active, theme.tab_bar_segmented);
        let (current, other) = (theme.foreground, theme.muted_foreground);
        let mut segments = div()
            .debug_selector(|| "search-scope".to_owned())
            .flex_none()
            .flex()
            .items_center()
            .gap(style::SEGMENT_INSET)
            .p(style::SEGMENT_INSET)
            .rounded(style::RADIUS)
            .bg(track)
            .text_size(style::TEXT_CAPTION);
        for (id, label, mine) in [
            ("search-message", "Message", CommitSearchScope::Message),
            ("search-author", "Author", CommitSearchScope::Author),
        ] {
            let picked = scope == mine;
            segments = segments.child(
                div()
                    .id(id)
                    .w(style::SCOPE_SEGMENT_WIDTH)
                    .h(style::SEGMENT_HEIGHT - style::SEGMENT_INSET * 2.)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(style::RADIUS - style::SEGMENT_INSET)
                    .when(picked, |segment| segment.bg(fill).text_color(current))
                    .when(!picked, |segment| {
                        segment
                            .text_color(other)
                            .hover(move |segment| segment.text_color(current))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.search.scope = mine;
                        this.emit_filter(cx);
                        cx.notify();
                    })),
            );
        }
        segments
    }

    fn scope_button(
        id: &'static str,
        label: &'static str,
        scope: CommitSearchScope,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mine = if label == "Author" {
            CommitSearchScope::Author
        } else {
            CommitSearchScope::Message
        };
        Button::new(id)
            .small()
            .ghost()
            .label(label)
            .selected(scope == mine)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.search.scope = mine;
                this.emit_filter(cx);
                cx.notify();
            }))
    }

    fn render_dates(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let since_valid = SearchControls::is_valid(&self.search.since, cx);
        let until_valid = SearchControls::is_valid(&self.search.until, cx);
        let danger = cx.theme().danger;
        let tip = "Filters on the commit date. While a date bound is set, the Date column \
                   shows the commit date too; otherwise it shows the author date.";
        div()
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .child(
                Checkbox::new("search-since")
                    .label("Committed since")
                    .tooltip(tip)
                    .checked(self.search.since_on)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.search.since_on = *checked;
                        this.emit_filter(cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(style::DAY_FIELD_WIDTH)
                    .rounded(style::RADIUS)
                    .when(!since_valid, |field| {
                        field.border(style::HAIRLINE).border_color(danger)
                    })
                    .child(Input::new(&self.search.since).small()),
            )
            .child(
                Checkbox::new("search-until")
                    .label("Committed until")
                    .tooltip(tip)
                    .checked(self.search.until_on)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.search.until_on = *checked;
                        this.emit_filter(cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(style::DAY_FIELD_WIDTH)
                    .rounded(style::RADIUS)
                    .when(!until_valid, |field| {
                        field.border(style::HAIRLINE).border_color(danger)
                    })
                    .child(Input::new(&self.search.until).small()),
            )
    }

    fn render_scope_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let HistoryScope::Path(path) = self.model.read(cx).history_scope().clone() else {
            return None;
        };
        let theme = cx.theme();
        Some(
            div()
                .flex()
                .items_center()
                .gap(style::ROW_GAP)
                .px(style::MARGIN)
                .py(style::ROW_GAP)
                .border_b(style::HAIRLINE)
                .border_color(theme.border)
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(style::TEXT_CAPTION)
                        .text_color(theme.foreground)
                        .child(SharedString::from(scope_label(&path))),
                )
                .child(
                    Button::new("clear-scope")
                        .small()
                        .ghost()
                        .label("\u{2715}")
                        .tooltip("Show the whole history")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.model.update(cx, BrowserModel::clear_history_scope);
                        })),
                ),
        )
    }

    fn render_skipped_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let label = skipped_branches_label(&self.model.read(cx).skipped_branches())?;
        let theme = cx.theme();
        Some(
            div()
                .px(style::MARGIN)
                .py(style::ROW_GAP)
                .border_b(style::HAIRLINE)
                .border_color(theme.border)
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(style::TEXT_CAPTION)
                .text_color(theme.warning)
                .child(SharedString::from(label)),
        )
    }

    fn render_reveal_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let notice = self.model.read(cx).history_reveal_notice()?;
        let theme = cx.theme();
        Some(
            div()
                .px(style::MARGIN)
                .py(style::ROW_GAP)
                .border_b(style::HAIRLINE)
                .border_color(theme.border)
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(style::TEXT_CAPTION)
                .text_color(theme.muted_foreground)
                .child(SharedString::from(notice)),
        )
    }

    /// The failed history page in place of the list's end. Hidden while a search shows its
    /// own results.
    fn render_error_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let model = self.model.read(cx);
        if model.search_filter().is_some() {
            return None;
        }
        let error = model.history_error()?.to_owned();
        let theme = cx.theme();
        Some(
            div()
                .flex()
                .items_center()
                .gap(style::ROW_GAP)
                .px(style::MARGIN)
                .py(style::ROW_GAP)
                .border_b(style::HAIRLINE)
                .border_color(theme.border)
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(style::TEXT_CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(history_error_label(&error))),
                )
                .child(
                    Button::new("retry-history")
                        .small()
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.model.update(cx, BrowserModel::retry_history).detach();
                        })),
                ),
        )
    }

    fn placeholder(&self, cx: &gpui::App) -> Option<&'static str> {
        let model = self.model.read(cx);
        let rows = self.displayed(cx).len();
        if model.search_filter().is_some() {
            return list_placeholder(
                rows,
                model.search_error().is_some(),
                ListSource::Search {
                    walking: model.is_searching(),
                },
            );
        }
        list_placeholder(
            rows,
            model.history_error().is_some(),
            ListSource::History {
                complete: model.history_complete(),
                scoped: *model.history_scope() != HistoryScope::All,
            },
        )
    }

    fn render_list_body(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(text) = self.placeholder(cx) {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(style::TEXT_BODY)
                .text_color(crate::theme::tertiary(cx))
                .child(text)
                .into_any_element();
        }
        let row_at = self.uncommitted_at(cx);
        let count = self.displayed(cx).len() + usize::from(row_at.is_some());
        let header = self.render_column_header(cx);
        let list = div()
            .id("commit-list")
            .key_context("CommitList")
            .track_focus(&self.list_focus)
            .size_full()
            .on_key_down(cx.listener(Self::list_key))
            .on_action(cx.listener(Self::next_pane))
            .child(
                uniform_list(
                    "commits",
                    count,
                    cx.processor(|this, range: Range<usize>, window, cx| {
                        this.built_rows.set(this.built_rows.get() + range.len());
                        let focused = this.list_focus.is_focused(window);
                        let row_at = this.uncommitted_at(cx);
                        let extra = usize::from(row_at.is_some());
                        this.page_if_near_end(range.end.saturating_sub(extra), cx);
                        let mut rows = Vec::with_capacity(range.len());
                        for index in range {
                            rows.push(match uncommitted_row::list_row(index, row_at) {
                                ListRow::Commit(commit) => {
                                    this.render_row(commit, row_at, focused, cx)
                                }
                                ListRow::Uncommitted => {
                                    this.render_uncommitted_row(row_at, focused, cx)
                                }
                            });
                        }
                        rows
                    }),
                )
                .track_scroll(&self.list_scroll)
                .size_full(),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(list)
                    .child(Scrollbar::vertical(&self.list_scroll)),
            )
            .into_any_element()
    }

    /// Tab: under View ▸ Compact Layout the keyboard moves to the sidebar tree; otherwise to the
    /// next tab stop, as the window root's Tab does.
    fn next_pane(_: &mut Self, _: &NextPane, window: &mut Window, cx: &mut Context<Self>) {
        if style::CompactLayout::on(cx) {
            cx.emit(HistoryEvent::TabOut);
        } else {
            window.focus_next(cx);
        }
    }

    /// Up and Down move the open commit through the list, as the Swift table's selection did.
    /// In the compact layout Home and End go to the first and last loaded row, Page Up and Page
    /// Down move one screen, and Return browses the open commit's files, as a double-click does.
    fn list_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let compact = style::CompactLayout::on(cx);
        let page = self.page_rows(cx);
        let delta: isize = match event.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            "home" if compact => isize::MIN,
            "end" if compact => isize::MAX,
            "pageup" if compact => -page,
            "pagedown" if compact => page,
            "enter" if compact => {
                cx.stop_propagation();
                self.browse_open_commit(cx);
                return;
            }
            _ => return,
        };
        let row_at = self.uncommitted_at(cx);
        let anchor = self.uncommitted_anchor(cx);
        let extra = usize::from(anchor.is_some());
        let displayed = self.displayed(cx);
        let current = if self.worktree_open() && anchor.is_some() {
            anchor
        } else {
            self.model
                .read(cx)
                .diff_commit()
                .and_then(|open| displayed.iter().position(|commit| commit.oid == open.oid))
                .map(|index| uncommitted_row::list_index(index, anchor))
        };
        let from = if matches!(delta, isize::MIN | isize::MAX) {
            current.or(Some(0))
        } else {
            current
        };
        let Some(next) = picker::moved(from, delta, extra + displayed.len()) else {
            return;
        };
        if current == Some(next) {
            return;
        }
        let (commit, shown_at) = match uncommitted_row::list_row(next, anchor) {
            ListRow::Commit(index) => match displayed.get(index) {
                Some(commit) => (
                    Some(commit.clone()),
                    uncommitted_row::list_index(index, row_at),
                ),
                None => return,
            },
            ListRow::Uncommitted => (None, next),
        };
        self.list_scroll
            .scroll_to_item(shown_at, gpui::ScrollStrategy::Nearest);
        cx.stop_propagation();
        match commit {
            Some(commit) => self.select_commit(commit, cx),
            None => self.open_worktree(cx),
        }
    }

    fn page_rows(&self, cx: &App) -> isize {
        let row = style::pixels(style::row_height(style::LIST_ROW_HEIGHT, cx), cx);
        let shown = self
            .list_scroll
            .0
            .borrow()
            .last_item_size
            .map(|size| size.item.height);
        let rows = shown.map_or(1., |height| (height / row).floor()).max(1.);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a screen holds far fewer rows"
        )]
        let rows = rows as isize;
        rows
    }

    /// Opens and scrolls to the loaded row of `oid`; nothing when it is not loaded yet.
    pub fn reveal_commit(&mut self, oid: Oid, cx: &mut Context<Self>) {
        let displayed = self.displayed(cx);
        let Some(index) = displayed.iter().position(|commit| commit.oid == oid) else {
            return;
        };
        let commit = displayed[index].clone();
        let row = uncommitted_row::list_index(index, self.uncommitted_at(cx));
        self.list_scroll
            .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
        self.select_commit(commit, cx);
    }

    fn row_click(&mut self, commit: &CommitSummary, event: &ClickEvent, cx: &mut Context<Self>) {
        if event.click_count() >= 2 {
            cx.emit(HistoryEvent::BrowseCommit(commit.clone()));
            return;
        }
        self.select_commit(commit.clone(), cx);
    }

    /// The Uncommitted Changes row: a ring in `HEAD`'s lane and the label, its other columns
    /// empty. A click opens the working tree's files in the detail. `at`: its list index.
    /// `focused`: whether the list has
    /// focus, so a selected row draws the selection fill.
    fn render_uncommitted_row(
        &self,
        at: Option<usize>,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weak = cx.entity().downgrade();
        let model = self.model.read(cx);
        let graph_row = at
            .zip(model.graph())
            .and_then(|(at, graph)| uncommitted_row::own_graph_row(graph, at));
        let width = graph::width(model.graph_max_lane_count());
        let selected = self.worktree_open();
        let lit = selected && focused && style::CompactLayout::on(cx);
        let types = self.uncommitted_types(cx);
        let theme = cx.theme();
        let title = if lit { gpui::white() } else { theme.foreground };
        let label = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(style::COMPACT_BADGE_TITLE_GAP)
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .text_size(style::TEXT_CAPTION)
                    .text_color(title)
                    .child(uncommitted_row::TITLE),
            )
            .children(
                types
                    .chips
                    .into_iter()
                    .map(|(kind, files)| type_chip(format!("{kind} {files}"), lit, theme)),
            )
            .when(types.more > 0, |label| {
                label.child(type_chip(format!("+{} more", types.more), lit, theme))
            });
        div()
            .id("uncommitted-row")
            .flex()
            .items_center()
            .gap(style::column_gap(cx))
            .w_full()
            .h(style::row_height(style::LIST_ROW_HEIGHT, cx))
            .pr(style::MARGIN)
            .overflow_hidden()
            .whitespace_nowrap()
            .map(|row| {
                crate::theme::row_fill(row, selected, lit, style::CompactLayout::on(cx), theme)
            })
            .map(|row| match graph_row {
                Some(graph_row) => row.child(graph::hollow_cell(graph_row, width)),
                None => row.pl(style::MARGIN),
            })
            .child(label)
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.list_focus, cx);
                this.open_worktree(cx);
            }))
            .context_menu(move |mut menu, _, _| {
                for (action, title) in UNCOMMITTED_MENU {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
                        weak.update(cx, |_, cx| cx.emit(HistoryEvent::Uncommitted(action)))
                            .ok();
                    }));
                }
                menu
            })
            .into_any_element()
    }

    /// Commit `index`'s row; `row_at` is where the Uncommitted Changes row shows, whose line it
    /// may carry, and `focused` says the list has focus, so a selected row draws the selection
    /// fill.
    fn render_row(
        &self,
        index: usize,
        row_at: Option<usize>,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(commit) = self.displayed(cx).get(index).cloned() else {
            return div().into_any_element();
        };
        let columns = self.columns.current();
        let model = self.model.read(cx);
        let selected = model.diff_commit().map(|open| open.oid) == Some(commit.oid);
        let graph_row = model
            .graph()
            .and_then(|graph| uncommitted_row::commit_graph_row(graph, index, row_at));
        let graphed = !model.graph_rows().is_empty();
        let lanes = model.graph_max_lane_count();
        let time = listed_time(&commit, model.search_filter());
        let compact = style::CompactLayout::on(cx);
        let date = if compact {
            format_compact_date_time(time, (self.offset_at)(time))
        } else {
            format_list_date_time(time, (self.offset_at)(time))
        };
        let hash = div()
            .debug_selector(|| "hash-column".to_owned())
            .w(style::hash_column_width(cx))
            .flex_none()
            .map(|hash| {
                if compact {
                    hash.font_features(style::tabular_figures())
                } else {
                    hash.font_family(style::MONOSPACE_FONT)
                }
            })
            .child(SharedString::from(short_hash(&commit.oid)));
        let author = author_cell(&commit.author_name, columns.author, compact, cx);
        let lit = compact && selected && focused;
        let theme = cx.theme();
        let badges = model.row_badges(commit.oid);
        let subject = subject_cell(badges, &commit.title, compact, lit, theme);
        let width = graph::width(lanes);
        let weak = cx.entity().downgrade();
        let menu_commit = commit.clone();
        let click_commit = commit.clone();
        div()
            .id(("commit", index))
            .flex()
            .items_center()
            .gap(style::column_gap(cx))
            .w_full()
            .h(style::row_height(style::LIST_ROW_HEIGHT, cx))
            .pr(style::MARGIN)
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(style::TEXT_CAPTION)
            .text_color(theme.muted_foreground)
            .map(|row| {
                crate::theme::row_fill(row, selected, lit, style::CompactLayout::on(cx), theme)
            })
            .when(graphed, |row| match graph_row {
                Some(graph_row) => row.child(graph::cell(graph_row, width)),
                None => row.child(graph::empty(width)),
            })
            .when(!graphed, |row| row.pl(style::MARGIN))
            .map(|row| {
                if compact {
                    row.child(subject).child(author).child(hash)
                } else {
                    row.child(hash).child(subject).child(author)
                }
            })
            .child(
                div()
                    .w(style::points(columns.date))
                    .flex_none()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(SharedString::from(date)),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.list_focus, cx);
                this.row_click(&click_commit, event, cx);
            }))
            .context_menu(move |menu, _, _| {
                let browse = (weak.clone(), menu_commit.clone());
                let copy = menu_commit.clone();
                menu.item(PopupMenuItem::new("Browse Files at This Commit").on_click(
                    move |_, _, cx| {
                        let (weak, commit) = &browse;
                        weak.update(cx, |_, cx| {
                            cx.emit(HistoryEvent::BrowseCommit(commit.clone()));
                        })
                        .ok();
                    },
                ))
                .item(
                    PopupMenuItem::new("Copy Commit Hash")
                        .on_click(move |_, _, cx| Self::copy_hash(&copy, cx)),
                )
            })
            .into_any_element()
    }
}

/// Seconds since the Unix epoch now; the date filter's fields start from it.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0))
}

/// A badge on a selected, focused row: white text on a faint white fill.
fn lit_badge<B: Styled>(badge: B) -> B {
    badge
        .bg(gpui::white().opacity(crate::theme::SELECTED_BADGE_FILL))
        .text_color(gpui::white())
}

fn type_chip(text: String, lit: bool, theme: &gpui_component::Theme) -> gpui::Div {
    div()
        .debug_selector(|| "type-chip".to_owned())
        .flex_none()
        .flex()
        .items_center()
        .h(style::COMPACT_BADGE_HEIGHT)
        .px(style::COMPACT_BADGE_INSET)
        .rounded(style::COMPACT_BADGE_RADIUS)
        .text_size(style::TEXT_COMPACT_BADGE)
        .map(|chip| {
            if lit {
                lit_badge(chip)
            } else {
                chip.bg(theme.muted).text_color(theme.muted_foreground)
            }
        })
        .child(SharedString::from(text))
}

fn ref_badge(
    index: usize,
    badge: &RefBadge,
    compact: bool,
    lit: bool,
    theme: &gpui_component::Theme,
) -> impl IntoElement + use<> {
    let color = match badge.kind {
        BadgeKind::Head => theme.blue,
        BadgeKind::Local => theme.green,
        BadgeKind::Remote => theme.magenta,
        BadgeKind::Tag => theme.yellow,
    };
    let on_remote = badge.on_remote();
    let names = badge.full_names().map(SharedString::from);
    div()
        .id(("ref-badge", index))
        .debug_selector(|| "ref-badge".to_owned())
        .when_some(names, |badge, names| {
            badge.tooltip(move |window, cx| Tooltip::new(names.clone()).build(window, cx))
        })
        .flex_none()
        .map(|badge| {
            if compact {
                badge
                    .flex()
                    .items_center()
                    .h(style::COMPACT_BADGE_HEIGHT)
                    .px(style::COMPACT_BADGE_INSET)
                    .rounded(style::COMPACT_BADGE_RADIUS)
                    .text_size(style::TEXT_COMPACT_BADGE)
            } else {
                badge
                    .px(style::SEGMENT_INSET * 2.)
                    .rounded(style::BADGE_RADIUS)
            }
        })
        .map(|badge| {
            if lit {
                lit_badge(badge)
            } else {
                let (fill, text) = crate::theme::badge_colors(color, compact, theme);
                badge.bg(fill).text_color(text)
            }
        })
        .child(SharedString::from(badge.label.clone()))
        .when(on_remote, |badge| {
            badge.gap(style::COMPACT_BADGE_GAP).child(
                div()
                    .debug_selector(|| "ref-badge-cloud".to_owned())
                    .flex_none()
                    .child(
                        Icon::new(icons::icon(Glyph::Ref(RefKind::RemoteBranch)))
                            .size(style::TEXT_COMPACT_BADGE),
                    ),
            )
        })
}

fn author_cell(name: &str, width: f64, compact: bool, cx: &gpui::App) -> impl IntoElement + use<> {
    div()
        .w(style::points(width))
        .flex_none()
        .flex()
        .items_center()
        .gap(style::ROW_GAP)
        .overflow_hidden()
        .when(compact, |cell| cell.child(initials_square(name, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(name.to_owned())),
        )
}

pub(super) fn initials_square(name: &str, cx: &gpui::App) -> impl IntoElement + use<> {
    let color = graph::lane_color(author_color_index(name), cx);
    div()
        .debug_selector(|| "initials".to_owned())
        .flex_none()
        .size(style::INITIALS_SIZE)
        .flex()
        .items_center()
        .justify_center()
        .rounded(style::COMPACT_BADGE_RADIUS)
        .bg(color)
        .text_size(style::TEXT_INITIALS)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(cx.theme().background)
        .child(SharedString::from(author_initials(name)))
}

fn subject_cell(
    badges: &[RefBadge],
    title: &str,
    compact: bool,
    lit: bool,
    theme: &gpui_component::Theme,
) -> impl IntoElement + use<> {
    let badged = compact && !badges.is_empty();
    let badges = if compact {
        Cow::Owned(join_remotes(badges))
    } else {
        Cow::Borrowed(badges)
    };
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(if compact {
            style::COMPACT_BADGE_GAP
        } else {
            style::SEGMENT_INSET * 2.
        })
        .children(
            badges
                .iter()
                .enumerate()
                .map(|(index, badge)| ref_badge(index, badge, compact, lit, theme)),
        )
        .child(
            div()
                .when(badged, |title| {
                    title.pl(style::COMPACT_BADGE_TITLE_GAP - style::COMPACT_BADGE_GAP)
                })
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .debug_selector(|| "commit-title".to_owned())
                .when(!compact, |title| title.text_size(style::TEXT_BODY))
                .text_color(if lit { gpui::white() } else { theme.foreground })
                .child(SharedString::from(title.to_owned())),
        )
}
