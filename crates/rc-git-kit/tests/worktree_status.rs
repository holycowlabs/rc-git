//! The Fork layout's worktree status block: the text it decides, and the mainline comparison
//! the model reads only while the layout is on and only when a commit moved.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{AppContext, Entity, TestAppContext};
use rc_git_core::{AheadBehind, DefaultBranch, Head, Oid, RefKind, RefListing};
use rc_git_guard::actions::UpstreamStatus;
use rc_git_kit::blocking::blocking;
use rc_git_kit::browser::BrowserModel;
use rc_git_kit::fake::{CallGate, FakeRepository, branch, oid};
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::worktree_status::{
    AHEAD_BEHIND_SCAN, Comparison, LocalChanges, StatusRow, UNKNOWN_COUNT, WorktreeInputs,
    WorktreeStatus, WorktreeStatusModel, count_text, mainline_ref,
};

const HEAD_COMMIT: u8 = 0x11;
const MAIN_TIP: u8 = 0x22;
const NEXT_COMMIT: u8 = 0x33;

fn counts(ahead: usize, behind: usize, complete: bool) -> AheadBehind {
    AheadBehind {
        ahead,
        behind,
        complete,
        scanned: ahead + behind,
        ahead_commits: Vec::new(),
        behind_commits: Vec::new(),
    }
}

fn on_branch(name: &str, target: Oid) -> Head {
    Head {
        ref_name: Some(format!("refs/heads/{name}")),
        target: Some(target),
        exact_ref_name: true,
    }
}

fn upstream(upstream_ref: &str, ahead: usize, behind: usize) -> UpstreamStatus {
    UpstreamStatus {
        branch: "feature".to_owned(),
        remote: "origin".to_owned(),
        upstream_ref: upstream_ref.to_owned(),
        url: "https://example.com/repo.git".to_owned(),
        host: "example.com".to_owned(),
        ahead,
        behind,
        has_upstream: true,
        published: true,
        uses_ssh: false,
    }
}

fn comparison(full_name: &str, counted: AheadBehind) -> Comparison {
    Comparison {
        full_name: full_name.to_owned(),
        short_name: full_name.trim_start_matches("refs/remotes/").to_owned(),
        head: oid(HEAD_COMMIT),
        tip: oid(MAIN_TIP),
        counts: counted,
    }
}

fn inputs<'a>(
    head: &'a Head,
    upstream: Option<&'a UpstreamStatus>,
    mainline: Option<&'a Comparison>,
) -> WorktreeInputs<'a> {
    WorktreeInputs {
        work_dir: Some(Path::new("/repos/feature-tree")),
        linked: true,
        head: Some(head),
        upstream,
        mainline,
        changes: LocalChanges::Counted {
            count: 4,
            complete: true,
            current: true,
        },
    }
}

#[test]
fn a_count_the_walk_could_not_finish_reads_as_a_floor() {
    assert_eq!(count_text(2, true), "2");
    assert_eq!(count_text(10_000, false), "10000+");
}

#[test]
fn the_mainline_ref_prefers_origin_and_falls_back_to_another_remote() {
    let refs = vec![
        branch("upstream/main", oid(1), RefKind::RemoteBranch),
        branch("origin/main", oid(2), RefKind::RemoteBranch),
        branch("main", oid(3), RefKind::LocalBranch),
    ];
    let found = mainline_ref(&refs, "main").map(|entry| entry.target);
    assert_eq!(found, Some(oid(2)));
    let found = mainline_ref(&refs[..1], "main").map(|entry| entry.target);
    assert_eq!(found, Some(oid(1)));
    assert!(mainline_ref(&refs[2..], "main").is_none());
}

