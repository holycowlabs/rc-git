//! Every write rc-git makes, as methods on a [`Writer`]: ref edits, objects, the index, the
//! working tree, and the reflogs a ref transaction does not keep. A `Writer` can only be built
//! from a [`Confirmation`], which only the policy mints, so an entry point that skips the
//! policy has nothing to write with and does not compile. Each method carries its own
//! `#[expect(clippy::disallowed_methods)]` opt-out; nothing else in the crate writes. The one
//! write outside a repository, the updater's download file ([`DownloadFile`]), lives here too.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gix::ObjectId;
use gix::bstr::{BStr, ByteSlice};
use gix::index::entry::Stat;
use gix::objs::tree::EntryKind;
use gix::refs::Target;
use gix::refs::transaction::{Change, PreviousValue, RefEdit};

use super::commit::{IndexChange, index_mode};
use super::{ActionError, ActionResult, REFLOG_EMAIL, REFLOG_NAME, git_err, update_edit, workfile};
use crate::Confirmation;

/// How long [`Writer::lock_stash_log`] waits for `logs/refs/stash.lock`: gix's default ref-file
/// lock timeout (`core.filesRefLockTimeout`), so a lock another writer holds briefly does not
/// fail the drop.
const LOG_LOCK_WAIT: Duration = Duration::from_millis(100);

/// How many temporary names [`write_temp`] tries before it gives up.
const TEMP_ATTEMPTS: u32 = 16;

/// A write that runs after an action's ref has moved, which a unit test can make fail once to
/// prove the action still reports success with the matching flag down.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Housekeeping {
    /// [`Writer::update_index`].
    Index,
    /// [`Writer::append_head_reflog`].
    HeadReflog,
}

#[cfg(test)]
thread_local! {
    static INJECTED: std::cell::Cell<Option<Housekeeping>> = const { std::cell::Cell::new(None) };
}

/// Makes the next `write` on this thread fail, as a full disk would.
#[cfg(test)]
pub(super) fn inject_failure(write: Housekeeping) {
    INJECTED.set(Some(write));
}

/// Fails once when a test injected a failure for `write`, consuming it.
#[cfg(test)]
fn injected(write: Housekeeping, op: &'static str, object: &str) -> ActionResult<()> {
    if INJECTED.get() == Some(write) {
        INJECTED.set(None);
        return Err(ActionError::git(op, object, "injected failure"));
    }
    Ok(())
}

/// The write half of one action on `repo`, held only while the action's [`Confirmation`] is.
pub(super) struct Writer<'a> {
    repo: &'a gix::Repository,
    proof: &'a Confirmation,
}

/// `.git/index` read while holding `index.lock`, as git does: nothing else can commit an index
/// between this read and [`Writer::update_index`], so a concurrent `git add` is never
/// overwritten with stale entries. Dropping it without [`Writer::update_index`] removes the lock
/// and leaves the index as it was.
pub(super) struct LockedIndex {
    lock: gix::lock::File,
    file: gix::index::File,
}

impl LockedIndex {
    /// The index as read under the lock.
    pub(super) fn file(&self) -> &gix::index::File {
        &self.file
    }
}

impl<'a> Writer<'a> {
    /// A writer for `repo`, allowed by `proof`.
    pub(super) fn new(repo: &'a gix::Repository, proof: &'a Confirmation) -> Self {
        Self { repo, proof }
    }

