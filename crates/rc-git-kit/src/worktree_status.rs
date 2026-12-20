//! The worktree status block at the top of the sidebar in the Fork layout: which folder,
//! which branch, how far the branch is from its upstream and from the remote's mainline, and
//! how many files changed on disk.
//!
//! [`WorktreeStatusModel`] keeps the one comparison no other model reads: `HEAD` against the
//! remote-tracking ref of the mainline branch. It reads only while the Fork layout is on, and
//! only when one of the two commits moved. [`WorktreeStatus`] turns that, the sync model's
//! upstream status and the change list's last count into the text the block shows.

use std::path::Path;
use std::sync::Arc;

use gpui::{Context, Entity, Subscription, Task};
use rc_git_core::{AheadBehind, Head, Oid, RefEntry, RefKind};
use rc_git_guard::actions::UpstreamStatus;

use crate::blocking::blocking;
use crate::branch_banner::{BranchBanner, Symbol};
use crate::browser::{BrowserEvent, BrowserModel};
use crate::repository::RepositoryReading;

/// Commits one ahead/behind count reads at most. Past it the count shows as a floor (`999+`)
/// rather than walking a long history for a number nobody reads exactly.
pub const AHEAD_BEHIND_SCAN: usize = 10_000;

/// What a count reads as when nothing is known yet.
pub const UNKNOWN_COUNT: &str = "-";

/// A count as the block shows it: `2`, or `10000+` when the walk stopped before the end and
/// the number is a floor.
#[must_use]
pub fn count_text(count: usize, complete: bool) -> String {
    if complete {
        count.to_string()
    } else {
        format!("{count}+")
    }
}

/// The remote-tracking ref of the branch `name`: `origin/<name>` first, else the first other
/// remote's.
#[must_use]
pub fn mainline_ref<'a>(refs: &'a [RefEntry], name: &str) -> Option<&'a RefEntry> {
    let tracking = |entry: &&RefEntry| {
        entry.kind == RefKind::RemoteBranch
            && entry
                .short_name
                .split_once('/')
                .is_some_and(|(_, branch)| branch == name)
    };
    let origin = format!("refs/remotes/origin/{name}");
    refs.iter()
        .find(|entry| entry.full_name == origin)
        .or_else(|| refs.iter().find(tracking))
}

/// One comparison of `HEAD` with another ref's tip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// The other ref's full name, e.g. `refs/remotes/origin/main`.
    pub full_name: String,
    /// The other ref's short name, e.g. `origin/main`.
    pub short_name: String,
    /// The `HEAD` commit compared.
    pub head: Oid,
    /// The other ref's tip compared.
    pub tip: Oid,
    /// What the bounded walk counted: `ahead` is on `HEAD` only, `behind` on the tip only.
    pub counts: AheadBehind,
}

/// The last change-list scan, as far as the block needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalChanges {
    /// No scan has finished yet.
    Unknown,
    /// The last scan's count.
    Counted {
        /// Changed paths listed.
        count: usize,
        /// Whether the scan covered the whole working tree.
        complete: bool,
        /// Whether disk may have changed since: the list scans only while it is on screen.
        current: bool,
    },
}

/// What the block is built from.
#[derive(Debug, Clone, Copy)]
pub struct WorktreeInputs<'a> {
    /// The working directory; `None` for a bare repository, which shows no block.
    pub work_dir: Option<&'a Path>,
    /// Whether the working directory is a linked worktree.
    pub linked: bool,
    /// `HEAD` as last read.
    pub head: Option<&'a Head>,
    /// The sync model's last upstream status.
    pub upstream: Option<&'a UpstreamStatus>,
    /// The last mainline comparison.
    pub mainline: Option<&'a Comparison>,
    /// The change list's last count.
    pub changes: LocalChanges,
}

/// One `vs origin/main` row: the other ref and both counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusRow {
    /// `vs origin/main`.
    pub label: String,
    /// Commits on `HEAD` the other ref lacks.
    pub ahead: String,
    /// Commits on the other ref `HEAD` lacks.
    pub behind: String,
}