#[test]
fn the_block_names_the_folder_branch_both_comparisons_and_the_change_count() {
    let head = on_branch("feature", oid(HEAD_COMMIT));
    let tracking = upstream("refs/remotes/origin/feature", 2, 0);
    let mainline = comparison("refs/remotes/origin/main", counts(2, 1, true));
    let status = WorktreeStatus::new(&inputs(&head, Some(&tracking), Some(&mainline))).unwrap();
    assert_eq!(
        status,
        WorktreeStatus {
            folder: "feature-tree".to_owned(),
            linked: true,
            branch: "feature".to_owned(),
            upstream: Some(StatusRow {
                label: "vs origin/feature".to_owned(),
                ahead: "2".to_owned(),
                behind: "0".to_owned(),
            }),
            mainline: Some(StatusRow {
                label: "vs origin/main".to_owned(),
                ahead: "2".to_owned(),
                behind: "1".to_owned(),
            }),
            changes: "4".to_owned(),
            changes_current: true,
        }
    );
}

#[test]
fn rows_that_do_not_apply_are_hidden() {
    let head = on_branch("main", oid(HEAD_COMMIT));
    let tracking = upstream("refs/remotes/origin/main", 0, 0);
    let mainline = comparison("refs/remotes/origin/main", counts(0, 0, true));
    let status = WorktreeStatus::new(&inputs(&head, Some(&tracking), Some(&mainline))).unwrap();
    assert!(status.upstream.is_some());
    assert_eq!(
        status.mainline, None,
        "the mainline is the upstream already"
    );

    let unpublished = UpstreamStatus {
        published: false,
        ..upstream("refs/remotes/origin/feature", 0, 0)
    };
    let status = WorktreeStatus::new(&inputs(&head, Some(&unpublished), None)).unwrap();
    assert_eq!((status.upstream, status.mainline), (None, None));

    let bare = WorktreeInputs {
        work_dir: None,
        ..inputs(&head, None, None)
    };
    assert_eq!(WorktreeStatus::new(&bare), None);
}

#[test]
fn a_detached_head_an_incomplete_walk_and_an_unscanned_list_read_as_such() {
    let head = Head {
        ref_name: None,
        target: Some(oid(0xab)),
        exact_ref_name: true,
    };
    let mainline = comparison("refs/remotes/origin/main", counts(10_000, 3, false));
    let status = WorktreeStatus::new(&WorktreeInputs {
        changes: LocalChanges::Unknown,
        ..inputs(&head, None, Some(&mainline))
    })
    .unwrap();
    assert_eq!(status.branch, "detached at abababa");
    let row = status.mainline.unwrap();
    assert_eq!((row.ahead.as_str(), row.behind.as_str()), ("10000+", "3+"));
    assert_eq!(
        (status.changes.as_str(), status.changes_current),
        (UNKNOWN_COUNT, false)
    );
}

fn repo(head: Head) -> FakeRepository {
    let repo = FakeRepository::new();
    {
        let mut state = repo.state();
        state.listing = RefListing {
            refs: vec![
                branch("feature", oid(HEAD_COMMIT), RefKind::LocalBranch),
                branch("main", oid(MAIN_TIP), RefKind::LocalBranch),
                branch("origin/main", oid(MAIN_TIP), RefKind::RemoteBranch),
            ],
            broken: Vec::new(),
        };
        state.head = head;
        state.default_branch = Some(DefaultBranch {
            name: "main".to_owned(),
            exact_name: true,
        });
        state
            .ahead_behinds
            .insert((oid(HEAD_COMMIT), oid(MAIN_TIP)), counts(1, 2, true));
        state
            .ahead_behinds
            .insert((oid(NEXT_COMMIT), oid(MAIN_TIP)), counts(2, 2, true));
    }
    repo
}

async fn attached(
    cx: &mut TestAppContext,
    repo: &FakeRepository,
) -> (Entity<BrowserModel>, Entity<WorktreeStatusModel>) {
    cx.executor().allow_parking();
    let browser = cx.new(|cx| BrowserModel::new(Arc::new(MemorySettings::new()), cx));
    let status = cx.new(|cx| WorktreeStatusModel::new(browser.clone(), cx));
    let repository = Arc::new(repo.clone());
    browser
        .update(cx, |model, cx| model.attach(repository, cx))
        .await;
    cx.run_until_parked();
    (browser, status)
}

async fn enable(cx: &mut TestAppContext, status: &Entity<WorktreeStatusModel>) {
    status
        .update(cx, |model, cx| model.set_enabled(true, cx))
        .await;
    cx.run_until_parked();
}

