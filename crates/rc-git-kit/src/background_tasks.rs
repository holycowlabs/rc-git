//! The sidebar's Background Tasks list: every sync workflow, guarded action and app rebuild a
//! window started, while it runs and after it ends. A running task shows its title, what it is
//! doing now, how long it has run, and a stop control when its work can still be stopped; ended
//! tasks fold into "N finished", "N stopped" and "N failed".
//!
//! The board renders nothing and reads no clock: the app hands it `Instant`s, so a test fixes
//! the time. One board serves the whole app. A task belongs to one window, or to the app (the
//! rebuild), which every window shows.

use std::time::{Duration, Instant};

use crate::guard_copy::running_verb;
use crate::sync::{SyncState, Workflow};
use crate::update_copy::{
    CANCELLED, REBUILD_AND_RELAUNCH, UpdateState, UpdateStep, is_cancellable,
};

/// Ended tasks the board keeps across every owner, oldest dropped first: the list is a recent
/// history, not a log.
pub const MAX_ENDED: usize = 50;

/// The section's heading.
pub const SECTION_HEADING: &str = "Background tasks";
/// The title of a Fetch task.
pub const FETCH_TITLE: &str = "Fetch";
/// The title of a Pull task.
pub const PULL_TITLE: &str = "Pull";
/// The title of a Push task.
pub const PUSH_TITLE: &str = "Push";
/// The title of a Sync task.
pub const SYNC_TITLE: &str = "Sync";
/// The title of a Back to Default task.
pub const BACK_TO_DEFAULT_TITLE: &str = "Back to Default";
/// The title of the app rebuild's task.
pub const REBUILD_TITLE: &str = REBUILD_AND_RELAUNCH;
/// The stop control's tooltip.
pub const STOP_TOOLTIP: &str = "Stop";
/// What a task says once it has been asked to stop.
pub const STOPPING_DETAIL: &str = "Stopping…";

/// One task on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskId(u64);

/// Whose list a task shows in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskOwner {
    /// Every window: work that is not one repository's.
    App,
    /// One window, by the key the app gives it.
    Window(u64),
}

/// What started a task, so a stop reaches the right model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskKind {
    /// A Fetch, Pull, Push, Sync or Back to Default workflow.
    Sync,
    /// A guarded action: commit, stash, discard, a ref change.
    Guarded,
    /// The app rebuild.
    Rebuild,
}

/// How an ended task ended.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TaskOutcome {
    /// It did what it was asked.
    Finished,
    /// It was asked to stop, and did.
    Stopped,
    /// It did not; the message says why.
    Failed(String),
}

/// Where a task stands.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TaskPhase {
    /// Working.
    Running,
    /// Asked to stop and unwinding.
    Stopping,
    /// Done, at `at`.
    Ended {
        /// When it ended.
        at: Instant,
        /// How.
        outcome: TaskOutcome,
    },
}

/// One task as the board holds it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BackgroundTask {
    /// Its id.
    pub id: TaskId,
    /// Whose list it shows in.
    pub owner: TaskOwner,
    /// What started it.
    pub kind: TaskKind,
    /// What it is: "Push", "Commit".
    pub title: String,
    /// What it is doing now, `None` when the title says enough.
    pub detail: Option<String>,
    /// When it started.
    pub started: Instant,
    /// Where it stands.
    pub phase: TaskPhase,
    /// Whether its work can still be stopped.
    pub stoppable: bool,
}

impl BackgroundTask {
    /// Whether it is running or stopping.
    #[must_use]
    pub fn is_active(&self) -> bool {
        match self.phase {
            TaskPhase::Running | TaskPhase::Stopping => true,
            TaskPhase::Ended { .. } => false,
        }
    }

    /// Whether it ended because it was asked to stop.
    #[must_use]
    pub fn was_stopped(&self) -> bool {
        match self.phase {
            TaskPhase::Ended {
                outcome: TaskOutcome::Stopped,
                ..
            } => true,
            TaskPhase::Ended { .. } | TaskPhase::Running | TaskPhase::Stopping => false,
        }
    }

    /// Whether the stop control shows: running, and its work can still be stopped.
    #[must_use]
    pub fn can_stop(&self) -> bool {
        self.stoppable && self.phase == TaskPhase::Running
    }