    /// The repository this writer writes to, for the reads an action makes between writes.
    pub(super) fn repo(&self) -> &'a gix::Repository {
        self.repo
    }

    /// Whether the answered challenge asked for a backup ref before the action runs.
    pub(super) fn backup_required(&self) -> bool {
        self.proof.backup_ref()
    }

    /// Applies one ref edit as the synthetic `rc-git` committer, so reflog entries never depend
    /// on user configuration the isolated open refuses to read.
    ///
    /// # Errors
    /// As [`Writer::apply_edit_as`].
    pub(super) fn apply_edit(
        &self,
        edit: RefEdit,
        op: &'static str,
        name: &str,
    ) -> ActionResult<()> {
        self.apply_edit_as(edit, op, name, (REFLOG_NAME, REFLOG_EMAIL))
    }

    /// Applies one ref edit with an explicit reflog `(name, email)` committer. The stash uses
    /// the user's own identity here because `git stash list` shows the reflog's author;
    /// everything else goes through [`Writer::apply_edit`].
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `name` when the reflog message spans more than one
    /// line or the transaction fails.
    pub(super) fn apply_edit_as(
        &self,
        edit: RefEdit,
        op: &'static str,
        name: &str,
        (committer_name, committer_email): (&str, &str),
    ) -> ActionResult<()> {
        if let Change::Update { log, .. } = &edit.change
            && log.message.contains(&b'\n')
        {
            return Err(ActionError::git(
                op,
                name,
                "the reflog message spans more than one line",
            ));
        }
        let time = gix::date::Time::now_local_or_utc()
            .format(gix::date::time::Format::Raw)
            .unwrap_or_else(|_| "0 +0000".to_owned());
        let committer = gix::actor::SignatureRef {
            name: committer_name.into(),
            email: committer_email.into(),
            time: &time,
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        self.repo
            .edit_references_as(Some(edit), Some(committer))
            .map_err(git_err(op, name))?;
        Ok(())
    }

    /// Writes `refs/rc-git/backup/<kind>/<leaf>` pointing at `target`, where `<leaf>` is `name`
    /// escaped by [`backup_leaf`] so no backup nests under another and no name reads as another
    /// name's numbered slot. Earlier backups of the same name are read once and the next
    /// numbered slot (`-2`, `-3`, …) is written, so nothing is ever overwritten. A backup of
    /// `name` that already holds `target`, under this leaf or the one older versions wrote
    /// ([`legacy_backup_leaf`]), is returned instead, so a retried action adds no second slot.
    /// A slot another writer takes between the read and the write is retried once with a fresh
    /// read.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming the slot when the existing backups cannot be read, the slot
    /// cannot be written, or another writer took it twice in a row.
    pub(super) fn write_backup_ref(
        &self,
        kind: &str,
        name: &str,
        target: ObjectId,
    ) -> ActionResult<String> {
        let base = backup_base(kind, name);
        let legacy = format!("refs/rc-git/backup/{kind}/{}", legacy_backup_leaf(name));
        if legacy != base
            && let Some(existing) = scan_backups(self.repo, &legacy, target)?.holding_target
        {
            return Ok(existing);
        }
        match self.write_next_backup(&base, target) {
            Err(error) if slot_taken(&error) => self.write_next_backup(&base, target),
            result => result,
        }
    }

    /// Returns the slot under `base` that already holds `target`, or writes the slot after the
    /// highest existing backup with `MustNotExist`.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `base` or the slot when the backups cannot be read or the
    /// slot cannot be written.
    fn write_next_backup(&self, base: &str, target: ObjectId) -> ActionResult<String> {
        const OP: &str = "write backup ref";
        let backups = scan_backups(self.repo, base, target)?;
        if let Some(existing) = backups.holding_target {
            return Ok(existing);
        }
        let slot = backups
            .highest
            .checked_add(1)
            .ok_or_else(|| ActionError::git(OP, base, "every numbered backup slot is taken"))?;
        let candidate = if slot == 1 {
            base.to_owned()
        } else {
            format!("{base}-{slot}")
        };
        refuse_case_twin(self.repo, &candidate)?;
        let edit = update_edit(
            &candidate,
            PreviousValue::MustNotExist,
            Target::Object(target),
            "rc-git: backup before deletion",
            OP,
        )?;
        self.apply_edit(edit, OP, &candidate)?;
        Ok(candidate)
    }

    /// Writes `data` as a blob read from `path`.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `path` when the object cannot be written.
    pub(super) fn write_blob(
        &self,
        op: &'static str,
        path: &str,
        data: &[u8],
    ) -> ActionResult<ObjectId> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        self.repo
            .write_blob(data)
            .map(gix::Id::detach)
            .map_err(git_err(op, path))
    }

    /// Writes a tree or commit `object`; errors name `op` and `name`.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `name` when the object cannot be written.
    pub(super) fn write_object(
        &self,
        op: &'static str,
        name: &str,
        object: &impl gix::objs::WriteTo,
    ) -> ActionResult<ObjectId> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        self.repo
            .write_object(object)
            .map(gix::Id::detach)
            .map_err(git_err(op, name))
    }

    /// Takes `index.lock`, failing at once when another process holds it, then reads the index.
    /// Called before the action writes anything else, so a held lock refuses the whole action.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `index` when another git process holds the lock,
    /// or when the lock cannot be created or the index cannot be read.
    pub(super) fn lock_index(&self, op: &'static str) -> ActionResult<LockedIndex> {
        let index_path = self.repo.index_path();
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        #[expect(
            clippy::default_trait_access,
            reason = "gix exports SharedPermissions only behind its unstable feature; Default is Umask"
        )]
        let lock = gix::lock::File::acquire_to_update_resource(
            &index_path,
            gix::lock::acquire::Fail::Immediately,
            None,
            Default::default(),
        )
        .map_err(|source| {
            if source.is_retryable() {
                ActionError::git(
                    op,
                    "index",
                    "the index is locked by another git process; retry",
                )
            } else {
                ActionError::git(op, "index", source)
            }
        })?;
        let file = gix::index::File::at_or_default(
            index_path,
            self.repo.object_hash(),
            false,
            gix::index::decode::Options::default(),
        )
        .map_err(git_err(op, "index"))?;
        Ok(LockedIndex { lock, file })
    }

    /// Upserts the committed paths into `.git/index` — new blob id, mode, and the stat the
    /// caller took when it read or wrote the file — and removes deleted ones, leaving every
    /// other entry untouched. A changed path also drops the entries below it (a directory it
    /// replaced or that was removed as a whole) and an upserted one drops entries named like
    /// its ancestors (a file a directory replaced), as the rewritten tree did. Terminal
    /// `git status` then shows the committed paths as clean instead of staged
    /// reverse-modifications. The stale tree-cache extension is dropped rather than rewritten;
    /// git rebuilds it on demand. Written through the lock `index` holds, then committed over
    /// the index.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `index` when the lock file cannot be written or
    /// renamed over the index.
    #[expect(
        clippy::unused_self,
        reason = "the Writer is the proof the write was authorized; this write needs no repository"
    )]
    pub(super) fn update_index(
        &self,
        index: LockedIndex,
        op: &'static str,
        changes: &[IndexChange],
    ) -> ActionResult<()> {
        #[cfg(test)]
        injected(Housekeeping::Index, op, "index")?;
        let LockedIndex { lock, mut file } = index;
        // One pass over the index for every changed path: a removal per path rescans the whole
        // index, which costs seconds when a switch touches thousands of paths in a large one.
        // The map keeps the last change per path, as applying them in order would.
        let by_path: BTreeMap<&BStr, &Option<(ObjectId, EntryKind, Stat)>> = changes
            .iter()
            .map(|(path, change)| (path.as_bytes().as_bstr(), change))
            .collect();
        let replaced_files = file_ancestors_of_upserts(&by_path);
        file.remove_entries(|_, entry_path, _| {
            by_path.contains_key(entry_path)
                || replaced_files.contains(entry_path)
                || strict_ancestors(entry_path).any(|ancestor| by_path.contains_key(ancestor))
        });
        for (path, change) in &by_path {
            if let Some((oid, kind, stat)) = change {
                file.dangerously_push_entry(
                    *stat,
                    *oid,
                    gix::index::entry::Flags::empty(),
                    index_mode(*kind),
                    path,
                );
            }
        }
        file.sort_entries();
        file.remove_tree();
        let mut out = std::io::BufWriter::with_capacity(64 * 1024, lock);
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        file.write_to(&mut out, gix::index::write::Options::default())
            .map_err(git_err(op, "index"))?;
        let lock = out
            .into_inner()
            .map_err(|source| ActionError::git(op, "index", source.into_error()))?;
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        lock.commit()
            .map_err(|source| ActionError::git(op, "index", source.error))?;
        Ok(())
    }

    /// Opens `logs/HEAD` for append before anything is written, so an action that moves the
    /// checked-out commit refuses up front when it could not log the move, instead of failing
    /// after the ref has moved. `None` when the log does not exist: it is appended only when
    /// it already exists, which is what `force_create_reflog: false` means on every ref edit.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `logs/HEAD` when the log exists but cannot be
    /// opened.
    pub(super) fn open_head_reflog(&self, op: &'static str) -> ActionResult<Option<std::fs::File>> {
        let path = self.repo.git_dir().join("logs").join("HEAD");
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        let opened = std::fs::OpenOptions::new().append(true).open(&path);
        match opened {
            Ok(file) => Ok(Some(file)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(git_err(op, "logs/HEAD")(err)),
        }
    }

    /// Appends the line git writes to `logs/HEAD` whenever the checked-out commit moves, to
    /// `file` from [`Writer::open_head_reflog`]. A ref transaction will not write it: a
    /// symbolic update of `HEAD` carries no object id, and a direct update of the branch logs
    /// only the branch. The line is serialized by gix's own reflog writer and carries the same
    /// synthetic `rc-git` committer as every other ref edit.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `logs/HEAD` when the line cannot be written.
    pub(super) fn append_head_reflog(
        &self,
        mut file: std::fs::File,
        (old, new): (Option<ObjectId>, ObjectId),
        message: &str,
        op: &'static str,
    ) -> ActionResult<()> {
        use std::io::Write;
        #[cfg(test)]
        injected(Housekeeping::HeadReflog, op, "logs/HEAD")?;
        let line = gix::refs::log::Line {
            previous_oid: old.unwrap_or_else(|| ObjectId::null(self.repo.object_hash())),
            new_oid: new,
            signature: gix::actor::Signature {
                name: REFLOG_NAME.into(),
                email: REFLOG_EMAIL.into(),
                time: gix::date::Time::now_local_or_utc(),
            },
            message: message.into(),
        };
        let mut serialized = Vec::new();
        line.write_to(&mut serialized)
            .map_err(git_err(op, "logs/HEAD"))?;
        file.write_all(&serialized)
            .map_err(git_err(op, "logs/HEAD"))
    }

    /// Takes `logs/refs/stash.lock`, waiting up to [`LOG_LOCK_WAIT`] for another holder.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `refs/stash` when the lock cannot be taken.
    #[expect(
        clippy::unused_self,
        reason = "the Writer is the proof the write was authorized; this write needs no repository"
    )]
    pub(super) fn lock_stash_log(
        &self,
        log_path: &Path,
        op: &'static str,
    ) -> ActionResult<gix::lock::File> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        #[expect(
            clippy::default_trait_access,
            reason = "gix exports SharedPermissions only behind its unstable feature; Default is Umask"
        )]
        gix::lock::File::acquire_to_update_resource(
            log_path,
            gix::lock::acquire::Fail::AfterDurationWithBackoff(LOG_LOCK_WAIT),
            None,
            Default::default(),
        )
        .map_err(|source| ActionError::git(op, "refs/stash", source))
    }

    /// Replaces the stash reflog with exactly `content` by committing the held `lock`.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `refs/stash` when the content cannot be written or
    /// the lock cannot be committed.
    #[expect(
        clippy::unused_self,
        reason = "the Writer is the proof the write was authorized; this write needs no repository"
    )]
    pub(super) fn commit_stash_log(
        &self,
        mut lock: gix::lock::File,
        content: &[u8],
        op: &'static str,
    ) -> ActionResult<()> {
        {
            use std::io::Write;
            lock.write_all(content)
                .map_err(|source| ActionError::git(op, "refs/stash", source))?;
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        lock.commit()
            .map_err(|source| ActionError::git(op, "refs/stash", source))?;
        Ok(())
    }

    /// Writes `data` to `relative` below `work_dir` as `kind` describes: a symlink's blob holds
    /// its target, and the executable bit follows the mode. The entry is built under a sibling
    /// temporary name and renamed over the path, so a failed write leaves whatever was there
    /// untouched, and the rename replaces a stale symlink without following it. An empty
    /// directory at the path is removed first. Errors name `op`, the action the write is for.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `relative` for an invalid path, a tree or submodule
    /// `kind`, or a failed write.
    #[expect(
        clippy::unused_self,
        reason = "the Writer is the proof the write was authorized; this write needs no repository"
    )]
    pub(super) fn restore_file(
        &self,
        op: &'static str,
        work_dir: &Path,
        relative: &str,
        (data, kind): (&[u8], EntryKind),
    ) -> ActionResult<()> {
        workfile::validate_path(op, relative, kind == EntryKind::Link)?;
        let full = workfile::join_under(work_dir, relative, op)?;
        if matches!(kind, EntryKind::Tree | EntryKind::Commit) {
            return Err(ActionError::git(
                op,
                relative,
                "only files and symlinks can be restored",
            ));
        }
        let Some(parent) = full.parent() else {
            return Err(ActionError::git(op, relative, "has no parent directory"));
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        {
            std::fs::create_dir_all(parent).map_err(git_err(op, relative))?;
            match std::fs::symlink_metadata(&full) {
                Ok(meta) if meta.is_dir() => {
                    std::fs::remove_dir(&full).map_err(git_err(op, relative))?;
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(ActionError::git(op, relative, error)),
            }
            let temp = write_temp(parent, data, kind).map_err(git_err(op, relative))?;
            if let Err(error) = std::fs::rename(&temp, &full) {
                discard_temp(&temp);
                return Err(ActionError::git(op, relative, error));
            }
        }
        Ok(())
    }

    /// Deletes `relative` below `work_dir`, then removes each parent directory the deletion
    /// left empty, as git does; a file already gone is not an error, so a retried action lands
    /// in the state it retries from. Errors name `op`, the action the delete is for.
    ///
    /// # Errors
    /// [`ActionError::Git`] naming `op` and `relative` for an invalid path or a failed delete.
    #[expect(
        clippy::unused_self,
        reason = "the Writer is the proof the write was authorized; this write needs no repository"
    )]
    pub(super) fn delete_file(
        &self,
        op: &'static str,
        work_dir: &Path,
        relative: &str,
    ) -> ActionResult<()> {
        let full = workfile::join_under(work_dir, relative, op)?;
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        match std::fs::remove_file(&full) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(ActionError::git(op, relative, error)),
        }
        prune_empty_parents(work_dir, relative);
        Ok(())
    }
}

