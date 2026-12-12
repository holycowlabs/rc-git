---
title: "Process limit tests: the limit fires before a loaded child prints"
date: 2026-12-12
category: test-failures
module: rc-git-mac
problem_type: test_failure
component: testing
symptoms:
  - "`update::tests::a_build_that_goes_quiet_is_stopped_by_the_idle_clock` fails with `last line: no output` instead of `last line: waiting for the build lock`"
  - "`update::tests::a_build_that_keeps_printing_is_stopped_by_the_wall_clock` fails with `last line: no output` instead of `last line: tick`"
  - "`process::tests::a_timeout_kills_a_grandchild_that_ignores_sigterm` panics in `first_pid` on `None`"
  - "Under a stall, every live `update::` test fails at once with \"did not answer in 20s\" or \"stopped after 20s without output; last line: no output\""
  - "Only under load: 8 of 40 runs of `update:: process::` with 16 busy loops"
root_cause: race_condition
resolution_type: test_fix
severity: low
related_components: [process-runner, updater]
tags: [flaky-test, wall-clock, idle-timeout, spawn-latency, scripted-runner, cancel-token]
---

# Process limit tests: the limit fires before a loaded child prints

## Symptom

Tests that run a real child through `ShellRunner` with a limit, and then assert a line the
child printed, fail under load. The stop reason is always right; the line is missing
(`last line: no output`, an empty `lines`, or no pid to read).

## Cause

`ShellRunner` starts both clocks around the spawn, as it should: a command that never prints
must still be stopped. A test child is a shell that `exec`s a script or perl, which then runs
its first command. Under load that takes seconds, and sometimes tens of seconds.

A probe proved it for the updater tests. The script first wrote a millisecond timestamp to a
marker file, then its normal line. Looped 40 times under 16 busy loops, every failure (22) had
no timestamp at all: the script had not reached its first command when the limit fired,
3003-3033 ms (idle 3 s) or 4002-4071 ms (wall 4 s) after the call. In passing runs the first
command came 73 ms to 3744 ms after the call (p50 1129 ms, p90 2667 ms). So the line was never
printed; it was not lost by the reader.

Once those two tests were fixed, the same loop still failed 2 of 40 runs in other tests. In one
run a `process::` test with a 5 s timeout had no pid line. In another, a stall of more than 20 s
broke 9 tests at once, including updater tests with 20 s limits. Any fixed limit a live child
must print within is a margin a stall can overrun.

## Fix

No test gives a live child a limit it must print within:

- The updater's short-limit tests (`a_build_that_goes_quiet...`, `a_build_that_keeps_printing...`)
  run against `ScriptedRunner`. They assert the exact message and that `install` hands the
  build's idle and wall limits to the runner. That is all `update.rs` decides.
- The updater tests that expect a live child to finish use limits of 10 minutes, which only a
  hang reaches.
- The runner's kill tests that need a line (a grandchild's pid, the leader's "moved") kill by a
  cancel on that line instead of a timeout. The grandchild prints its own pid after it set
  `trap '' TERM`, so the cancel cannot land before the trap, and the test asserts the run took
  at least `KILL_GRACE`: `SIGTERM` alone did not end it. The kill code (`Killer`,
  `signal_group`) is the same for every stop reason. The timeout and idle triggers stay
  covered by
  `a_command_past_its_limit_is_killed`, `a_silent_command_is_stopped_by_the_idle_clock` and
  `steady_output_does_not_hold_off_the_wall_clock`, which assert no lines.
- `a_silent_command_is_stopped_by_the_idle_clock` no longer asserts its line. That lines
  survive a kill is covered by the cancel tests, which read them after the kill.

Validation: `update:: process::` under 16 busy loops failed 8 of 40 runs on master, 2 of 40
after only the two updater tests were fixed, and 0 of 40 after the full fix (load average
105-290; 0 of 40 again on the final branch).

## Not covered

`steady_output_keeps_the_idle_clock_armed` still needs the child's first line within its 5 s
idle limit from the spawn: proving that output re-arms the idle clock needs the clock to run.
It did not fail in any loop.

`steady_output_does_not_hold_off_the_wall_clock` passes without proving its name when perl
prints nothing within the 5 s limit; it cannot fail falsely. A test whose child prints nothing
times its 30 s bound from the spawn, so a stall of 25 s or more inside the spawn could still
break it; no loop showed that.