    /// How long it ran, or has run by `now`.
    #[must_use]
    pub fn elapsed(&self, now: Instant) -> Duration {
        let end = match &self.phase {
            TaskPhase::Ended { at, .. } => *at,
            TaskPhase::Running | TaskPhase::Stopping => now,
        };
        end.saturating_duration_since(self.started)
    }

    /// The failure message of a task that failed.
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
        match &self.phase {
            TaskPhase::Ended {
                outcome: TaskOutcome::Failed(message),
                ..
            } => Some(message),
            TaskPhase::Ended {
                outcome: TaskOutcome::Finished | TaskOutcome::Stopped,
                ..
            }
            | TaskPhase::Running
            | TaskPhase::Stopping => None,
        }
    }
}

/// What a model's state change means for its task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskSignal {
    /// Working: start the task if none runs, and say what it is doing.
    Progress {
        /// What the task is called, should it start now.
        title: &'static str,
        /// What it is doing now.
        detail: String,
        /// Whether its work can be stopped now.
        stoppable: bool,
    },
    /// Asked to stop and unwinding.
    Stopping,
    /// Over, this way.
    Ended(TaskOutcome),
    /// Nothing for the board.
    Quiet,
}

/// What a sync state means for the task of `workflow`, the one the model runs. A workflow
/// that goes back to idle while its task still runs was cancelled, and so was one that ended
/// early on a cancel after a step that cannot stop; a diverged pull did not do what was asked.
#[must_use]
pub fn sync_signal(state: &SyncState, workflow: Option<Workflow>) -> TaskSignal {
    match state {
        SyncState::Running(step) => TaskSignal::Progress {
            title: workflow.map_or(SYNC_TITLE, workflow_title),
            detail: format!("{}…", running_verb(*step)),
            stoppable: state.is_cancellable(),
        },
        SyncState::Cancelling(_) => TaskSignal::Stopping,
        SyncState::Done(summary) => match summary.cancelled_after {
            Some(_) => TaskSignal::Ended(TaskOutcome::Stopped),
            None => TaskSignal::Ended(TaskOutcome::Finished),
        },
        SyncState::Idle => TaskSignal::Ended(TaskOutcome::Stopped),
        SyncState::Diverged(message) | SyncState::Failed { message, .. } => {
            TaskSignal::Ended(TaskOutcome::Failed(message.clone()))
        }
    }
}

/// What a rebuild state means for its task: a failure that is the model's cancel was a stop,
/// wherever the cancel came from. A reset to idle after a failure changes nothing.
#[must_use]
pub fn rebuild_signal(state: &UpdateState) -> TaskSignal {
    match state {
        UpdateState::Running(step) => TaskSignal::Progress {
            title: REBUILD_TITLE,
            detail: rebuild_step_detail(*step).to_owned(),
            stoppable: is_cancellable(state),
        },
        UpdateState::Installed => TaskSignal::Ended(TaskOutcome::Finished),
        UpdateState::Failed { message, .. } if message == CANCELLED => {
            TaskSignal::Ended(TaskOutcome::Stopped)
        }
        UpdateState::Failed { message, .. } => {
            TaskSignal::Ended(TaskOutcome::Failed(message.clone()))
        }
        UpdateState::Idle => TaskSignal::Quiet,
    }
}

/// A workflow's task title.
#[must_use]
pub fn workflow_title(workflow: Workflow) -> &'static str {
    match workflow {
        Workflow::Fetch => FETCH_TITLE,
        Workflow::Pull => PULL_TITLE,
        Workflow::Push => PUSH_TITLE,
        Workflow::Sync => SYNC_TITLE,
        Workflow::BackToDefault => BACK_TO_DEFAULT_TITLE,
    }
}

/// What one window's section shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskListView<'a> {
    /// The running and stopping tasks, oldest first.
    pub active: Vec<&'a BackgroundTask>,
    /// The ended tasks, newest first.
    pub ended: Vec<&'a BackgroundTask>,
    /// How many ended tasks finished.
    pub finished: usize,
    /// How many ended tasks were stopped.
    pub stopped: usize,
    /// How many ended tasks failed.
    pub failed: usize,
}