/// The block's text, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeStatus {
    /// The working directory's folder name.
    pub folder: String,
    /// Whether to tag the folder as a linked worktree.
    pub linked: bool,
    /// The branch `HEAD` is on, or `detached at 1a2b3c4`.
    pub branch: String,
    /// `HEAD` against its upstream; `None` without a published upstream.
    pub upstream: Option<StatusRow>,
    /// `HEAD` against the mainline's tracking ref; `None` without one, on the mainline
    /// branch itself, or when it is the upstream row already.
    pub mainline: Option<StatusRow>,
    /// The changed-file count, or [`UNKNOWN_COUNT`].
    pub changes: String,
    /// Whether the count is the current state of disk; a stale one shows muted.
    pub changes_current: bool,
}

impl WorktreeStatus {
    /// The block for `inputs`; `None` for a bare repository.
    #[must_use]
    pub fn new(inputs: &WorktreeInputs<'_>) -> Option<Self> {
        let work_dir = inputs.work_dir?;
        let folder = work_dir.file_name().map_or_else(
            || work_dir.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let upstream = inputs
            .upstream
            .filter(|status| status.has_upstream && status.published)
            .filter(|status| !status.upstream_ref.is_empty());
        let upstream_row = upstream.map(|status| StatusRow {
            label: format!("vs {}", short_ref(&status.upstream_ref)),
            ahead: status.ahead.to_string(),
            behind: status.behind.to_string(),
        });
        let mainline_row = inputs
            .mainline
            .filter(|mainline| {
                upstream.is_none_or(|status| status.upstream_ref != mainline.full_name)
            })
            .map(|mainline| StatusRow {
                label: format!("vs {}", mainline.short_name),
                ahead: count_text(mainline.counts.ahead, mainline.counts.complete),
                behind: count_text(mainline.counts.behind, mainline.counts.complete),
            });
        let (changes, changes_current) = match inputs.changes {
            LocalChanges::Unknown => (UNKNOWN_COUNT.to_owned(), false),
            LocalChanges::Counted {
                count,
                complete,
                current,
            } => (count_text(count, complete), current),
        };
        Some(Self {
            folder,
            linked: inputs.linked,
            branch: branch_line(inputs.head),
            upstream: upstream_row,
            mainline: mainline_row,
            changes,
            changes_current,
        })
    }
}

fn branch_line(head: Option<&Head>) -> String {
    let banner = BranchBanner::checked_out(head);
    match (banner.symbol, banner.detail) {
        (Symbol::Detached, Some(short)) => format!("detached at {short}"),
        _ => banner.title,
    }
}

fn short_ref(full_name: &str) -> &str {
    full_name
        .strip_prefix("refs/remotes/")
        .or_else(|| full_name.strip_prefix("refs/heads/"))
        .unwrap_or(full_name)
}

/// The mainline comparison of one window, re-read when `HEAD` or the mainline's tracking ref
/// moves, and only while the Fork layout is on.
pub struct WorktreeStatusModel {
    browser: Entity<BrowserModel>,
    enabled: bool,
    /// The repository the cached answers below belong to; another one resets them.
    repository: Option<Arc<dyn RepositoryReading>>,
    mainline_name: Option<String>,
    /// Whether `mainline_name` holds an answer, so a repository that names no mainline is not
    /// re-read on every refresh.
    default_branch_read: bool,
    /// The `(head, tip)` of the read in flight or landed: when neither moved, nothing reads.
    wanted: Option<(Oid, Oid)>,
    mainline: Option<Comparison>,
    error: Option<String>,
    generation: u64,
    _browser_events: Subscription,
}

impl WorktreeStatusModel {
    /// A model over `browser`'s repository, refs and `HEAD`; off until
    /// [`Self::set_enabled`].
    pub fn new(browser: Entity<BrowserModel>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&browser, |model, _, event: &BrowserEvent, cx| {
            if *event == BrowserEvent::RefsChanged {
                model.refresh(cx).detach();
            }
        });
        Self {
            browser,
            enabled: false,
            repository: None,
            mainline_name: None,
            default_branch_read: false,
            wanted: None,
            mainline: None,
            error: None,
            generation: 0,
            _browser_events: subscription,
        }
    }

