//! The worktree status block at the top of the sidebar in the compact layout: which folder,
//! which branch, how far the branch is from its upstream and from the remote's mainline, and
//! how many files changed on disk.
//!
//! [`WorktreeStatusModel`] keeps the comparisons the Local Changes page lists: `HEAD` against
//! its upstream, and against the remote-tracking ref of the mainline branch. It reads only
//! while the compact layout is on, and only when one of the two commits moved. [`WorktreeStatus`]
//! turns that, the sync model's upstream status and the change list's last count into the text
//! the block shows.

use std::path::Path;
use std::sync::Arc;

use gpui::{Context, Entity, Subscription, Task};
use rc_git_core::{AheadBehind, CommitSummary, Head, Oid, RefEntry, RefKind};
use rc_git_guard::actions::UpstreamStatus;

use crate::back_forward::ContentMode;
use crate::blocking::blocking;
use crate::branch_banner::{BranchBanner, Symbol};
use crate::browser::{BrowserEvent, BrowserModel};
use crate::dates::format_list_date_time;
use crate::history_text::short_hash;
use crate::repository::RepositoryReading;
use crate::sync::{SyncEvent, SyncModel};

/// Commits one ahead/behind count reads at most. Past it the count shows as a floor (`999+`)
/// rather than walking a long history for a number nobody reads exactly.
pub const AHEAD_BEHIND_SCAN: usize = 10_000;

/// Commits each comparison lists for the Local Changes page, newest first.
pub const LIST_LIMIT: usize = 50;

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
    /// The other ref's short name: `origin/main`.
    pub name: String,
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
            name: short_ref(&status.upstream_ref).to_owned(),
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
                name: mainline.short_name.clone(),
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

/// The label of the shortcut row that opens Changes.
pub const LOCAL_CHANGES: &str = "Local Changes";
/// The label of the shortcut row that opens History.
pub const ALL_COMMITS: &str = "All Commits";
/// The label of the shortcut row that opens Files.
pub const FILES: &str = "Files";

/// One of the rows under the worktree status block that switch the window's mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeShortcut {
    /// The mode a click shows.
    pub mode: ContentMode,
    /// What the row says.
    pub label: &'static str,
    /// The changed-file count beside Local Changes, `None` on the other rows.
    pub count: Option<String>,
    /// Whether the count is the current state of disk; a stale one shows muted.
    pub count_current: bool,
    /// Whether the window shows this row's mode now.
    pub active: bool,
}

/// The shortcut rows, top to bottom, with `active` the row that holds the sidebar's one
/// selection: the window's mode, or `None` while a ref row below holds it. `status` is the
/// worktree status block; without one (a bare repository) there is no Local Changes row.
#[must_use]
pub fn mode_shortcuts(
    status: Option<&WorktreeStatus>,
    active: Option<ContentMode>,
) -> Vec<ModeShortcut> {
    let row = |mode, label| ModeShortcut {
        mode,
        label,
        count: None,
        count_current: false,
        active: Some(mode) == active,
    };
    let changes = status.map(|status| ModeShortcut {
        count: Some(status.changes.clone()),
        count_current: status.changes_current,
        ..row(ContentMode::Changes, LOCAL_CHANGES)
    });
    changes
        .into_iter()
        .chain([
            row(ContentMode::History, ALL_COMMITS),
            row(ContentMode::Files, FILES),
        ])
        .collect()
}

pub(crate) fn branch_line(head: Option<&Head>) -> String {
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

/// What the Local Changes header line names the upstream comparison by.
pub const UPSTREAM: &str = "upstream";

/// One comparison on the Local Changes header line: `↑2 ↓0` and what `HEAD` is compared with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderComparison {
    /// `↑2 ↓0`.
    pub counts: String,
    /// [`UPSTREAM`] for the upstream, the mainline's short name (`origin/main`) for it.
    pub against: String,
}

/// The Local Changes header line after the branch: the upstream comparison, then the
/// mainline's, each only when the sidebar block shows it.
#[must_use]
pub fn header_comparisons(status: &WorktreeStatus) -> Vec<HeaderComparison> {
    let counts = |row: &StatusRow| format!("\u{2191}{} \u{2193}{}", row.ahead, row.behind);
    let upstream = status.upstream.as_ref().map(|row| HeaderComparison {
        counts: counts(row),
        against: UPSTREAM.to_owned(),
    });
    let mainline = status.mainline.as_ref().map(|row| HeaderComparison {
        counts: counts(row),
        against: row.name.clone(),
    });
    upstream.into_iter().chain(mainline).collect()
}