impl TaskListView<'_> {
    /// Whether there is nothing to show, so the section hides.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.active.is_empty() && self.ended.is_empty()
    }
}

/// Every task the app's windows started.
#[derive(Debug, Default)]
pub struct BackgroundTasks {
    tasks: Vec<BackgroundTask>,
    next_id: u64,
}

impl BackgroundTasks {
    /// An empty board.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a task that started at `now`, running and not stoppable until
    /// [`Self::set_progress`] says otherwise.
    pub fn start(&mut self, owner: TaskOwner, kind: TaskKind, title: &str, now: Instant) -> TaskId {
        self.next_id += 1;
        let id = TaskId(self.next_id);
        self.tasks.push(BackgroundTask {
            id,
            owner,
            kind,
            title: title.to_owned(),
            detail: None,
            started: now,
            phase: TaskPhase::Running,
            stoppable: false,
        });
        id
    }

    /// The running or stopping task of `kind` in `owner`'s list, if any.
    #[must_use]
    pub fn active(&self, owner: TaskOwner, kind: TaskKind) -> Option<TaskId> {
        let mut found = None;
        for task in &self.tasks {
            if task.owner == owner && task.kind == kind && task.is_active() {
                found = Some(task.id);
            }
        }
        found
    }

    /// The task `id`, while the board still holds it.
    #[must_use]
    pub fn get(&self, id: TaskId) -> Option<&BackgroundTask> {
        self.tasks.iter().find(|task| task.id == id)
    }

    /// Follows `owner`'s one task of `kind` through a model's `signal`: progress starts it
    /// when none runs; the other signals reach the running one, if any. Answers whether the
    /// board changed, so a caller redraws only then.
    pub fn follow(
        &mut self,
        owner: TaskOwner,
        kind: TaskKind,
        signal: TaskSignal,
        now: Instant,
    ) -> bool {
        let active = self.active(owner, kind);
        match (signal, active) {
            (
                TaskSignal::Progress {
                    detail, stoppable, ..
                },
                Some(id),
            ) => self.set_progress(id, Some(detail), stoppable),
            (
                TaskSignal::Progress {
                    title,
                    detail,
                    stoppable,
                },
                None,
            ) => {
                let id = self.start(owner, kind, title, now);
                self.set_progress(id, Some(detail), stoppable);
                true
            }
            (TaskSignal::Stopping, Some(id)) => self.stopping(id),
            (TaskSignal::Ended(outcome), Some(id)) => self.end(id, outcome, now),
            (TaskSignal::Stopping | TaskSignal::Ended(_), None) | (TaskSignal::Quiet, _) => false,
        }
    }

    /// What a running task is doing now and whether it can be stopped. Ignored once the task
    /// is stopping or ended, so a late step report never revives a stop control. Answers
    /// whether anything changed.
    pub fn set_progress(&mut self, id: TaskId, detail: Option<String>, stoppable: bool) -> bool {
        let Some(task) = self.task_mut(id) else {
            return false;
        };
        if task.phase != TaskPhase::Running
            || (task.detail == detail && task.stoppable == stoppable)
        {
            return false;
        }
        task.detail = detail;
        task.stoppable = stoppable;
        true
    }

    /// Marks a running task as stopping. Ignored once it is stopping or ended. Answers
    /// whether it moved.
    pub fn stopping(&mut self, id: TaskId) -> bool {
        let Some(task) = self.task_mut(id) else {
            return false;
        };
        if task.phase != TaskPhase::Running {
            return false;
        }
        task.phase = TaskPhase::Stopping;
        task.detail = Some(STOPPING_DETAIL.to_owned());
        task.stoppable = false;
        true
    }

    /// Ends a task at `now`. Ignored when it already ended, so the first outcome stands. A
    /// task asked to stop that then fails was stopped: the failure is the stop unwinding it.
    /// One that finishes anyway finished, since its work landed. Answers whether it ended.
    pub fn end(&mut self, id: TaskId, outcome: TaskOutcome, now: Instant) -> bool {
        let Some(task) = self.task_mut(id) else {
            return false;
        };
        if !task.is_active() {
            return false;
        }
        let outcome = match (&task.phase, outcome) {
            (TaskPhase::Stopping, TaskOutcome::Failed(_)) => TaskOutcome::Stopped,
            (_, outcome) => outcome,
        };
        task.phase = TaskPhase::Ended { at: now, outcome };
        task.detail = None;
        task.stoppable = false;
        self.trim_ended();
        true
    }