/// Runs the app until `done` holds. The reads run on real threads, which `run_until_parked`
/// does not wait for; the deadline only bounds a hang and never decides an outcome.
fn wait_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for the read");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn calls(repo: &FakeRepository) -> Vec<(Oid, Oid, usize, usize)> {
    repo.state().ahead_behind_calls.clone()
}

fn mainline_counts(cx: &TestAppContext, status: &Entity<WorktreeStatusModel>) -> Option<usize> {
    cx.read(|cx| {
        status
            .read(cx)
            .mainline()
            .map(|comparison| comparison.counts.ahead)
    })
}

#[gpui::test]
async fn nothing_is_read_while_the_fork_layout_is_off(cx: &mut TestAppContext) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    let (browser, status) = attached(cx, &repo).await;
    browser.update(cx, BrowserModel::refresh_refs).await;
    status.update(cx, WorktreeStatusModel::refresh).await;
    cx.run_until_parked();
    assert!(calls(&repo).is_empty());
    assert_eq!(mainline_counts(cx, &status), None);
}

#[gpui::test]
async fn turning_it_on_compares_head_with_the_mainline_once_until_a_commit_moves(
    cx: &mut TestAppContext,
) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    let (browser, status) = attached(cx, &repo).await;
    enable(cx, &status).await;
    let first = (oid(HEAD_COMMIT), oid(MAIN_TIP), 0, AHEAD_BEHIND_SCAN);
    assert_eq!(calls(&repo), [first]);
    assert_eq!(mainline_counts(cx, &status), Some(1));

    browser.update(cx, BrowserModel::refresh_refs).await;
    cx.run_until_parked();
    assert_eq!(calls(&repo), [first], "neither commit moved");

    repo.state().head = on_branch("feature", oid(NEXT_COMMIT));
    browser.update(cx, BrowserModel::refresh_refs).await;
    wait_until(cx, |cx| mainline_counts(cx, &status) == Some(2));
    assert_eq!(calls(&repo).len(), 2);

    status
        .update(cx, |model, cx| model.set_enabled(false, cx))
        .await;
    assert_eq!(mainline_counts(cx, &status), None);
}

#[gpui::test]
async fn on_the_mainline_branch_itself_nothing_is_compared(cx: &mut TestAppContext) {
    let repo = repo(on_branch("main", oid(MAIN_TIP)));
    let (_, status) = attached(cx, &repo).await;
    enable(cx, &status).await;
    assert!(calls(&repo).is_empty());
    assert_eq!(mainline_counts(cx, &status), None);
}

#[gpui::test]
async fn a_failed_read_is_reported_and_retried_on_the_next_refresh(cx: &mut TestAppContext) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    repo.state().ahead_behinds.clear();
    let (_, status) = attached(cx, &repo).await;
    enable(cx, &status).await;
    let error = cx.read(|cx| status.read(cx).error().map(str::to_owned));
    assert!(error.is_some_and(|message| message.contains("missing")));
    status.update(cx, WorktreeStatusModel::refresh).await;
    assert_eq!(calls(&repo).len(), 2);
}

#[gpui::test]
async fn a_read_overtaken_by_a_newer_one_is_dropped(cx: &mut TestAppContext) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    let gate = Arc::new(CallGate::new());
    repo.state().ahead_behind_gate = Some(Arc::clone(&gate));
    let (browser, status) = attached(cx, &repo).await;
    let first = status.update(cx, |model, cx| model.set_enabled(true, cx));
    let waiting = Arc::clone(&gate);
    let came = blocking(&cx.executor(), move || waiting.wait_until_arrived()).await;
    assert!(came, "the first read never reached its gate");

    repo.state().head = on_branch("feature", oid(NEXT_COMMIT));
    browser.update(cx, BrowserModel::refresh_refs).await;
    wait_until(cx, |cx| mainline_counts(cx, &status) == Some(2));

    gate.open();
    first.await;
    cx.run_until_parked();
    assert_eq!(
        mainline_counts(cx, &status),
        Some(2),
        "the stale count was dropped"
    );
}
