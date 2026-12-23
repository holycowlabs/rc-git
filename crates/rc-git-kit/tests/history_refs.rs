//! Which tips the all-branches History walks and which badges its rows carry.
#![expect(clippy::unwrap_used, reason = "the fixed ids are valid hex")]

use rc_git_core::{BrokenRef, Head, Oid, RefEntry, RefKind, RefListing, SkippedTip};
use rc_git_kit::history_refs::{
    BadgeKind, RefBadge, SkippedBranch, history_tips, join_remotes, ref_badges, skipped_branches,
};
use rc_git_kit::history_text::skipped_branches_label;
use rc_git_kit::ref_tree::RefTreeState;

fn oid(n: u8) -> Oid {
    Oid::from_hex(&format!("{n:02x}").repeat(20)).unwrap()
}

fn entry(short_name: &str, kind: RefKind, target: u8) -> RefEntry {
    let namespace = match kind {
        RefKind::LocalBranch => "refs/heads/",
        RefKind::RemoteBranch => "refs/remotes/",
        RefKind::Tag => "refs/tags/",
        RefKind::Other => "refs/",
    };
    RefEntry {
        full_name: format!("{namespace}{short_name}"),
        short_name: short_name.to_owned(),
        kind,
        target: oid(target),
        exact_name: true,
    }
}

fn listing() -> RefListing {
    RefListing {
        refs: vec![
            entry("main", RefKind::LocalBranch, 1),
            entry("feat/a", RefKind::LocalBranch, 2),
            entry("origin/main", RefKind::RemoteBranch, 1),
            entry("origin/HEAD", RefKind::RemoteBranch, 1),
            entry("origin/fix", RefKind::RemoteBranch, 3),
            entry("v1", RefKind::Tag, 4),
            entry("stash", RefKind::Other, 5),
        ],
        broken: Vec::new(),
    }
}

fn head(target: Option<u8>) -> Head {
    Head {
        ref_name: Some("refs/heads/main".to_owned()),
        target: target.map(oid),
        exact_ref_name: true,
    }
}

fn badge(kind: BadgeKind, label: &str) -> RefBadge {
    RefBadge {
        kind,
        label: label.to_owned(),
        joined: Vec::new(),
    }
}

fn joined(kind: BadgeKind, label: &str, joined: &[&str]) -> RefBadge {
    RefBadge {
        joined: joined.iter().map(|&name| name.to_owned()).collect(),
        ..badge(kind, label)
    }
}

#[test]
fn every_branch_and_head_is_walked_once_and_tags_and_other_refs_are_not() {
    let detached = head(Some(6));
    assert_eq!(
        history_tips(&listing(), &detached, &RefTreeState::default()),
        vec![oid(1), oid(2), oid(3), oid(6)]
    );
}

#[test]
fn a_hidden_branch_or_folder_is_not_walked() {
    let mut state = RefTreeState::default();
    state.toggle_hidden("Branches/feat/");
    state.toggle_hidden("Remotes/origin/fix");
    assert_eq!(
        history_tips(&listing(), &head(Some(1)), &state),
        vec![oid(1)]
    );
}

#[test]
fn show_only_narrows_the_walk_to_the_shown_branches_and_head() {
    let mut state = RefTreeState::default();
    state.toggle_shown_only("Remotes/origin/fix");
    assert_eq!(
        history_tips(&listing(), &head(Some(6)), &state),
        vec![oid(3), oid(6)]
    );
}

#[test]
fn with_every_branch_hidden_head_alone_is_walked() {
    let mut state = RefTreeState::default();
    state.toggle_hidden("Branches/");
    state.toggle_hidden("Remotes/");
    assert_eq!(
        history_tips(&listing(), &head(Some(1)), &state),
        vec![oid(1)]
    );
    assert_eq!(
        history_tips(&listing(), &head(None), &state),
        Vec::<Oid>::new()
    );
}

#[test]
fn badges_put_head_then_local_then_remote_then_tags_in_natural_order() {
    let badges = ref_badges(&listing(), &head(Some(1)), None);
    assert_eq!(
        badges[&oid(1)],
        vec![
            badge(BadgeKind::Head, "HEAD"),
            badge(BadgeKind::Local, "main"),
            badge(BadgeKind::Remote, "origin/HEAD"),
            badge(BadgeKind::Remote, "origin/main"),
        ]
    );
    assert_eq!(badges[&oid(4)], vec![badge(BadgeKind::Tag, "v1")]);
    assert!(!badges.contains_key(&oid(5)), "other refs get no badge");
}

#[test]
fn hidden_refs_lose_their_badge_only_when_hiding_applies() {
    let mut state = RefTreeState::default();
    state.toggle_hidden("Remotes/");
    state.toggle_hidden("Tags/v1");
    let hiding = ref_badges(&listing(), &head(Some(1)), Some(&state));
    assert_eq!(
        hiding[&oid(1)],
        vec![
            badge(BadgeKind::Head, "HEAD"),
            badge(BadgeKind::Local, "main")
        ]
    );
    assert!(!hiding.contains_key(&oid(3)));
    assert!(!hiding.contains_key(&oid(4)));
    let all = ref_badges(&listing(), &head(Some(1)), None);
    assert_eq!(all[&oid(3)], vec![badge(BadgeKind::Remote, "origin/fix")]);
}