/// Every strict ancestor directory of a path `changes` upserts. An index entry with one of
/// these names is a file the new tree replaced with a directory, as git's add-with-replace
/// drops it.
fn file_ancestors_of_upserts<'a>(
    changes: &BTreeMap<&'a BStr, &Option<(ObjectId, EntryKind, Stat)>>,
) -> std::collections::BTreeSet<&'a BStr> {
    changes
        .iter()
        .filter(|(_, change)| change.is_some())
        .flat_map(|(path, _)| strict_ancestors(path))
        .collect()
}

/// `a`, `a/b` for the path `a/b/c`: each proper prefix ending before a `/`.
fn strict_ancestors(path: &BStr) -> impl Iterator<Item = &BStr> {
    path.iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'/')
        .map(move |(at, _)| path[..at].as_bstr())
}

/// Creates a new entry in `dir` under a name nothing else uses, holding `data` as `kind`
/// describes, and returns its path. The name stays short whatever the final name's length,
/// so it never exceeds the volume's name limit. On failure nothing is left behind.
fn write_temp(dir: &Path, data: &[u8], kind: EntryKind) -> std::io::Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..TEMP_ATTEMPTS {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!(".rc-git-{}-{serial}.tmp", std::process::id()));
        match create_entry(&temp, data, kind) {
            Ok(()) => return Ok(temp),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("no free temporary name in '{}'", dir.display()),
    ))
}

