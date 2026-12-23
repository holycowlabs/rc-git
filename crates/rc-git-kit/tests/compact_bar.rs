//! The compact layout's toolbar decisions: which labeled buttons run, their labels, where Branch
//! starts, and the repository and branch in the middle.

use rc_git_core::{Head, RefKind};
use rc_git_guard::actions::UpstreamStatus;
use rc_git_kit::compact_bar::{
    BarAction, BarButton, BarTitle, branch_base, leading_buttons, repository_name,
};
use rc_git_kit::fake::{branch, oid};
use rc_git_kit::sync::SyncAvailability;

fn upstream(ahead: usize, behind: usize) -> UpstreamStatus {
    UpstreamStatus {
        branch: "feature".to_owned(),
        remote: "origin".to_owned(),
        upstream_ref: "refs/remotes/origin/feature".to_owned(),
        url: "https://example.com/repo.git".to_owned(),
        host: "example.com".to_owned(),
        ahead,
        behind,
        has_upstream: true,
        published: true,
        uses_ssh: false,
    }
}

fn availability(fetch: bool, pull: bool, push: bool) -> SyncAvailability {
    SyncAvailability {
        can_fetch: fetch,
        can_pull: pull,
        can_push: push,
        can_sync: fetch,
        can_back_to_default: false,
        can_cancel: false,
    }
}

fn on_branch(name: &str) -> Head {
    Head {
        ref_name: Some(format!("refs/heads/{name}")),
        target: Some(oid(1)),
        exact_ref_name: true,
    }
}

fn enabled(buttons: &[BarButton]) -> Vec<(BarAction, bool)> {
    buttons
        .iter()
        .map(|button| (button.action, button.enabled))
        .collect()
}

#[test]
fn the_remote_buttons_follow_the_sync_availability_and_stash_the_commit_box() {
    let status = upstream(2, 3);
    let buttons = leading_buttons(Some(&availability(true, false, true)), Some(&status), true);
    assert_eq!(
        enabled(&buttons),
        [
            (BarAction::Fetch, true),
            (BarAction::Pull, false),
            (BarAction::Push, true),
            (BarAction::Stash, true),
        ]
    );
    let labels: Vec<_> = buttons
        .iter()
        .map(|button| (button.label, button.count, button.tooltip.as_str()))
        .collect();
    assert_eq!(
        labels,
        [
            ("Fetch", 0, "Fetch"),
            ("Pull", 3, "Pull 3 Commits"),
            ("Push", 2, "Push 2 Commits"),
            ("Stash", 0, "Stash"),
        ],
        "fixed labels, so the bar keeps its width; the counts go to a badge"
    );
}

#[test]
fn without_a_sync_model_only_stash_can_run() {
    let buttons = leading_buttons(None, None, false);
    assert!(buttons.iter().all(|button| !button.enabled));
    let labels: Vec<_> = buttons
        .iter()
        .map(|button| (button.label, button.count))
        .collect();
    assert_eq!(
        labels,
        [("Fetch", 0), ("Pull", 0), ("Push", 0), ("Stash", 0)]
    );
    assert!(leading_buttons(None, None, true)[3].enabled);
}

#[test]
fn branch_starts_at_the_local_branch_head_is_on() {
    let refs = [
        branch("feature", oid(2), RefKind::RemoteBranch),
        branch("main", oid(1), RefKind::LocalBranch),
        branch("feature", oid(1), RefKind::LocalBranch),
    ];
    let base = branch_base(&refs, Some(&on_branch("feature")));
    assert_eq!(base, Some(&refs[2]));
}

#[test]
fn branch_has_no_start_when_head_is_detached_unborn_or_not_exact() {
    let refs = [branch("main", oid(1), RefKind::LocalBranch)];
    let detached = Head {
        ref_name: None,
        target: Some(oid(1)),
        exact_ref_name: true,
    };
    assert_eq!(branch_base(&refs, Some(&detached)), None);
    assert_eq!(branch_base(&refs, Some(&on_branch("unborn"))), None);
    let inexact = Head {
        exact_ref_name: false,
        ..on_branch("main")
    };
    assert_eq!(branch_base(&refs, Some(&inexact)), None);
    assert_eq!(branch_base(&refs, None), None);
}

#[test]
fn the_title_names_the_folder_and_the_branch() {
    assert_eq!(
        BarTitle::new("/repo/rc-git/", Some(&on_branch("feature"))),
        BarTitle {
            repository: "rc-git".to_owned(),
            branch: "feature".to_owned(),
        }
    );
    assert_eq!(repository_name("plain"), "plain");
}
