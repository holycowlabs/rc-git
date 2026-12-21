# Contributing

How changes get into rc-git, for people and coding agents alike. An agent follows the same
rules a person does; the extra rules for agents are in "Working with a coding agent" below.

## Start here

- `AGENTS.md`: the two rules that define the project (the core never writes; nothing scales
  with repository size), the crate layers, the working agreement and the changelog rule. Coding
  agents read it on their own; `CLAUDE.md` imports it for Claude Code.
- `.claude/rules/`: the rule for the area you touch (core, guard, highlight, app, tests). Read
  it before editing that area.
- `CONCEPTS.md`: the words that mean something specific here. Use its terms.
- `docs/`: the long-form reference. `docs/development.md` has setup and the daily loop.
- `scripts/check.sh`: CI's checks minus the app build. Run it before you open or update a pull
  request.

## Branches and pull requests

- Every change reaches `master` through a pull request from a branch. Nobody pushes to `master`
  directly.
- A pull request merges only when CI is green.
- Review is optional: ask a person or a coding agent when you want one. An agent's review never
  stands in for green CI.
- `master` keeps a linear history: a pull request merges with **Rebase and merge** or
  **Squash and merge**, never a merge commit (the ruleset refuses one). Rebase keeps each
  commit as it is; squash lands one commit whose subject is the pull request title, so the title
  follows the commit subject rule below.
- Keep a pull request to one topic. Its description says what changes for a user (or that
  nothing does) and how it was checked.

## Commits

- The subject is a conventional commit: `type(scope): what changed`, scope optional, `!` after
  the type or scope for a breaking change. Types: `feat`, `fix`, `perf`, `refactor`, `test`,
  `docs`, `build`, `ci`, `chore`, `style`, `revert`. The scope is usually the crate or area:
  `core`, `guard`, `kit`, `app`, `cli`, `highlight`, `scripts`.
- One commit per unit of work. Two independent changes are two commits; a fix found in review
  goes into the commit it fixes (fixup and rebase), not into a new "review fixes" commit.
- Every commit builds and passes `scripts/check.sh` on its own, since a rebase merge lands each
  one on `master` as it is.
- A `feat` or `fix` commit carries its `CHANGELOG.md` entry in the same commit (`AGENTS.md`,
  "Changelog").
- Put the reason for a non-obvious choice in a code comment next to the code, where the next
  reader looks; keep the commit body short.
- A commit an agent helped write may carry its `Co-Authored-By:` trailer. It is allowed, not
  required.

## Working with a coding agent

The person who runs the agent owns its commits and pull requests. The agent stops and asks
that person before it:

- adds or bumps a dependency (versions are pinned exactly and pass `cargo deny`);
- gets around the guard or a `clippy.toml` ban, or adds a write, spawn or network call outside
  `rc-git-guard`'s `actions` module;
- weakens, skips or deletes a test, a check or an assertion to make it pass;
- changes a CLI flag, a settings key, a saved-state format or the app's `CFBundleIdentifier`;
- pushes, merges, force pushes or deletes a branch.

An agent never launches the app to verify a change (`AGENTS.md`, "Working agreement"); it uses
the tests and the `rc-git` CLI.

## What checks what

| Rule | Checked by |
|---|---|
| Linear history on `master` | GitHub ruleset |
| Changes reach `master` only through a pull request; no force push or deletion | GitHub ruleset, read by `scripts/secure-repo.sh --check` |
| CI green before a pull request merges | GitHub ruleset: Rust, macOS app, Scripts and workflows, cargo deny |
| Commit subject format | `scripts/commit-subject-check.sh`: pre-push hook and CI; a squashed pull request's title only by CI on `master`, after it lands |
| `feat`/`fix` commit updates `CHANGELOG.md` | `scripts/changelog-check.sh`: pre-push hook and CI |
| `CHANGELOG.md` shape | `rc-git-kit` test `the_shipped_changelog_keeps_its_shape` |
| Core never writes | `clippy.toml` bans, `crates/rc-git-core/tests/read_only.rs` |
| Writes only in the guard's write funnel | `scripts/check.sh`, "guard write funnel" |
| Format, lint, tests, dependency policy | `scripts/check.sh` and CI |
| Everything else on this page | the author and the reviewer |
