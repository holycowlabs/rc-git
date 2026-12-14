//! The Background Tasks board: what each window's list shows, how a task moves from running
//! to ended, what a sync or rebuild state means for its task, and the labels the section
//! draws.

use std::time::{Duration, Instant};

use rc_git_kit::background_tasks::{
    BackgroundTasks, MAX_ENDED, REBUILD_TITLE, STOPPING_DETAIL, TaskKind, TaskOutcome, TaskOwner,
    TaskPhase, TaskSignal, elapsed_label, failed_label, finished_label, rebuild_signal,
    stopped_label, sync_signal, workflow_title,
};
use rc_git_kit::sync::{SyncState, SyncStep, SyncSummary, Workflow};
use rc_git_kit::update::{CANCELLED, UpdateState, UpdateStep};

const WINDOW: u64 = 7;
const OTHER: u64 = 8;

fn secs(at: Instant, seconds: u64) -> Instant {
    at + Duration::from_secs(seconds)
}

#[test]
fn an_empty_board_shows_nothing() {
    let board = BackgroundTasks::new();
    let view = board.view(WINDOW);
    assert!(view.is_empty());
    assert_eq!((view.finished, view.failed), (0, 0));
}

#[test]
fn a_window_sees_its_own_tasks_and_the_apps_but_not_another_windows() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    board.start(TaskOwner::Window(WINDOW), TaskKind::Sync, "Fetch", t0);
    board.start(TaskOwner::Window(OTHER), TaskKind::Sync, "Push", t0);
    board.start(
        TaskOwner::App,
        TaskKind::Rebuild,
        "Rebuild and Relaunch",
        t0,
    );
    let titles: Vec<&str> = board
        .view(WINDOW)
        .active
        .iter()
        .map(|task| task.title.as_str())
        .collect();
    assert_eq!(titles, ["Fetch", "Rebuild and Relaunch"]);
}

#[test]
fn ended_tasks_fold_into_finished_and_failed_counts_newest_first() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let owner = TaskOwner::Window(WINDOW);
    let commit = board.start(owner, TaskKind::Guarded, "Commit", t0);
    let push = board.start(owner, TaskKind::Sync, "Push", t0);
    let stash = board.start(owner, TaskKind::Guarded, "Stash", t0);
    board.end(commit, TaskOutcome::Finished, secs(t0, 1));
    board.end(push, TaskOutcome::Failed("rejected".into()), secs(t0, 3));
    board.end(stash, TaskOutcome::Finished, secs(t0, 2));
    let view = board.view(WINDOW);
    assert!(view.active.is_empty());
    assert_eq!((view.finished, view.failed), (2, 1));
    let order: Vec<&str> = view.ended.iter().map(|task| task.title.as_str()).collect();
    assert_eq!(order, ["Push", "Stash", "Commit"]);
    assert_eq!(view.ended[0].failure(), Some("rejected"));
    assert_eq!(view.ended[1].failure(), None);
}

#[test]
fn a_stopped_task_counts_apart_from_finished_and_failed() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let id = board.start(TaskOwner::Window(WINDOW), TaskKind::Sync, "Push", t0);
    board.stopping(id);
    board.end(id, TaskOutcome::Stopped, secs(t0, 4));
    let view = board.view(WINDOW);
    assert_eq!((view.finished, view.stopped, view.failed), (0, 1, 0));
    assert!(view.ended[0].was_stopped());
    assert_eq!(view.ended[0].failure(), None);
}

#[test]
fn a_failure_after_a_stop_is_the_stop_and_a_finish_after_one_stands() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let owner = TaskOwner::Window(WINDOW);
    let build = board.start(owner, TaskKind::Rebuild, "Rebuild and Relaunch", t0);
    let push = board.start(owner, TaskKind::Sync, "Push", t0);
    let fetch = board.start(owner, TaskKind::Sync, "Fetch", t0);
    board.stopping(build);
    board.stopping(push);
    board.end(build, TaskOutcome::Failed("cancelled".into()), secs(t0, 1));
    board.end(push, TaskOutcome::Finished, secs(t0, 1));
    board.end(fetch, TaskOutcome::Failed("offline".into()), secs(t0, 1));
    assert!(board.get(build).unwrap().was_stopped());
    assert!(!board.get(push).unwrap().was_stopped());
    assert_eq!(board.get(push).unwrap().failure(), None);
    assert_eq!(board.get(fetch).unwrap().failure(), Some("offline"));
}

