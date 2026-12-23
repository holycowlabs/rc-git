//! The ahead/behind counts the compact layout shows beside each local branch in the sidebar's
//! ref tree: `2↑` for commits the branch has that its upstream lacks, `1↓` the other way.
//!
//! [`BranchCountsModel`] reads only the branches the tree has on screen, one bounded walk per
//! branch on a background thread, and keeps each answer keyed on the two commits compared, so
//! a branch is walked again only when one of its two tips moved. It reads nothing while the
//! compact layout is off.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{Context, Entity, Subscription, Task};
use rc_git_core::{AheadBehind, Oid, RefEntry, RefKind};

use crate::blocking::blocking;
use crate::browser::{BrowserEvent, BrowserModel};
use crate::repository::RepositoryReading;
use crate::sync::{SyncEvent, SyncModel};

/// Commits one branch's walk reads at most; past it the counts show as a floor.
pub const BRANCH_SCAN: usize = 1_000;

/// The largest count shown as a number; a larger one reads `99+`.
pub const COUNT_CAP: usize = 99;

/// Answers kept before the ones for branches off screen are dropped.
pub const CACHE_LIMIT: usize = 512;

/// A branch row's counts, arrow first as everywhere else: `↑2`, `↓1`, `↑2 ↓1`; `None` when
/// the branch is level with its upstream. A count past [`COUNT_CAP`] reads `↑99+`, and one the
/// walk could not finish reads as a floor (`↑5+`).
#[must_use]
pub fn counts_label(counts: &AheadBehind) -> Option<String> {
    let side = |count: usize, arrow: char| {
        (count > 0).then(|| {
            if count > COUNT_CAP {
                format!("{arrow}{COUNT_CAP}+")
            } else if counts.complete {
                format!("{arrow}{count}")
            } else {
                format!("{arrow}{count}+")
            }
        })
    };
    let parts: Vec<String> = [
        side(counts.ahead, '\u{2191}'),
        side(counts.behind, '\u{2193}'),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Where each local branch's upstream is looked up: the checked-out branch's upstream as the
/// sync status names it, every other branch's remote-tracking ref of the same name,
/// `origin`'s first.
pub struct Upstreams<'a> {
    refs: HashMap<&'a str, &'a RefEntry>,
    same_name: HashMap<&'a str, &'a RefEntry>,
    head: Option<(&'a str, Option<&'a str>)>,
}

impl<'a> Upstreams<'a> {
    /// The lookup over `refs`. `head` is the checked-out branch's full name with its
    /// published upstream's full name, `None` for no published upstream; leave `head` out
    /// while the sync status is unknown.
    #[must_use]
    pub fn new(refs: &'a [RefEntry], head: Option<(&'a str, Option<&'a str>)>) -> Self {
        let mut same_name: HashMap<&str, &RefEntry> = HashMap::new();
        for entry in refs
            .iter()
            .filter(|entry| entry.kind == RefKind::RemoteBranch)
        {
            let Some((remote, branch)) = entry.short_name.split_once('/') else {
                continue;
            };
            if remote == "origin" || !same_name.contains_key(branch) {
                same_name.insert(branch, entry);
            }
        }
        Self {
            refs: refs
                .iter()
                .map(|entry| (entry.full_name.as_str(), entry))
                .collect(),
            same_name,
            head,
        }
    }

    /// The upstream of the local branch `branch`, `None` without one.
    #[must_use]
    pub fn of(&self, branch: &RefEntry) -> Option<&'a RefEntry> {
        if branch.kind != RefKind::LocalBranch {
            return None;
        }
        match self.head {
            Some((head, upstream)) if head == branch.full_name => {
                upstream.and_then(|name| self.refs.get(name).copied())
            }
            _ => self.same_name.get(branch.short_name.as_str()).copied(),
        }
    }
}

/// The counts beside the local branches the sidebar's ref tree shows.
pub struct BranchCountsModel {
    browser: Entity<BrowserModel>,
    sync: Option<Entity<SyncModel>>,
    enabled: bool,
    /// The repository the answers below belong to; another one resets them.
    repository: Option<Arc<dyn RepositoryReading>>,
    visible: Vec<String>,
    /// Every local branch with an upstream, paired again only when the refs or the sync
    /// status change, so a scroll only looks branches up.
    branch_pairs: HashMap<String, (Oid, Oid)>,
    pairs: HashMap<String, (Oid, Oid)>,
    counts: HashMap<(Oid, Oid), AheadBehind>,
    reading: HashSet<(Oid, Oid)>,
    generation: u64,
    error: Option<String>,
    subscriptions: Vec<Subscription>,
}