/// The tooltip of the branch row `HEAD` is on: one line per comparison, `vs origin/main ↑2 ↓0`,
/// upstream first; `None` when there is nothing to compare with.
#[must_use]
pub fn branch_tooltip(status: &WorktreeStatus) -> Option<String> {
    let lines: Vec<String> = [&status.upstream, &status.mainline]
        .into_iter()
        .flatten()
        .map(|row| format!("{} \u{2191}{} \u{2193}{}", row.label, row.ahead, row.behind))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// A Local Changes section's heading: `Not pushed (2)`.
#[must_use]
pub fn not_pushed_title(count: usize, complete: bool) -> String {
    format!("Not pushed ({})", count_text(count, complete))
}

/// A Local Changes section's heading: `Not pulled from origin/main (1)`.
#[must_use]
pub fn not_pulled_title(short_name: &str, count: usize, complete: bool) -> String {
    format!(
        "Not pulled from {short_name} ({})",
        count_text(count, complete)
    )
}

/// The comparisons whose unpulled commits the Local Changes page lists, in order: the
/// upstream's, then the mainline's. The upstream's is left out when it is the mainline's ref,
/// so no commit is listed twice.
#[must_use]
pub fn not_pulled_from<'a>(
    upstream: Option<&'a Comparison>,
    mainline: Option<&'a Comparison>,
) -> [Option<&'a Comparison>; 2] {
    let upstream = upstream.filter(|upstream| {
        mainline.is_none_or(|mainline| mainline.full_name != upstream.full_name)
    });
    [upstream, mainline]
}

/// The line under a section that lists `shown` of `total` commits: `and 12 more`, or
/// `12+ more` when the walk stopped before the end; `None` when every commit is listed.
#[must_use]
pub fn more_label(shown: usize, total: usize, complete: bool) -> Option<String> {
    let more = total.saturating_sub(shown);
    match (more, complete) {
        (0, true) => None,
        (more, true) => Some(format!("and {more} more")),
        (more, false) => Some(format!("{more}+ more")),
    }
}

/// One commit row of a Local Changes section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitLine {
    /// The subject.
    pub title: String,
    /// The author's name.
    pub author: String,
    /// The short hash.
    pub short_hash: String,
    /// The author date as the history list shows it.
    pub date: String,
}

impl CommitLine {
    /// The row of `commit`, its date shown at the UTC offset `offset_at` gives for it.
    #[must_use]
    pub fn new(commit: &CommitSummary, offset_at: impl Fn(i64) -> i32) -> Self {
        Self {
            title: commit.title.clone(),
            author: commit.author_name.clone(),
            short_hash: short_hash(&commit.oid),
            date: format_list_date_time(commit.author_time, offset_at(commit.author_time)),
        }
    }
}

#[derive(Default)]
struct Slot {
    /// The `(head, tip)` of the read in flight or landed: when neither moved, nothing reads.
    wanted: Option<(Oid, Oid)>,
    comparison: Option<Comparison>,
    generation: u64,
}

