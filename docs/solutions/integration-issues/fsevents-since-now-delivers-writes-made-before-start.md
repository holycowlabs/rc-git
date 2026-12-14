---
title: "FSEvents SinceNow still delivers writes made just before the stream started"
date: 2026-12-12
category: integration-issues
module: rc-git-mac
problem_type: test_failure
component: testing
symptoms:
  - "`fsevents::tests::writes_below_a_pruned_folder_do_not_fire` fails on CI about once in six macOS runs, at the first `recv_timeout(1s).is_err()`"
  - "Hundreds of local runs of the test alone pass"
  - "The failure shows up in the full `rc-git-mac` test binary, while other tests load the machine"
root_cause: race_condition
resolution_type: test_fix
severity: low
related_components: [fsevents, worktree-watcher]
tags: [fsevents, flaky-test, since-now, event-id, barrier]
---

# FSEvents SinceNow still delivers writes made just before the stream started

## Symptom

The test writes `target/keep.txt`, prunes `target`, starts the worktree watcher, writes
`target/debug.o` and expects no callback for one second. On CI it sometimes got one.

## Cause

A stream created with `kFSEventStreamEventIdSinceNow` is not guaranteed to skip writes made
just before `FSEventStreamStart`. fseventsd numbers events after the kernel hands them over;
under load that happens after the stream took its "now", and the stream delivers them.

A raw trace of the callback (path, flags, event id), with the full test binary looped under
16 busy loops, failed 2 runs in 20. Both failures had the same first callback:

```
id=207877515 flags=0x28100 <fixture>/target            Created|XattrMod|IsDir  (before start)
id=207877524 flags=0x19100 <fixture>/target/keep.txt   Created|Modified|IsFile (before start)
id=207877553 flags=0x19100 <fixture>/target/debug.o
```

`target/keep.txt` is below the pruned folder and is dropped, but the folder's own path stays
relevant by design (a file may replace it), so the late `target` event fires. Passing runs see
only `target/debug.o`.

In the app this costs at most one extra status reload after a watcher starts. Only tests that
assert silence break.

## Fix

Tests that assert a watcher stays quiet call `settle(&fixture, dir)` before `start()`. It starts
a bundle watcher rooted at `dir`, writes `dir/RCGit.app/Contents/Info.plist` and waits for the
first callback. In the trace, event ids rose in write order, as a FIFO kernel queue numbered by
one fseventsd would give. So once the bundle's first record is seen, every earlier write has an
id below the next stream's "now". Nothing else in a fixture writes a bundle path, so that
callback cannot be a late setup event.

The bundle write is several records (two folders, then the file), and only the first is known
to be numbered when the witness fires. The rest can still arrive late, so `dir` must be a folder
the watcher under test ignores: the pruned `target` for the worktree watcher, any folder outside
`.git` for the ref watcher.

`a_stopped_watcher_stays_quiet_and_object_churn_is_filtered` settles too. Its gap was reasoned,
not traced: the fixture's own ref writes could arrive late at the ref watcher.

Validation: the full `rc-git-mac` test binary under 16 busy loops failed this test 2 times in 20
before the fix and 0 times in 60 after it.

## Not covered

Under heavy load FSEvents can drop events and report the watched root with `MustScanSubDirs`.
Both the worktree and the ref watcher treat their root path as relevant, so a silence assert
could still fail that way, and `settle` would time out since a root event is not a bundle path.
Not seen in any trace so far.