impl BranchCountsModel {
    /// A model over `browser`'s repository and refs; off until [`Self::set_enabled`].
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
            visible: Vec::new(),
            branch_pairs: HashMap::new(),
            pairs: HashMap::new(),
            counts: HashMap::new(),
            reading: HashSet::new(),
            generation: 0,
            error: None,
            subscriptions: vec![subscription],
        }
    }

    /// Takes the checked-out branch's upstream from `sync`'s status reads.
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

    /// Turns reading on, which refreshes now, or off, which drops every answer and any read
    /// in flight.
    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) -> Task<()> {
        if enabled == self.enabled {
            return Task::ready(());
        }
        self.enabled = enabled;
        if enabled {
            return self.refresh(cx);
        }
        self.reset();
        cx.notify();
        Task::ready(())
    }

    /// The local branches on screen now, by full name; reads the ones not known yet.
    pub fn set_visible(&mut self, branches: Vec<String>, cx: &mut Context<Self>) -> Task<()> {
        if branches == self.visible {
            return Task::ready(());
        }
        self.visible = branches;
        self.update(false, cx)
    }

    /// The label beside the local branch `full_name`, `None` while unknown, off screen, level
    /// with its upstream, or without one.
    #[must_use]
    pub fn label(&self, full_name: &str) -> Option<String> {
        let pair = self.pairs.get(full_name)?;
        counts_label(self.counts.get(pair)?)
    }

    /// Why the last read failed, `None` after a successful one.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn reset(&mut self) {
        self.generation += 1;
        self.branch_pairs.clear();
        self.pairs.clear();
        self.counts.clear();
        self.reading.clear();
        self.error = None;
    }

    /// Pairs every local branch with its upstream again and reads the visible pairs not known
    /// yet. Reads nothing while off.
    pub fn refresh(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.update(true, cx)
    }

    fn update(&mut self, mut rebuild: bool, cx: &mut Context<Self>) -> Task<()> {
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
            self.reset();
            rebuild = true;
        }
        if rebuild {
            self.branch_pairs = self.all_pairs(cx);
        }
        self.pairs = self
            .visible
            .iter()
            .filter_map(|name| Some((name.clone(), *self.branch_pairs.get(name)?)))
            .collect();
        cx.notify();
        if self.counts.len() > CACHE_LIMIT {
            let wanted: HashSet<_> = self.pairs.values().copied().collect();
            self.counts.retain(|pair, _| wanted.contains(pair));
        }
        let mut missing: Vec<(Oid, Oid)> = self
            .pairs
            .values()
            .filter(|pair| !self.counts.contains_key(pair) && !self.reading.contains(pair))
            .copied()
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if missing.is_empty() {
            return Task::ready(());
        }
        self.reading.extend(missing.iter().copied());
        let generation = self.generation;
        let read = blocking(cx.background_executor(), move || {
            missing
                .into_iter()
                .map(|(one, two)| {
                    (
                        (one, two),
                        repository.ahead_behind(one, two, 0, BRANCH_SCAN),
                    )
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let answers = read.await;
            let _ = this.update(cx, |model, cx| {
                if generation != model.generation {
                    return;
                }
                let mut failed = None;
                for (pair, answer) in answers {
                    model.reading.remove(&pair);
                    match answer {
                        Ok(counts) => {
                            model.counts.insert(pair, counts);
                        }
                        Err(error) => {
                            failed.get_or_insert_with(|| error.to_string());
                        }
                    }
                }
                model.error = failed;
                cx.notify();
            });
        })
    }

    fn all_pairs(&self, cx: &gpui::App) -> HashMap<String, (Oid, Oid)> {
        let browser = self.browser.read(cx);
        let refs = &browser.refs().refs;
        let head = browser
            .head()
            .and_then(|head| head.ref_name.as_deref())
            .and_then(|name| {
                let status = self.sync.as_ref()?.read(cx).remote_status()?;
                let upstream =
                    (status.has_upstream && status.published && !status.upstream_ref.is_empty())
                        .then_some(status.upstream_ref.as_str());
                Some((name, upstream))
            });
        let upstreams = Upstreams::new(refs, head);
        refs.iter()
            .filter_map(|entry| {
                let upstream = upstreams.of(entry)?;
                Some((entry.full_name.clone(), (entry.target, upstream.target)))
            })
            .collect()
    }
}