impl Slot {
    fn clear(&mut self) -> bool {
        self.generation += 1;
        self.wanted = None;
        self.comparison.take().is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Upstream,
    Mainline,
}

/// The comparisons of one window's `HEAD` with its upstream and with the mainline's
/// tracking ref, each re-read when one of its two commits moves, and only while the Compact
/// layout is on. One walk per comparison serves both the counts and the commit lists.
pub struct WorktreeStatusModel {
    browser: Entity<BrowserModel>,
    sync: Option<Entity<SyncModel>>,
    enabled: bool,
    /// The repository the cached answers below belong to; another one resets them.
    repository: Option<Arc<dyn RepositoryReading>>,
    mainline_name: Option<String>,
    /// Whether `mainline_name` holds an answer, so a repository that names no mainline is not
    /// re-read on every refresh.
    default_branch_read: bool,
    default_branch_generation: u64,
    upstream: Slot,
    mainline: Slot,
    error: Option<String>,
    subscriptions: Vec<Subscription>,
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
            sync: None,
            enabled: false,
            repository: None,
            mainline_name: None,
            default_branch_read: false,
            default_branch_generation: 0,
            upstream: Slot::default(),
            mainline: Slot::default(),
            error: None,
            subscriptions: vec![subscription],
        }
    }

    /// Takes the upstream from `sync`'s status reads, and refreshes when one lands.
    pub fn set_sync(&mut self, sync: Entity<SyncModel>, cx: &mut Context<Self>) {
        self.subscriptions
            .push(cx.subscribe(&sync, |model, _, event: &SyncEvent, cx| {
                if *event == SyncEvent::StatusChanged {
                    model.refresh(cx).detach();
                }
            }));
        self.sync = Some(sync);
        self.refresh(cx).detach();
    }

    /// The last mainline comparison; `None` while off, before the first read, and when the
    /// repository has no mainline to compare with.
    #[must_use]
    pub fn mainline(&self) -> Option<&Comparison> {
        self.mainline.comparison.as_ref()
    }

    /// The last upstream comparison; `None` while off, before the first read, and without a
    /// published upstream.
    #[must_use]
    pub fn upstream(&self) -> Option<&Comparison> {
        self.upstream.comparison.as_ref()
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
        self.default_branch_generation += 1;
        self.upstream.clear();
        self.mainline.clear();
        self.error = None;
        cx.notify();
        Task::ready(())
    }

    /// Re-reads each comparison whose `HEAD` or other tip moved since its last read. Reads
    /// nothing while off.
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
            self.upstream.clear();
            self.mainline.clear();
        }
        if !self.default_branch_read {
            return self.read_default_branch(repository, cx);
        }
        let upstream = self.read(Side::Upstream, Arc::clone(&repository), cx);
        let mainline = self.read(Side::Mainline, repository, cx);
        cx.spawn(async move |_, _| {
            upstream.await;
            mainline.await;
        })
    }

    fn slot(&mut self, side: Side) -> &mut Slot {
        match side {
            Side::Upstream => &mut self.upstream,
            Side::Mainline => &mut self.mainline,
        }
    }

    fn read(
        &mut self,
        side: Side,
        repository: Arc<dyn RepositoryReading>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let target = match side {
            Side::Upstream => self.upstream_target(cx),
            Side::Mainline => self.mainline_target(cx),
        };
        let Some((head, tip)) = target else {
            if self.slot(side).clear() {
                cx.notify();
            }
            return Task::ready(());
        };
        let key = (head, tip.target);
        let slot = self.slot(side);
        if slot.wanted == Some(key) {
            return Task::ready(());
        }
        slot.wanted = Some(key);
        slot.generation += 1;
        let generation = slot.generation;
        let read = blocking(cx.background_executor(), move || {
            repository.ahead_behind(head, tip.target, LIST_LIMIT, AHEAD_BEHIND_SCAN)
        });
        cx.spawn(async move |this, cx| {
            let counts = read.await;
            let _ = this.update(cx, |model, cx| {
                let slot = model.slot(side);
                if generation != slot.generation {
                    return;
                }
                let error = match counts {
                    Ok(counts) => {
                        slot.comparison = Some(Comparison {
                            full_name: tip.full_name,
                            short_name: tip.short_name,
                            head,
                            tip: tip.target,
                            counts,
                        });
                        None
                    }
                    Err(error) => {
                        slot.wanted = None;
                        slot.comparison = None;
                        Some(error.to_string())
                    }
                };
                model.error = error;
                cx.notify();
            });
        })
    }

    fn mainline_target(&self, cx: &gpui::App) -> Option<(Oid, RefEntry)> {
        let name = self.mainline_name.as_deref()?;
        let browser = self.browser.read(cx);
        let head = browser.head()?;
        if head.ref_name.as_deref() == Some(&format!("refs/heads/{name}")) {
            return None;
        }
        let tip = mainline_ref(&browser.refs().refs, name)?;
        Some((head.target?, tip.clone()))
    }

    fn upstream_target(&self, cx: &gpui::App) -> Option<(Oid, RefEntry)> {
        let status = self.sync.as_ref()?.read(cx).remote_status()?;
        if !status.has_upstream || !status.published || status.upstream_ref.is_empty() {
            return None;
        }
        let browser = self.browser.read(cx);
        let tip = browser
            .refs()
            .refs
            .iter()
            .find(|entry| entry.full_name == status.upstream_ref)?;
        Some((browser.head()?.target?, tip.clone()))
    }

    fn read_default_branch(
        &mut self,
        repository: Arc<dyn RepositoryReading>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        self.default_branch_generation += 1;
        let generation = self.default_branch_generation;
        let read = blocking(cx.background_executor(), move || {
            repository.default_branch()
        });
        cx.spawn(async move |this, cx| {
            let branch = read.await;
            let next = this.update(cx, |model, cx| {
                if generation != model.default_branch_generation {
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
