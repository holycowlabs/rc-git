//! The sidebar's Background Tasks section, under Pull Requests: each running task with what it
//! is doing, how long it has run and a stop control, then the ended ones folded into
//! "N finished", "N stopped" and "N failed", which a click unfolds. Hidden while the window has
//! nothing to show. The board is [`rc_git_kit::background_tasks`]; this view only places it,
//! and ticks once a second while a task runs so the times move.

use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, Context, Div, Entity, EventEmitter, FontWeight, Global, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Icon, Sizable, Theme, h_flex, v_flex};
use rc_git_kit::background_tasks::{
    BackgroundTask, BackgroundTasks, SECTION_HEADING, STOP_TOOLTIP, TaskId, elapsed_label,
    failed_label, finished_label, stopped_label,
};
use rc_git_kit::pull_requests::checks::CheckState;

use crate::icons::{Glyph, icon};
use crate::pull_requests::check_icon;
use crate::style;

/// How often the times of running tasks redraw.
const TICK: Duration = Duration::from_secs(1);

/// The caption under a task that was stopped.
const STOPPED_CAPTION: &str = "Stopped";

/// The ended tasks' counts, as the fold shows them.
#[derive(Debug, Clone, Copy)]
struct Counts {
    finished: usize,
    stopped: usize,
    failed: usize,
}

/// The app's one board, as a global.
struct TasksGlobal(Entity<BackgroundTasks>);

impl Global for TasksGlobal {}

/// The app's board, made on first use.
pub fn board(cx: &mut App) -> Entity<BackgroundTasks> {
    if let Some(global) = cx.try_global::<TasksGlobal>() {
        return global.0.clone();
    }
    let board = cx.new(|_| BackgroundTasks::new());
    cx.set_global(TasksGlobal(board.clone()));
    board
}

/// What the section asks of its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskSectionEvent {
    /// Stop task `id`.
    Stop(TaskId),
}

/// The section of one window.
pub struct TaskSection {
    board: Entity<BackgroundTasks>,
    window: u64,
    show_ended: bool,
    ticking: bool,
}

impl EventEmitter<TaskSectionEvent> for TaskSection {}

impl TaskSection {
    /// The section showing window `window`'s tasks and the app's.
    pub fn new(board: Entity<BackgroundTasks>, window: u64, cx: &mut Context<Self>) -> Self {
        cx.observe(&board, |_, _, cx| cx.notify()).detach();
        Self {
            board,
            window,
            show_ended: false,
            ticking: false,
        }
    }

    /// The running tasks, oldest first, and the ended ones, newest first, for tests.
    #[cfg(test)]
    pub(crate) fn shown(&self, cx: &App) -> (Vec<BackgroundTask>, Vec<BackgroundTask>) {
        let board = self.board.read(cx);
        let view = board.view(self.window);
        let active = view.active.iter().map(|task| (*task).clone()).collect();
        let ended = view.ended.iter().map(|task| (*task).clone()).collect();
        (active, ended)
    }

    fn has_active(&self, cx: &App) -> bool {
        self.board.read(cx).has_active(self.window)
    }