#[test]
fn a_running_task_counts_time_to_now_and_an_ended_one_stops_counting() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let id = board.start(TaskOwner::Window(WINDOW), TaskKind::Sync, "Fetch", t0);
    let task = board.get(id).unwrap();
    assert_eq!(task.elapsed(secs(t0, 197)), Duration::from_secs(197));
    board.end(id, TaskOutcome::Finished, secs(t0, 5));
    let task = board.get(id).unwrap();
    assert_eq!(task.elapsed(secs(t0, 500)), Duration::from_secs(5));
}

#[test]
fn the_stop_control_shows_only_while_running_and_stoppable() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let id = board.start(TaskOwner::Window(WINDOW), TaskKind::Sync, "Push", t0);
    assert!(!board.get(id).unwrap().can_stop());
    board.set_progress(id, Some("Pushing…".into()), true);
    assert!(board.get(id).unwrap().can_stop());
    board.stopping(id);
    let task = board.get(id).unwrap();
    assert_eq!(task.phase, TaskPhase::Stopping);
    assert_eq!(task.detail.as_deref(), Some(STOPPING_DETAIL));
    assert!(!task.can_stop());
    assert!(task.is_active());
}

#[test]
fn a_late_step_report_never_revives_a_stopping_task() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let id = board.start(TaskOwner::Window(WINDOW), TaskKind::Sync, "Sync", t0);
    board.set_progress(id, Some("Fetching…".into()), true);
    board.stopping(id);
    board.set_progress(id, Some("Pulling…".into()), true);
    let task = board.get(id).unwrap();
    assert_eq!(task.detail.as_deref(), Some(STOPPING_DETAIL));
    assert!(!task.can_stop());
}

#[test]
fn the_first_outcome_stands() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let id = board.start(TaskOwner::Window(WINDOW), TaskKind::Sync, "Pull", t0);
    board.end(id, TaskOutcome::Failed("diverged".into()), secs(t0, 1));
    board.end(id, TaskOutcome::Finished, secs(t0, 2));
    board.stopping(id);
    let task = board.get(id).unwrap();
    assert_eq!(task.failure(), Some("diverged"));
    assert_eq!(task.elapsed(secs(t0, 9)), Duration::from_secs(1));
}

#[test]
fn active_finds_only_the_running_task_of_that_kind_and_owner() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let owner = TaskOwner::Window(WINDOW);
    assert_eq!(board.active(owner, TaskKind::Sync), None);
    let fetch = board.start(owner, TaskKind::Sync, "Fetch", t0);
    board.start(owner, TaskKind::Guarded, "Commit", t0);
    board.start(TaskOwner::Window(OTHER), TaskKind::Sync, "Push", t0);
    assert_eq!(board.active(owner, TaskKind::Sync), Some(fetch));
    board.stopping(fetch);
    assert_eq!(board.active(owner, TaskKind::Sync), Some(fetch));
    board.end(fetch, TaskOutcome::Finished, secs(t0, 1));
    assert_eq!(board.active(owner, TaskKind::Sync), None);
}

#[test]
fn a_closed_window_takes_its_tasks_with_it_and_leaves_the_apps() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    board.start(TaskOwner::Window(WINDOW), TaskKind::Sync, "Fetch", t0);
    board.start(
        TaskOwner::App,
        TaskKind::Rebuild,
        "Rebuild and Relaunch",
        t0,
    );
    board.remove_owner(TaskOwner::Window(WINDOW));
    let view = board.view(WINDOW);
    assert_eq!(view.active.len(), 1);
    assert_eq!(view.active[0].kind, TaskKind::Rebuild);
}

