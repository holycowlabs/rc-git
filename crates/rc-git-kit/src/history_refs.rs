//! What the all-branches History walks and what each History row is labelled with: the tips
//! of every branch the sidebar ref tree shows, and the refs that point at each commit. Pure:
//! both read the listing already loaded, never git data.

use std::collections::HashMap;

use rc_git_core::{Head, Oid, RefEntry, RefKind, RefListing, SkippedTip};

use crate::natural_sort;
use crate::ref_filter::SECTION_ORDER;
use crate::ref_tree::{RefTreeState, ref_key};

/// What a History row badge stands for, in the order a row shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BadgeKind {
    /// The commit `HEAD` resolves to.
    Head,
    /// A local branch.
    Local,
    /// A remote-tracking branch.
    Remote,
    /// A tag.
    Tag,
}

/// One label before a History row's subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefBadge {
    /// What the badge stands for.
    pub kind: BadgeKind,
    /// The text it shows: `HEAD` or the ref's short name.
    pub label: String,
}

/// The tips the all-branches History walks: every local and remote branch `state` does not
/// hide, plus `HEAD` (also when detached or when every branch is hidden). Tags and other refs
/// are not walked. Sorted and deduplicated, so the set is a stable cache key.
#[must_use]
pub fn history_tips(listing: &RefListing, head: &Head, state: &RefTreeState) -> Vec<Oid> {
    let mut tips: Vec<Oid> = listing
        .refs
        .iter()
        .filter(|entry| matches!(entry.kind, RefKind::LocalBranch | RefKind::RemoteBranch))
        .filter(|entry| !is_hidden(entry, state))
        .map(|entry| entry.target)
        .chain(head.target)
        .collect();
    tips.sort_unstable();
    tips.dedup();
    tips
}

/// The badges of every commit some ref points at, keyed by that commit: `HEAD`, then local
/// branches, remote branches and tags, each kind in natural order. Other refs get none. With
/// `hiding`, a ref the tree hides gets none either.
#[must_use]
pub fn ref_badges(
    listing: &RefListing,
    head: &Head,
    hiding: Option<&RefTreeState>,
) -> HashMap<Oid, Vec<RefBadge>> {
    let mut entries: Vec<(&RefEntry, BadgeKind)> = listing
        .refs
        .iter()
        .filter_map(|entry| Some((entry, badge_kind(entry.kind)?)))
        .filter(|(entry, _)| hiding.is_none_or(|state| !is_hidden(entry, state)))
        .collect();
    entries.sort_by(|(a, a_kind), (b, b_kind)| {
        a_kind
            .cmp(b_kind)
            .then_with(|| natural_sort::compare(&a.short_name, &b.short_name))
    });
    let mut badges: HashMap<Oid, Vec<RefBadge>> = HashMap::new();
    if let Some(target) = head.target {
        badges.entry(target).or_default().push(RefBadge {
            kind: BadgeKind::Head,
            label: "HEAD".to_owned(),
        });
    }
    for (entry, kind) in entries {
        badges.entry(entry.target).or_default().push(RefBadge {
            kind,
            label: entry.short_name.clone(),
        });
    }
    badges
}

/// A branch the all-branches History could not walk, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedBranch {
    /// The branch's short name, or `HEAD` for a detached `HEAD`.
    pub name: String,
    /// Why it was left out.
    pub error: String,
}

/// The branches the all-branches History leaves out, in natural order: every local or remote
/// branch the listing could not resolve, and every branch (or detached `HEAD`) at a tip the
/// walk `skipped`. Branches `state` hides are not named, since History does not walk them.
#[must_use]
pub fn skipped_branches(
    listing: &RefListing,
    head: &Head,
    state: &RefTreeState,
    skipped: &[SkippedTip],
) -> Vec<SkippedBranch> {
    let mut branches: Vec<SkippedBranch> = listing
        .broken
        .iter()
        .filter_map(|broken| {
            let (kind, name) = if let Some(name) = broken.full_name.strip_prefix("refs/heads/") {
                (RefKind::LocalBranch, name)
            } else {
                (
                    RefKind::RemoteBranch,
                    broken.full_name.strip_prefix("refs/remotes/")?,
                )
            };
            if hides_name(kind, name, state) {
                return None;
            }
            Some(SkippedBranch {
                name: name.to_owned(),
                error: broken.error.clone(),
            })
        })
        .collect();
    for tip in skipped {
        let named = listing.refs.iter().filter(|entry| {
            entry.target == tip.oid
                && matches!(entry.kind, RefKind::LocalBranch | RefKind::RemoteBranch)
                && !is_hidden(entry, state)
        });
        branches.extend(named.map(|entry| SkippedBranch {
            name: entry.short_name.clone(),
            error: tip.error.clone(),
        }));
        if head.ref_name.is_none() && head.target == Some(tip.oid) {
            branches.push(SkippedBranch {
                name: "HEAD".to_owned(),
                error: tip.error.clone(),
            });
        }
    }
    branches.sort_by(|a, b| natural_sort::compare(&a.name, &b.name));
    branches.dedup_by(|a, b| a.name == b.name);
    branches
}

fn badge_kind(kind: RefKind) -> Option<BadgeKind> {
    match kind {
        RefKind::LocalBranch => Some(BadgeKind::Local),
        RefKind::RemoteBranch => Some(BadgeKind::Remote),
        RefKind::Tag => Some(BadgeKind::Tag),
        RefKind::Other => None,
    }
}

fn is_hidden(entry: &RefEntry, state: &RefTreeState) -> bool {
    SECTION_ORDER
        .iter()
        .find(|(_, kind)| *kind == entry.kind)
        .is_some_and(|(title, _)| state.hides(&ref_key(title, entry)))
}

fn hides_name(kind: RefKind, short_name: &str, state: &RefTreeState) -> bool {
    SECTION_ORDER
        .iter()
        .find(|(_, section)| *section == kind)
        .is_some_and(|(title, _)| state.hides(&format!("{title}/{short_name}")))
}