    /// Redraws once a second while a task runs, and stops when none does or the section is
    /// gone.
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticking || !self.has_active(cx) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let again = this.update(cx, |this, cx| {
                    cx.notify();
                    let again = this.has_active(cx);
                    if !again {
                        this.ticking = false;
                    }
                    again
                });
                let Ok(true) = again else {
                    break;
                };
            }
        })
        .detach();
    }

    fn header(cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        div()
            .px(style::MARGIN)
            .pt(style::BAR_PADDING)
            .pb(px(4.))
            .border_t(style::HAIRLINE)
            .border_color(theme.border)
            .text_size(style::TEXT_CAPTION)
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .child(SECTION_HEADING)
    }

    fn active_row(
        task: &BackgroundTask,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let id = task.id;
        let title = match &task.detail {
            Some(detail) => format!("{} · {detail}", task.title),
            None => task.title.clone(),
        };
        h_flex()
            .id(SharedString::from(format!("task-{id:?}")))
            .w_full()
            .gap(style::ROW_GAP)
            .px(style::MARGIN)
            .h(style::row_height(style::SIDEBAR_ROW_HEIGHT, cx))
            .child(
                Icon::new(icon(Glyph::Task))
                    .size(style::ICON_SIZE)
                    .text_color(theme.muted_foreground),
            )
            .child(
                line(title, style::TEXT_BODY, theme.foreground)
                    .flex_1()
                    .min_w_0(),
            )
            .child(elapsed_cell(task, now, theme))
            .when(task.can_stop(), |row| {
                row.child(
                    Button::new(SharedString::from(format!("task-stop-{id:?}")))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(icon(Glyph::StopTask)))
                        .tooltip(STOP_TOOLTIP)
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(TaskSectionEvent::Stop(id))),
                        ),
                )
            })
    }

    fn ended_row(
        task: &BackgroundTask,
        now: Instant,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (state, caption) = match task.failure() {
            Some(failure) => (CheckState::Failing, Some(failure.to_owned())),
            None if task.was_stopped() => (CheckState::Neutral, Some(STOPPED_CAPTION.to_owned())),
            None => (CheckState::Passing, None),
        };
        h_flex()
            .w_full()
            .items_start()
            .gap(style::ROW_GAP)
            .px(style::MARGIN)
            .py(px(3.))
            .child(check_icon(state, theme))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(line(task.title.clone(), style::TEXT_BODY, theme.foreground))
                    .when_some(caption, |column, caption| {
                        column.child(line(caption, style::TEXT_CAPTION, theme.muted_foreground))
                    }),
            )
            .child(elapsed_cell(task, now, theme))
    }

    fn fold_row(&self, counts: Counts, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let glyph = if self.show_ended {
            Glyph::Expanded
        } else {
            Glyph::Collapsed
        };
        h_flex()
            .id("tasks-ended")
            .w_full()
            .gap(style::ROW_GAP)
            .px(style::MARGIN)
            .h(style::row_height(style::SIDEBAR_ROW_HEIGHT, cx))
            .map(|row| crate::theme::row_cursor(row, style::CompactLayout::on(cx)))
            .map(|row| crate::theme::row_hover(row, style::CompactLayout::on(cx), theme.list_hover))
            .text_size(style::TEXT_BODY)
            .child(
                Icon::new(icon(glyph))
                    .size(style::ICON_SIZE)
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .flex_1()
                    .text_color(theme.foreground)
                    .when_some(finished_label(counts.finished), |cell, label| {
                        cell.child(SharedString::from(label))
                    }),
            )
            .when_some(stopped_label(counts.stopped), |row, label| {
                row.child(caption(label, theme.muted_foreground))
            })
            .when_some(failed_label(counts.failed), |row, label| {
                row.child(caption(label, theme.red))
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_ended = !this.show_ended;
                cx.notify();
            }))
    }
}

impl Render for TaskSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_ticking(cx);
        let now = Instant::now();
        let view = self.board.read(cx).view(self.window);
        if view.is_empty() {
            return div().into_any_element();
        }
        let active: Vec<BackgroundTask> = view.active.iter().map(|task| (*task).clone()).collect();
        let ended: Vec<BackgroundTask> = if self.show_ended {
            view.ended.iter().map(|task| (*task).clone()).collect()
        } else {
            Vec::new()
        };
        let any_ended = !view.ended.is_empty();
        let counts = Counts {
            finished: view.finished,
            stopped: view.stopped,
            failed: view.failed,
        };
        let mut column = v_flex().pb(style::BAR_PADDING).child(Self::header(cx));
        for task in &active {
            column = column.child(Self::active_row(task, now, cx));
        }
        if any_ended {
            column = column.child(self.fold_row(counts, cx));
        }
        if self.show_ended {
            let mut rows = v_flex()
                .id("tasks-ended-rows")
                .max_h(style::PULL_REQUESTS_SECTION_MAX_HEIGHT)
                .overflow_y_scroll();
            for task in &ended {
                rows = rows.child(Self::ended_row(task, now, cx));
            }
            column = column.child(rows);
        }
        column.into_any_element()
    }
}

/// One line of text that ends in an ellipsis when the row is too narrow.
fn line(text: String, size: gpui::Rems, color: Hsla) -> Div {
    div()
        .text_size(size)
        .text_color(color)
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .child(SharedString::from(text))
}

/// A caption at the row's end.
fn caption(text: String, color: Hsla) -> Div {
    div()
        .flex_none()
        .text_size(style::TEXT_CAPTION)
        .text_color(color)
        .child(SharedString::from(text))
}

/// How long `task` ran, or has run by `now`.
fn elapsed_cell(task: &BackgroundTask, now: Instant, theme: &Theme) -> Div {
    caption(elapsed_label(task.elapsed(now)), theme.muted_foreground)
}