/// Creates `path`, which must not exist yet, as a symlink to `data` or a file holding it.
/// A file left half-written by a failure is removed before the error returns.
fn create_entry(path: &Path, data: &[u8], kind: EntryKind) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    #[expect(
        clippy::disallowed_methods,
        reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
    )]
    {
        if kind == EntryKind::Link {
            use std::os::unix::ffi::OsStrExt;
            return std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(data), path);
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        let written = file.write_all(data).and_then(|()| {
            if kind == EntryKind::BlobExecutable {
                file.set_permissions(std::fs::Permissions::from_mode(0o755))
            } else {
                Ok(())
            }
        });
        if written.is_err() {
            discard_temp(path);
        }
        written
    }
}

/// Removes a temporary entry after a failed write. The write's own error is what the caller
/// reports, so a cleanup failure is dropped: the user's path is untouched either way, and a
/// leftover shows up as an untracked `.rc-git-*.tmp` file rather than losing anything.
fn discard_temp(path: &Path) {
    #[expect(
        clippy::disallowed_methods,
        reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
    )]
    // Benign: see above; the caller is already returning the error that matters.
    let _ = std::fs::remove_file(path);
}

/// Removes the parent directories of `relative`, deepest first and never `work_dir` itself,
/// stopping at the first one that cannot be removed. Like git's `schedule_dir_for_removal`,
/// a failure here means "still in use" (not empty, or already gone), never an error: the
/// file the caller deleted is gone either way.
fn prune_empty_parents(work_dir: &Path, relative: &str) {
    for (end, _) in relative.rmatch_indices('/') {
        #[expect(
            clippy::disallowed_methods,
            reason = "the guard's Writer is the one sanctioned write path; see docs/safety.md"
        )]
        let removed = std::fs::remove_dir(work_dir.join(&relative[..end]));
        if removed.is_err() {
            break;
        }
    }
}