    /// Forgets every task of `owner`: its window closed.
    pub fn remove_owner(&mut self, owner: TaskOwner) {
        self.tasks.retain(|task| task.owner != owner);
    }

    /// Whether window `window` shows a running or stopping task.
    #[must_use]
    pub fn has_active(&self, window: u64) -> bool {
        for task in &self.tasks {
            if shows_in(task.owner, window) && task.is_active() {
                return true;
            }
        }
        false
    }

    /// What window `window`'s section shows: its own tasks and the app's.
    #[must_use]
    pub fn view(&self, window: u64) -> TaskListView<'_> {
        let mut view = TaskListView {
            active: Vec::new(),
            ended: Vec::new(),
            finished: 0,
            stopped: 0,
            failed: 0,
        };
        for task in &self.tasks {
            if !shows_in(task.owner, window) {
                continue;
            }
            match &task.phase {
                TaskPhase::Running | TaskPhase::Stopping => view.active.push(task),
                TaskPhase::Ended { outcome, .. } => {
                    match outcome {
                        TaskOutcome::Finished => view.finished += 1,
                        TaskOutcome::Stopped => view.stopped += 1,
                        TaskOutcome::Failed(_) => view.failed += 1,
                    }
                    view.ended.push(task);
                }
            }
        }
        view.ended
            .sort_by(|a, b| ended_at(b).cmp(&ended_at(a)).then(b.id.cmp(&a.id)));
        view
    }

    fn task_mut(&mut self, id: TaskId) -> Option<&mut BackgroundTask> {
        self.tasks.iter_mut().find(|task| task.id == id)
    }

    fn trim_ended(&mut self) {
        let mut order: Vec<(Instant, TaskId)> = Vec::new();
        for task in &self.tasks {
            if let TaskPhase::Ended { at, .. } = task.phase {
                order.push((at, task.id));
            }
        }
        let excess = order.len().saturating_sub(MAX_ENDED);
        if excess == 0 {
            return;
        }
        order.sort();
        order.truncate(excess);
        self.tasks
            .retain(|task| !order.iter().any(|(_, id)| *id == task.id));
    }
}

fn shows_in(owner: TaskOwner, window: u64) -> bool {
    match owner {
        TaskOwner::App => true,
        TaskOwner::Window(key) => key == window,
    }
}

fn ended_at(task: &BackgroundTask) -> Option<Instant> {
    match task.phase {
        TaskPhase::Ended { at, .. } => Some(at),
        TaskPhase::Running | TaskPhase::Stopping => None,
    }
}

/// A duration as the list shows it: `45s`, `3m 07s`, `1h 02m`.
#[must_use]
pub fn elapsed_label(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m {:02}s", seconds % 60);
    }
    format!("{}h {:02}m", minutes / 60, minutes % 60)
}

/// The fold of ended tasks: `6 finished`; `None` for a count of zero.
#[must_use]
pub fn finished_label(count: usize) -> Option<String> {
    (count > 0).then(|| format!("{count} finished"))
}

/// The stopped count beside [`finished_label`]; `None` for zero.
#[must_use]
pub fn stopped_label(count: usize) -> Option<String> {
    (count > 0).then(|| format!("{count} stopped"))
}

/// The failed count beside [`finished_label`]; `None` for zero.
#[must_use]
pub fn failed_label(count: usize) -> Option<String> {
    (count > 0).then(|| format!("{count} failed"))
}

/// What a rebuild step says while it runs: shorter than the update window's line, to fit a
/// sidebar row.
fn rebuild_step_detail(step: UpdateStep) -> &'static str {
    match step {
        UpdateStep::Preflight => "Checking the toolchain…",
        UpdateStep::Install => "Building…",
        UpdateStep::Relaunch => "Relaunching…",
    }
}