#[test]
fn the_board_keeps_only_the_newest_ended_tasks_and_every_running_one() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let owner = TaskOwner::Window(WINDOW);
    let running = board.start(owner, TaskKind::Sync, "Fetch", t0);
    let first = board.start(owner, TaskKind::Guarded, "first", t0);
    board.end(first, TaskOutcome::Finished, secs(t0, 1));
    for n in 0..MAX_ENDED {
        let id = board.start(owner, TaskKind::Guarded, "later", t0);
        board.end(id, TaskOutcome::Finished, secs(t0, 2 + n as u64));
    }
    let view = board.view(WINDOW);
    assert_eq!(view.ended.len(), MAX_ENDED);
    assert_eq!(view.finished, MAX_ENDED);
    assert!(view.ended.iter().all(|task| task.title != "first"));
    assert_eq!(board.get(first), None);
    assert!(board.get(running).unwrap().is_active());
}

#[test]
fn an_unknown_id_is_ignored() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let id = board.start(TaskOwner::Window(WINDOW), TaskKind::Sync, "Fetch", t0);
    board.remove_owner(TaskOwner::Window(WINDOW));
    board.set_progress(id, None, true);
    board.stopping(id);
    board.end(id, TaskOutcome::Finished, t0);
    assert!(board.view(WINDOW).is_empty());
}

#[test]
fn elapsed_labels_read_like_claudes_list() {
    assert_eq!(elapsed_label(Duration::ZERO), "0s");
    assert_eq!(elapsed_label(Duration::from_secs(59)), "59s");
    assert_eq!(elapsed_label(Duration::from_mins(1)), "1m 00s");
    assert_eq!(elapsed_label(Duration::from_secs(185)), "3m 05s");
    assert_eq!(elapsed_label(Duration::from_secs(3599)), "59m 59s");
    assert_eq!(elapsed_label(Duration::from_hours(1)), "1h 00m");
    assert_eq!(elapsed_label(Duration::from_mins(62)), "1h 02m");
    assert_eq!(elapsed_label(Duration::from_millis(1999)), "1s");
}

#[test]
fn counts_of_zero_say_nothing() {
    assert_eq!(finished_label(0), None);
    assert_eq!(finished_label(6).as_deref(), Some("6 finished"));
    assert_eq!(stopped_label(0), None);
    assert_eq!(stopped_label(2).as_deref(), Some("2 stopped"));
    assert_eq!(failed_label(0), None);
    assert_eq!(failed_label(1).as_deref(), Some("1 failed"));
}

fn progress(title: &'static str, detail: &str, stoppable: bool) -> TaskSignal {
    TaskSignal::Progress {
        title,
        detail: detail.to_owned(),
        stoppable,
    }
}

#[test]
fn a_sync_state_maps_to_its_tasks_signal() {
    assert_eq!(
        sync_signal(&SyncState::Running(SyncStep::Fetch), Some(Workflow::Sync)),
        progress("Sync", "Fetching…", true)
    );
    assert_eq!(
        sync_signal(&SyncState::Running(SyncStep::Pull), Some(Workflow::Sync)),
        progress("Sync", "Pulling…", false)
    );
    assert_eq!(
        sync_signal(&SyncState::Running(SyncStep::Checkout), None),
        progress("Sync", "Switching branch…", false)
    );
    assert_eq!(
        sync_signal(&SyncState::Cancelling(SyncStep::Push), None),
        TaskSignal::Stopping
    );
    assert_eq!(
        sync_signal(&SyncState::Done(SyncSummary::default()), None),
        TaskSignal::Ended(TaskOutcome::Finished)
    );
    let stopped_after_pull = SyncSummary {
        cancelled_after: Some(SyncStep::Pull),
        ..SyncSummary::default()
    };
    assert_eq!(
        sync_signal(&SyncState::Done(stopped_after_pull), None),
        TaskSignal::Ended(TaskOutcome::Stopped)
    );
    assert_eq!(
        sync_signal(&SyncState::Idle, None),
        TaskSignal::Ended(TaskOutcome::Stopped)
    );
    assert_eq!(
        sync_signal(&SyncState::Diverged("split".into()), None),
        TaskSignal::Ended(TaskOutcome::Failed("split".into()))
    );
    assert_eq!(
        sync_signal(
            &SyncState::Failed {
                step: SyncStep::Push,
                message: "rejected".into(),
            },
            None
        ),
        TaskSignal::Ended(TaskOutcome::Failed("rejected".into()))
    );
}