/// The first slot [`Writer::write_backup_ref`] writes for `name` of `kind`:
/// `refs/rc-git/backup/<kind>/<leaf>`. A challenge names it before the write; the write takes the
/// next numbered slot after it (`-2`, `-3`, …) when it already holds another object.
pub(super) fn backup_base(kind: &str, name: &str) -> String {
    format!("refs/rc-git/backup/{kind}/{}", backup_leaf(name))
}

/// `name` as one ref path component: `%` becomes `%25`, `/` becomes `%2F` and `-` becomes
/// `%2D`, which is injective, so `feature` and `feature/x` back up to sibling refs instead of a
/// file and a directory of the same name, and `feature-2`'s backup never reads as the second
/// slot of `feature`'s.
fn backup_leaf(name: &str) -> String {
    legacy_backup_leaf(name).replace('-', "%2D")
}

/// The leaf older versions wrote for `name`, escaping only `%` and `/`: still read so a backup
/// they left is found again, though `feature-2` there may be `feature`'s second slot.
fn legacy_backup_leaf(name: &str) -> String {
    name.replace('%', "%25").replace('/', "%2F")
}

/// What [`scan_backups`] found under one base.
struct BackupScan {
    /// The highest slot already used: 1 for the base itself, `n` for `base-n`, 0 for none.
    highest: u64,
    /// The full name of a slot (not a ref nested below one) that points at the target.
    holding_target: Option<String>,
}

/// Reads every backup under `base` once. A ref nested below a slot (`base/…`, left by older
/// versions that did not escape names) occupies that slot, since it can no longer be created
/// as a file, but belongs to another name, so it never counts as holding `target`.
///
/// # Errors
/// [`ActionError::Git`] naming `base` when the references cannot be listed or read.
fn scan_backups(repo: &gix::Repository, base: &str, target: ObjectId) -> ActionResult<BackupScan> {
    const OP: &str = "read backup refs";
    let platform = repo.references().map_err(git_err(OP, base))?;
    let mut scan = BackupScan {
        highest: 0,
        holding_target: None,
    };
    for reference in platform.prefixed(base).map_err(git_err(OP, base))? {
        let reference = reference.map_err(|source| ActionError::git(OP, base, source))?;
        let full_name = reference.name().as_bstr();
        let Some(rest) = full_name.strip_prefix(base.as_bytes()) else {
            continue;
        };
        let slot = backup_slot(rest);
        scan.highest = scan.highest.max(slot);
        let own_slot = slot > 0 && !rest.contains(&b'/');
        if own_slot && scan.holding_target.is_none() && reference.target().try_id() == Some(&target)
        {
            scan.holding_target = Some(full_name.to_string());
        }
    }
    Ok(scan)
}

