//! What a window puts on the Background Tasks board: one task per sync workflow, followed
//! through its steps, and one per guarded action. A stop from the sidebar reaches the model
//! that runs the task: a sync is cancelled through its model, the rebuild through the shell.
//! Closing the window takes its tasks off the board.

use gpui::{AppContext, Context, Entity, Window};
use rc_git_kit::background_tasks::{
    BackgroundTasks, TaskId, TaskKind, TaskOutcome, TaskOwner, sync_signal,
};
use rc_git_kit::sync::SyncState;

use crate::sidebar::tasks::{self, TaskSection, TaskSectionEvent};
use crate::window::RepoWindow;

/// The window's place on the board.
pub(super) struct WindowTasks {
    board: Entity<BackgroundTasks>,
    owner: TaskOwner,
}

impl RepoWindow {
    /// The window's board entry and its sidebar section; a stop from the section lands in
    /// [`RepoWindow::stop_task`].
    pub(super) fn task_parts(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (WindowTasks, Entity<TaskSection>) {
        let board = tasks::board(cx);
        let key = cx.entity_id().as_u64();
        let owner = TaskOwner::Window(key);
        let section = cx.new(|cx| TaskSection::new(board.clone(), key, cx));
        cx.subscribe_in(
            &section,
            window,
            |this, _, event: &TaskSectionEvent, _, cx| match event {
                TaskSectionEvent::Stop(id) => this.stop_task(*id, cx),
            },
        )
        .detach();
        let released = board.clone();
        cx.on_release(move |_, cx| {
            released.update(cx, |board, cx| {
                board.remove_owner(owner);
                cx.notify();
            });
        })
        .detach();
        (WindowTasks { board, owner }, section)
    }

    /// Changes the board and redraws every section over it.
    fn update_board<R>(
        &self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut BackgroundTasks) -> R,
    ) -> R {
        self.tasks.board.update(cx, |board, cx| {
            cx.notify();
            change(board)
        })
    }

    /// Puts a task of this window on the board.
    pub(super) fn start_task(&self, kind: TaskKind, title: &str, cx: &mut Context<Self>) -> TaskId {
        let owner = self.tasks.owner;
        let now = std::time::Instant::now();
        self.update_board(cx, |board| board.start(owner, kind, title, now))
    }

    /// Ends a task of this window.
    pub(super) fn end_task(&self, id: TaskId, outcome: TaskOutcome, cx: &mut Context<Self>) {
        let now = std::time::Instant::now();
        self.update_board(cx, |board| board.end(id, outcome, now));
    }

    /// Follows the sync workflow on the board, as kit maps its state, titled by the workflow
    /// the model runs.
    pub(super) fn track_sync(&mut self, state: &SyncState, cx: &mut Context<Self>) {
        let Some(sync) = &self.sync else {
            return;
        };
        let signal = sync_signal(state, sync.read(cx).workflow());
        let owner = self.tasks.owner;
        let now = std::time::Instant::now();
        self.tasks.board.update(cx, |board, cx| {
            if board.follow(owner, TaskKind::Sync, signal, now) {
                cx.notify();
            }
        });
    }

    /// Stops task `id` through the model that runs it, while it can still stop: a click drawn
    /// before the task moved past its stoppable step does nothing. A guarded action cannot be
    /// stopped, and offers no control to.
    fn stop_task(&mut self, id: TaskId, cx: &mut Context<Self>) {
        let Some(task) = self.tasks.board.read(cx).get(id) else {
            return;
        };
        if !task.can_stop() {
            return;
        }
        match task.kind {
            TaskKind::Sync => self.cancel_sync(cx),
            TaskKind::Rebuild => {
                let Some(shell) = cx.try_global::<crate::app::ShellGlobal>() else {
                    return;
                };
                let shell = shell.0.clone();
                shell.read(cx).cancel_update(cx);
                self.update_board(cx, |board| board.stopping(id));
            }
            TaskKind::Guarded => {}
        }
    }
}