#[test]
fn a_rebuild_state_maps_to_its_tasks_signal() {
    assert_eq!(
        rebuild_signal(&UpdateState::Running(UpdateStep::Preflight)),
        progress(REBUILD_TITLE, "Checking the toolchain…", false)
    );
    assert_eq!(
        rebuild_signal(&UpdateState::Running(UpdateStep::Install)),
        progress(REBUILD_TITLE, "Building…", true)
    );
    assert_eq!(
        rebuild_signal(&UpdateState::Running(UpdateStep::Relaunch)),
        progress(REBUILD_TITLE, "Relaunching…", false)
    );
    assert_eq!(
        rebuild_signal(&UpdateState::Installed),
        TaskSignal::Ended(TaskOutcome::Finished)
    );
    assert_eq!(
        rebuild_signal(&UpdateState::Failed {
            step: UpdateStep::Install,
            message: "exit 1".into(),
        }),
        TaskSignal::Ended(TaskOutcome::Failed("exit 1".into()))
    );
    assert_eq!(
        rebuild_signal(&UpdateState::Failed {
            step: UpdateStep::Install,
            message: CANCELLED.into(),
        }),
        TaskSignal::Ended(TaskOutcome::Stopped)
    );
    assert_eq!(rebuild_signal(&UpdateState::Idle), TaskSignal::Quiet);
}

#[test]
fn every_workflow_has_its_menu_name() {
    assert_eq!(workflow_title(Workflow::Fetch), "Fetch");
    assert_eq!(workflow_title(Workflow::Pull), "Pull");
    assert_eq!(workflow_title(Workflow::Push), "Push");
    assert_eq!(workflow_title(Workflow::Sync), "Sync");
    assert_eq!(workflow_title(Workflow::BackToDefault), "Back to Default");
}

#[test]
fn follow_starts_on_progress_moves_the_running_task_and_reports_changes() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    let owner = TaskOwner::App;
    let kind = TaskKind::Rebuild;
    assert!(!board.follow(owner, kind, TaskSignal::Quiet, t0));
    assert!(!board.follow(owner, kind, TaskSignal::Stopping, t0));
    let ended = TaskSignal::Ended(TaskOutcome::Finished);
    assert!(!board.follow(owner, kind, ended, t0));
    assert!(
        board.view(WINDOW).is_empty(),
        "nothing starts a task but progress"
    );

    assert!(board.follow(owner, kind, progress(REBUILD_TITLE, "Building…", true), t0));
    assert!(
        !board.follow(
            owner,
            kind,
            progress(REBUILD_TITLE, "Building…", true),
            secs(t0, 1)
        ),
        "a repeat of the same progress is no change"
    );
    assert!(board.follow(
        owner,
        kind,
        progress(REBUILD_TITLE, "Relaunching…", false),
        t0
    ));
    let id = board.active(owner, kind).unwrap();
    let task = board.get(id).unwrap();
    assert_eq!(task.title, REBUILD_TITLE);
    assert_eq!(task.started, t0);
    assert_eq!(task.detail.as_deref(), Some("Relaunching…"));
    assert!(!task.can_stop());

    let ended = TaskSignal::Ended(TaskOutcome::Finished);
    assert!(board.follow(owner, kind, ended, secs(t0, 9)));
    assert_eq!(board.active(owner, kind), None);
    assert_eq!(board.view(WINDOW).finished, 1);
}

#[test]
fn has_active_sees_the_windows_own_and_the_apps_running_tasks() {
    let t0 = Instant::now();
    let mut board = BackgroundTasks::new();
    assert!(!board.has_active(WINDOW));
    let other = board.start(TaskOwner::Window(OTHER), TaskKind::Sync, "Push", t0);
    assert!(!board.has_active(WINDOW));
    let rebuild = board.start(TaskOwner::App, TaskKind::Rebuild, REBUILD_TITLE, t0);
    assert!(board.has_active(WINDOW));
    board.end(rebuild, TaskOutcome::Finished, t0);
    assert!(!board.has_active(WINDOW));
    assert!(board.has_active(OTHER));
    board.end(other, TaskOutcome::Finished, t0);
    assert!(!board.has_active(OTHER));
}