/// Refuses to write the backup ref `candidate` when a ref beside it, under the same backup kind,
/// differs from its last component only in ASCII letter case (`…/Feature` beside `…/feature`, or
/// a ref nested below such a name). On a case-insensitive file system, macOS's default, a loose
/// ref is a file found whatever the case of its name, so writing `candidate` would hide that
/// backup, a packed one included, and a read of it would answer `candidate`'s commit. Refused
/// whatever `core.ignorecase` says: a refusal costs nothing, a hidden backup costs the way back.
///
/// # Errors
/// [`ActionError::Git`] naming `candidate` and the ref in the way, or when the refs beside it
/// cannot be listed.
fn refuse_case_twin(repo: &gix::Repository, candidate: &str) -> ActionResult<()> {
    const OP: &str = "write backup ref";
    let Some(slash) = candidate.rfind('/') else {
        return Ok(());
    };
    let (dir, leaf) = candidate.split_at(slash + 1);
    let platform = repo.references().map_err(git_err(OP, candidate))?;
    for reference in platform.prefixed(dir).map_err(git_err(OP, candidate))? {
        let reference = reference.map_err(|source| ActionError::git(OP, candidate, source))?;
        let name = reference.name().as_bstr().to_string();
        let Some(rest) = name.strip_prefix(dir) else {
            continue;
        };
        let first = rest.split('/').next().unwrap_or_default();
        if first != leaf && first.eq_ignore_ascii_case(leaf) {
            return Err(ActionError::git(
                OP,
                candidate,
                format!(
                    "the backup ref {name} differs from it only in letter case, and on a \
                     case-insensitive file system one would hide the other; nothing was \
                     changed. Move that backup ref aside with git first"
                ),
            ));
        }
    }
    Ok(())
}

/// The slot a ref name occupies given what follows its base: 1 for nothing or `/…`, `n` for
/// `-n` or `-n/…`, and 0 for anything else (another name that merely shares the prefix).
fn backup_slot(rest: &[u8]) -> u64 {
    let slot_part = rest.split(|&byte| byte == b'/').next().unwrap_or_default();
    if slot_part.is_empty() {
        return 1;
    }
    let Some(digits) = slot_part.strip_prefix(b"-") else {
        return 0;
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return 0;
    }
    digits
        .to_str()
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(u64::MAX)
}

/// Whether `error` is a ref transaction refused because its `MustNotExist` target exists.
fn slot_taken(error: &ActionError) -> bool {
    let ActionError::Git { source, .. } = error else {
        return false;
    };
    source
        .downcast_ref::<gix::Error>()
        .and_then(
            gix::Error::downcast_any_ref::<gix::refs::file::transaction::prepare::MustNotExist>,
        )
        .is_some()
}

/// A new file a download streams into, in a folder no other user can write to: the one file
/// rc-git writes outside a repository, the updater's release asset (`remote/github/release.rs`).
/// It is not a [`Writer`] method, since it touches no repository and needs no [`Confirmation`]:
/// it creates one new file of the caller's naming and never replaces, moves or deletes anything
/// it did not create. [`discard_download`] removes it when the download fails.
pub(crate) struct DownloadFile {
    file: std::fs::File,
    path: PathBuf,
}

impl std::fmt::Debug for DownloadFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadFile")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Why [`DownloadFile::create`] made no file: the folder or file it refused, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DownloadFileRefused {
    /// The folder, or the file when the folder was fine.
    pub path: PathBuf,
    /// What is wrong.
    pub reason: String,
}

impl DownloadFile {
    /// Creates `name` in `dir`, exclusively and readable by the user alone (mode 0600). `dir` is
    /// created with mode 0700 (its missing parents too) when it does not exist; an existing one
    /// must be a real folder (not a symbolic link), owned by the user and writable by no one
    /// else, and still the same folder once the file is made.
    ///
    /// # Errors
    /// [`DownloadFileRefused`] naming the folder or the file: `name` is not a plain file name, the
    /// folder is refused as above or cannot be read or made, the file already exists or cannot
    /// be created. A file made before a check refused is removed again.
    pub(crate) fn create(dir: &Path, name: &str) -> Result<Self, DownloadFileRefused> {
        let refuse = |path: &Path, reason: String| DownloadFileRefused {
            path: path.to_owned(),
            reason,
        };
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
            return Err(refuse(dir, "the file name is not a plain name".to_owned()));
        }
        let folder = private_folder(dir).map_err(|reason| refuse(dir, reason))?;
        let path = dir.join(name);
        #[expect(
            clippy::disallowed_methods,
            reason = "the updater's download file is the guard's one write outside a repository; \
                      see docs/safety.md, \"Updater\""
        )]
        let opened = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
        };
        let file = opened.map_err(|error| {
            let reason = if error.kind() == std::io::ErrorKind::AlreadyExists {
                "it already exists".to_owned()
            } else {
                format!("it could not be created: {error}")
            };
            refuse(&path, reason)
        })?;
        let created = Self { file, path };
        if let Err(reason) = created.still_private(dir, &folder) {
            let path = created.path.clone();
            drop(created);
            let reason = match discard_download(&path) {
                Ok(()) => reason,
                Err(error) => format!("{reason}; the file it made could not be removed: {error}"),
            };
            return Err(refuse(dir, reason));
        }
        Ok(created)
    }

    /// Whether `dir` is still `folder` and owned by whoever owns the new file, which is this
    /// process's user: std reads no user id, so the file rc-git just made stands in for it.
    fn still_private(&self, dir: &Path, folder: &std::fs::Metadata) -> Result<(), String> {
        use std::os::unix::fs::MetadataExt;
        let own = self
            .file
            .metadata()
            .map_err(|error| format!("the new file could not be read: {error}"))?;
        let again = std::fs::symlink_metadata(dir)
            .map_err(|error| format!("the folder could not be read again: {error}"))?;
        if again.file_type().is_symlink()
            || (again.dev(), again.ino()) != (folder.dev(), folder.ino())
        {
            return Err("the folder was replaced while the file was made".to_owned());
        }
        match owner_refusal(folder.uid(), own.uid()) {
            Some(reason) => Err(reason.to_owned()),
            None => Ok(()),
        }
    }

    /// Where the file is.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Appends `bytes` to the file.
    ///
    /// # Errors
    /// The write's error, naming the file.
    pub(crate) fn append(&mut self, bytes: &[u8]) -> Result<(), String> {
        use std::io::Write as _;
        self.file
            .write_all(bytes)
            .map_err(|error| format!("could not write {}: {error}", self.path.display()))
    }
}

