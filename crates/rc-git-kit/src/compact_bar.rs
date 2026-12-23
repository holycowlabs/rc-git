//! The compact layout's toolbar: its labeled Fetch, Pull, Push and Stash buttons and whether each
//! can run, the Branch button's starting point, and the repository and branch in its middle.
//! Every button runs a request another surface already sends, so availability comes from the
//! same sources: [`SyncAvailability`] for the remote actions, the commit box for Stash.

use rc_git_core::{Head, RefEntry, RefKind};
use rc_git_guard::actions::UpstreamStatus;

use crate::sync::{SyncAvailability, pull_title, push_title};

/// What a labeled toolbar button asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarAction {
    /// Fetch, as Repository ▸ Fetch.
    Fetch,
    /// Pull, as Repository ▸ Pull.
    Pull,
    /// Push, as Repository ▸ Push.
    Push,
    /// Stash the ticked changes, as the commit box's Stash.
    Stash,
}

/// One labeled toolbar button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarButton {
    /// What a click asks for.
    pub action: BarAction,
    /// The label beside the icon; it never changes, so the bar keeps its width.
    pub label: &'static str,
    /// The badge after the label: commits to pull or push from the last status; 0 hides it.
    pub count: usize,
    /// The tooltip, which spells the count out ("Pull 3 Commits").
    pub tooltip: String,
    /// Whether a click runs now.
    pub enabled: bool,
}

/// The leading buttons, in order: Fetch, Pull and Push as the sync controls allow them
/// (`None` before the window has a sync model), then Stash when the commit box's Stash runs.
#[must_use]
pub fn leading_buttons(
    availability: Option<&SyncAvailability>,
    status: Option<&UpstreamStatus>,
    can_stash: bool,
) -> [BarButton; 4] {
    let can = |pick: fn(&SyncAvailability) -> bool| availability.is_some_and(pick);
    let (ahead, behind) = status.map_or((0, 0), |status| (status.ahead, status.behind));
    [
        BarButton {
            action: BarAction::Fetch,
            label: "Fetch",
            count: 0,
            tooltip: "Fetch".to_owned(),
            enabled: can(|a| a.can_fetch),
        },
        BarButton {
            action: BarAction::Pull,
            label: "Pull",
            count: behind,
            tooltip: pull_title(status),
            enabled: can(|a| a.can_pull),
        },
        BarButton {
            action: BarAction::Push,
            label: "Push",
            count: ahead,
            tooltip: push_title(status),
            enabled: can(|a| a.can_push),
        },
        BarButton {
            action: BarAction::Stash,
            label: "Stash",
            count: 0,
            tooltip: "Stash".to_owned(),
            enabled: can_stash,
        },
    ]
}

/// The local branch `HEAD` is on, which the Branch button creates a new branch from; `None`
/// when `HEAD` is detached or unborn, or its name is not exact.
#[must_use]
pub fn branch_base<'a>(refs: &'a [RefEntry], head: Option<&Head>) -> Option<&'a RefEntry> {
    let head = head.filter(|head| head.exact_ref_name)?;
    let name = head.ref_name.as_deref()?;
    refs.iter().find(|entry| {
        entry.kind == RefKind::LocalBranch && entry.exact_name && entry.full_name == name
    })
}

/// The toolbar's middle: the repository's folder name, then the branch `HEAD` is on or
/// `detached at 1a2b3c4`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarTitle {
    /// The repository's folder name.
    pub repository: String,
    /// The branch line, as the worktree status block writes it.
    pub branch: String,
}

impl BarTitle {
    /// The title for the repository opened at `tab_path`.
    #[must_use]
    pub fn new(tab_path: &str, head: Option<&Head>) -> Self {
        Self {
            repository: repository_name(tab_path).to_owned(),
            branch: crate::worktree_status::branch_line(head),
        }
    }
}

/// The last component of `tab_path`, which names the window's tab.
#[must_use]
pub fn repository_name(tab_path: &str) -> &str {
    tab_path
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(tab_path)
}