#[test]
fn a_remote_branch_and_its_remotes_head_join_the_local_branch_of_the_same_name() {
    let badges = ref_badges(&listing(), &head(Some(1)), None);
    let shown = join_remotes(&badges[&oid(1)]);
    assert_eq!(
        shown,
        vec![
            badge(BadgeKind::Head, "HEAD"),
            joined(BadgeKind::Local, "main", &["origin/main", "origin/HEAD"]),
        ]
    );
    assert!(shown[1].on_remote());
    assert_eq!(
        shown[1].full_names().as_deref(),
        Some("main, origin/main, origin/HEAD")
    );
    assert_eq!(shown[0].full_names(), None);
}

#[test]
fn every_remote_with_the_branch_joins_it() {
    let row = [
        badge(BadgeKind::Local, "main"),
        badge(BadgeKind::Remote, "fork/main"),
        badge(BadgeKind::Remote, "origin/main"),
    ];
    assert_eq!(
        join_remotes(&row),
        vec![joined(
            BadgeKind::Local,
            "main",
            &["fork/main", "origin/main"]
        )]
    );
}

#[test]
fn a_remote_branch_without_its_local_branch_keeps_its_badge_and_takes_the_remotes_head() {
    let row = [
        badge(BadgeKind::Local, "a"),
        badge(BadgeKind::Remote, "origin/HEAD"),
        badge(BadgeKind::Remote, "origin/feat/a"),
        badge(BadgeKind::Tag, "v1"),
    ];
    let shown = join_remotes(&row);
    assert_eq!(
        shown,
        vec![
            badge(BadgeKind::Local, "a"),
            joined(BadgeKind::Remote, "origin/feat/a", &["origin/HEAD"]),
            badge(BadgeKind::Tag, "v1"),
        ]
    );
    assert!(!shown[1].on_remote());
}

#[test]
fn a_remotes_head_with_no_branch_of_that_remote_keeps_its_badge_before_the_tags() {
    let row = [
        badge(BadgeKind::Local, "main"),
        badge(BadgeKind::Remote, "fork/HEAD"),
        badge(BadgeKind::Remote, "origin/main"),
        badge(BadgeKind::Tag, "v1"),
    ];
    assert_eq!(
        join_remotes(&row),
        vec![
            joined(BadgeKind::Local, "main", &["origin/main"]),
            badge(BadgeKind::Remote, "fork/HEAD"),
            badge(BadgeKind::Tag, "v1"),
        ]
    );
}

fn skipped(name: &str, error: &str) -> SkippedBranch {
    SkippedBranch {
        name: name.to_owned(),
        error: error.to_owned(),
    }
}

#[test]
fn skipped_tips_name_their_branches_and_broken_branches_join_them() {
    let mut listing = listing();
    listing.broken = vec![
        BrokenRef {
            full_name: "refs/remotes/origin/gone".to_owned(),
            error: "missing".to_owned(),
        },
        BrokenRef {
            full_name: "refs/tags/v0".to_owned(),
            error: "missing".to_owned(),
        },
    ];
    let tip = SkippedTip {
        oid: oid(3),
        error: "is a blob".to_owned(),
    };
    assert_eq!(
        skipped_branches(
            &listing,
            &head(Some(1)),
            &RefTreeState::default(),
            std::slice::from_ref(&tip)
        ),
        [
            skipped("origin/fix", "is a blob"),
            skipped("origin/gone", "missing")
        ],
        "tags are not walked, so a broken tag is not named"
    );
    assert_eq!(
        skipped_branches(&listing, &head(Some(1)), &RefTreeState::default(), &[]).len(),
        1
    );
    let mut state = RefTreeState::default();
    state.toggle_hidden("Remotes/origin/gone");
    state.toggle_hidden("Remotes/origin/fix");
    assert_eq!(
        skipped_branches(&listing, &head(Some(1)), &state, &[tip]),
        [],
        "a hidden branch is not walked, so it is not named"
    );
}

#[test]
fn a_skipped_detached_head_is_named_head() {
    let detached = Head {
        ref_name: None,
        target: Some(oid(9)),
        exact_ref_name: true,
    };
    let tip = SkippedTip {
        oid: oid(9),
        error: "missing".to_owned(),
    };
    assert_eq!(
        skipped_branches(
            &listing(),
            &detached,
            &RefTreeState::default(),
            std::slice::from_ref(&tip)
        ),
        [skipped("HEAD", "missing")]
    );
    assert_eq!(
        skipped_branches(&listing(), &head(Some(9)), &RefTreeState::default(), &[tip]),
        [],
        "on a branch, HEAD is named by that branch"
    );
}

#[test]
fn the_skipped_label_names_one_branch_with_why_and_caps_many() {
    assert_eq!(skipped_branches_label(&[]), None);
    assert_eq!(
        skipped_branches_label(&[skipped("origin/x", "object is a blob")]).as_deref(),
        Some("Skipped branch origin/x: object is a blob")
    );
    let two = [skipped("a", "e"), skipped("b", "e")];
    assert_eq!(
        skipped_branches_label(&two).as_deref(),
        Some("Skipped 2 branches that are not readable commits: a, b")
    );
    let five: Vec<SkippedBranch> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|name| skipped(name, "e"))
        .collect();
    assert_eq!(
        skipped_branches_label(&five).as_deref(),
        Some("Skipped 5 branches that are not readable commits: a, b, c, and 2 more")
    );
}