/// The folder a download goes into, made with mode 0700 when missing, or why it is refused.
fn private_folder(dir: &Path) -> Result<std::fs::Metadata, String> {
    use std::os::unix::fs::PermissionsExt;
    let meta = match std::fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            #[expect(
                clippy::disallowed_methods,
                reason = "the updater's download folder is the guard's one write outside a \
                          repository; see docs/safety.md, \"Updater\""
            )]
            let made = {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir)
            };
            made.map_err(|error| format!("the folder could not be made: {error}"))?;
            std::fs::symlink_metadata(dir)
                .map_err(|error| format!("the folder could not be read: {error}"))?
        }
        Err(error) => return Err(format!("the folder could not be read: {error}")),
    };
    if meta.file_type().is_symlink() {
        return Err("the folder is a symbolic link".to_owned());
    }
    if !meta.is_dir() {
        return Err("it is not a folder".to_owned());
    }
    if meta.permissions().mode() & 0o022 != 0 {
        return Err("other users can write to the folder".to_owned());
    }
    Ok(meta)
}

/// Why a folder owned by `folder_uid` is refused to the user `own_uid`, if it is.
fn owner_refusal(folder_uid: u32, own_uid: u32) -> Option<&'static str> {
    (folder_uid != own_uid).then_some("the folder is not owned by you")
}