    /// The last mainline comparison; `None` while off, before the first read, and when the
    /// repository has no mainline to compare with.
    #[must_use]
    pub fn mainline(&self) -> Option<&Comparison> {
        self.mainline.as_ref()
    }

    /// Why the last read failed, `None` after a successful one.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the model reads at all.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Turns reading on, which refreshes now, or off, which drops what was read and any read
    /// in flight.
    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) -> Task<()> {
        if enabled == self.enabled {
            return Task::ready(());
        }
        self.enabled = enabled;
        if enabled {
            return self.refresh(cx);
        }
        self.generation += 1;
        self.wanted = None;
        self.mainline = None;
        self.error = None;
        cx.notify();
        Task::ready(())
    }

    /// Re-reads the comparison when `HEAD` or the mainline's tracking ref moved since the last
    /// read. Reads nothing while off.
    pub fn refresh(&mut self, cx: &mut Context<Self>) -> Task<()> {
        if !self.enabled {
            return Task::ready(());
        }
        let Some(repository) = self.browser.read(cx).repository().cloned() else {
            return Task::ready(());
        };
        if !self
            .repository
            .as_ref()
            .is_some_and(|known| Arc::ptr_eq(known, &repository))
        {
            self.repository = Some(Arc::clone(&repository));
            self.mainline_name = None;
            self.default_branch_read = false;
            self.wanted = None;
            self.mainline = None;
        }
        if !self.default_branch_read {
            return self.read_default_branch(repository, cx);
        }
        let Some((head, tip)) = self.target(cx) else {
            self.generation += 1;
            self.wanted = None;
            if self.mainline.take().is_some() {
                cx.notify();
            }
            return Task::ready(());
        };
        let key = (head, tip.target);
        if self.wanted == Some(key) {
            return Task::ready(());
        }
        self.wanted = Some(key);
        self.generation += 1;
        let generation = self.generation;
        let read = blocking(cx.background_executor(), move || {
            repository.ahead_behind(head, tip.target, 0, AHEAD_BEHIND_SCAN)
        });
        cx.spawn(async move |this, cx| {
            let counts = read.await;
            let _ = this.update(cx, |model, cx| {
                if generation != model.generation {
                    return;
                }
                match counts {
                    Ok(counts) => {
                        model.mainline = Some(Comparison {
                            full_name: tip.full_name,
                            short_name: tip.short_name,
                            head,
                            tip: tip.target,
                            counts,
                        });
                        model.error = None;
                    }
                    Err(error) => {
                        model.wanted = None;
                        model.mainline = None;
                        model.error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
    }

    fn target(&self, cx: &gpui::App) -> Option<(Oid, RefEntry)> {
        let name = self.mainline_name.as_deref()?;
        let browser = self.browser.read(cx);
        let head = browser.head()?;
        if head.ref_name.as_deref() == Some(&format!("refs/heads/{name}")) {
            return None;
        }
        let tip = mainline_ref(&browser.refs().refs, name)?;
        Some((head.target?, tip.clone()))
    }

    fn read_default_branch(
        &mut self,
        repository: Arc<dyn RepositoryReading>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        self.generation += 1;
        let generation = self.generation;
        let read = blocking(cx.background_executor(), move || {
            repository.default_branch()
        });
        cx.spawn(async move |this, cx| {
            let branch = read.await;
            let next = this.update(cx, |model, cx| {
                if generation != model.generation {
                    return Task::ready(());
                }
                match branch {
                    Ok(branch) => {
                        model.mainline_name = branch.map(|branch| branch.name);
                        model.default_branch_read = true;
                        model.error = None;
                        model.refresh(cx)
                    }
                    Err(error) => {
                        model.error = Some(error.to_string());
                        cx.notify();
                        Task::ready(())
                    }
                }
            });
            if let Ok(next) = next {
                next.await;
            }
        })
    }
}