/// Removes a download file [`DownloadFile::create`] made, after its download failed. A file
/// already gone is not an error.
///
/// # Errors
/// The removal's error.
pub(crate) fn discard_download(path: &Path) -> std::io::Result<()> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the updater removes only the download file it made; see docs/safety.md, \
                  \"Updater\""
    )]
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Policy};

    /// The proof an allowed action gets, for tests that call a write primitive directly.
    fn proof() -> Confirmation {
        Policy::default().authorize(&Action::Fetch, None).unwrap()
    }

    /// Restores through a [`Writer`] on the fixture's repository, as an action would.
    fn restore(
        fx: &rc_git_testkit::Fixture,
        relative: &str,
        data: &[u8],
        kind: EntryKind,
    ) -> ActionResult<()> {
        let repo = gix::open_opts(fx.path(), gix::open::Options::isolated()).unwrap();
        let proof = proof();
        Writer::new(&repo, &proof).restore_file("test", fx.path(), relative, (data, kind))
    }

    /// Every name in the fixture's root, so a test can see a temporary entry left behind.
    fn root_names(fx: &rc_git_testkit::Fixture) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(fx.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn restoring_over_a_file_or_a_symlink_replaces_it_and_leaves_no_temp() {
        use std::os::unix::fs::PermissionsExt;
        let fx = rc_git_testkit::Fixture::standard();
        fx.write("plain.txt", b"old\n");
        fx.write("outside.txt", b"keep\n");
        fx.symlink("outside.txt", "link.txt");
        let before = root_names(&fx);
        restore(&fx, "plain.txt", b"new\n", EntryKind::BlobExecutable).unwrap();
        restore(&fx, "link.txt", b"fresh\n", EntryKind::Blob).unwrap();
        assert_eq!(root_names(&fx), before);
        assert_eq!(
            std::fs::read(fx.path().join("plain.txt")).unwrap(),
            b"new\n"
        );
        let mode = std::fs::metadata(fx.path().join("plain.txt"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        let link = std::fs::symlink_metadata(fx.path().join("link.txt")).unwrap();
        assert!(
            link.is_file(),
            "the stale symlink is replaced, not followed"
        );
        assert_eq!(
            std::fs::read(fx.path().join("link.txt")).unwrap(),
            b"fresh\n"
        );
        assert_eq!(
            std::fs::read(fx.path().join("outside.txt")).unwrap(),
            b"keep\n"
        );
    }

    #[test]
    fn restoring_a_symlink_over_a_file_replaces_it_and_leaves_no_temp() {
        let fx = rc_git_testkit::Fixture::standard();
        fx.write("entry", b"old\n");
        let before = root_names(&fx);
        restore(&fx, "entry", b"target", EntryKind::Link).unwrap();
        assert_eq!(root_names(&fx), before);
        let target = std::fs::read_link(fx.path().join("entry")).unwrap();
        assert_eq!(target, Path::new("target"));
    }

    #[test]
    fn a_failed_write_leaves_the_existing_file_untouched() {
        let fx = rc_git_testkit::Fixture::standard();
        fx.write("kept.txt", b"uncommitted work\n");
        let before = root_names(&fx);
        // A NUL byte cannot be a symlink target, so the write fails after the path is chosen.
        let error = restore(&fx, "kept.txt", b"bad\0target", EntryKind::Link).unwrap_err();
        assert!(error.to_string().contains("kept.txt"), "{error}");
        assert_eq!(root_names(&fx), before);
        assert_eq!(
            std::fs::read(fx.path().join("kept.txt")).unwrap(),
            b"uncommitted work\n"
        );
    }
}

#[cfg(test)]
mod download_file_tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    }

    #[test]
    fn a_missing_folder_is_made_private_and_the_file_is_new_and_private() {
        let fx = rc_git_testkit::Fixture::empty_dir();
        let dir = fx.path().join("updates/1.2.3");
        let mut file = DownloadFile::create(&dir, "RCGit-1.2.3.zip").unwrap();
        file.append(b"zip").unwrap();
        let path = file.path().to_owned();
        drop(file);
        assert_eq!(path, dir.join("RCGit-1.2.3.zip"));
        assert_eq!(std::fs::read(&path).unwrap(), b"zip");
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&fx.path().join("updates")), 0o700);
        let again = DownloadFile::create(&dir, "RCGit-1.2.3.zip").unwrap_err();
        assert_eq!(again.path, path);
        assert_eq!(again.reason, "it already exists");
        assert_eq!(std::fs::read(&path).unwrap(), b"zip", "never replaced");
        discard_download(&path).unwrap();
        assert!(!path.exists());
        discard_download(&path).unwrap();
    }

    #[test]
    fn a_folder_that_is_a_link_a_file_or_open_to_others_is_refused() {
        let fx = rc_git_testkit::Fixture::empty_dir();
        fx.write("real/keep", b"");
        fx.write("plain", b"");
        fx.symlink("real", "link");
        fx.write("open/keep", b"");
        fx.set_mode("open", 0o777);
        fx.write("group/keep", b"");
        fx.set_mode("group", 0o770);
        for (folder, why) in [
            ("link", "the folder is a symbolic link"),
            ("plain", "it is not a folder"),
            ("open", "other users can write to the folder"),
            ("group", "other users can write to the folder"),
        ] {
            let dir = fx.path().join(folder);
            let refused = DownloadFile::create(&dir, "RCGit-1.0.0.zip").unwrap_err();
            assert_eq!(
                (refused.path, refused.reason.as_str()),
                (dir, why),
                "{folder}"
            );
        }
        assert!(!fx.path().join("real/RCGit-1.0.0.zip").exists());
        assert!(!fx.path().join("open/RCGit-1.0.0.zip").exists());
    }

    #[test]
    fn a_name_that_is_not_a_plain_file_name_is_refused() {
        let fx = rc_git_testkit::Fixture::empty_dir();
        for name in ["", ".", "..", "a/b", "../x", "a\0b"] {
            let refused = DownloadFile::create(fx.path(), name).unwrap_err();
            assert_eq!(
                refused.reason, "the file name is not a plain name",
                "{name:?}"
            );
        }
    }

    #[test]
    fn a_folder_another_user_owns_is_refused() {
        assert_eq!(owner_refusal(501, 501), None);
        assert_eq!(
            owner_refusal(0, 501),
            Some("the folder is not owned by you")
        );
        let refused = DownloadFile::create(Path::new("/usr"), "RCGit-1.0.0.zip").unwrap_err();
        assert_eq!(refused.path, Path::new("/usr/RCGit-1.0.0.zip"));
        assert!(
            refused.reason.starts_with("it could not be created"),
            "{refused:?}"
        );
    }

    #[test]
    fn the_debug_names_the_path_only() {
        let fx = rc_git_testkit::Fixture::empty_dir();
        let file = DownloadFile::create(fx.path(), "RCGit-1.0.0.zip").unwrap();
        let printed = format!("{file:?}");
        assert!(printed.contains("RCGit-1.0.0.zip"), "{printed}");
    }
}
