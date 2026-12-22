---
title: "A protected GitHub environment does not keep a CI signing key from a stolen admin token"
date: 2026-12-21
category: architecture-patterns
module: .github/workflows/release.yml
problem_type: architecture_pattern
component: infrastructure
severity: high
related_components:
  - scripts/sign-release.sh
  - scripts/secure-repo.sh
  - scripts/check.sh
applies_when:
  - "Considering moving release signing or notarization into GitHub Actions"
  - "Adding an Actions secret or an environment to rc-git"
  - "Relying on an environment's required reviewer, a tag ruleset or a branch policy to protect a secret"
tags:
  - release
  - code-signing
  - developer-id
  - notarization
  - github-actions
  - environments
  - secrets
  - attestation
---

# A protected GitHub environment does not keep a CI signing key from a stolen admin token

## Context

The first release pipeline (on this branch, before the local-signing commit) signed in CI.
A pushed `v*` tag ran `release.yml`. Its build job had no secrets. A second job in a `release`
environment imported the Developer ID `.p12` and the notary key and signed. The environment
had a required reviewer and deployed only from `v*` tags. A tag ruleset let only admins create
`v*` tags. The plan's docs said a stolen token "still cannot publish without that person's
click in the web UI".

A read-only security review, given the commit range and attacker models, showed that claim
false for a stolen token of a repository admin. Every org owner of holycowlabs is one.

## What Didn't Work

Each guard falls to the same token:

- **The required reviewer.** Per GitHub's REST docs ("Review pending deployments for a
  workflow run"), a reviewer can approve through the API, not only the web UI:
  `POST /repos/{owner}/{repo}/actions/runs/{run_id}/pending_deployments`. As this session's
  review read it, any token of the reviewer with repo scope can call it, including the `gh`
  CLI's stored token.
- **The tag ruleset.** It lists admins as bypass actors so the maintainer can tag. An admin
  token can also edit or delete the ruleset.
- **The environment's tag policy.** `secure-repo.sh` set only the name pattern `v*`, and per
  GitHub's docs on deployment tag policies a policy matches names. Nothing in it checks that the
  tag's commit is on `master`.
- **The workflow's own "on master" check.** It runs from the tagged commit, so an attacker who
  tags a branch commit writes that check too.
- **`can_admins_bypass`.** Per GitHub's environments API it defaults to true, and
  `secure-repo.sh` did not set it. Turning it
  off would not help: the same token approves the deployment anyway.

The attack:

1. Push a branch whose `release.yml` prints or posts the secrets.
2. Tag it `v9.9.9`.
3. Approve the deployment through the API.

A dedicated admin account with no tokens would close this, but the maintainer would then run
the org through a second account.

## Guidance

**Rule: no Apple signing or notary key is ever an Actions secret. GitHub builds and attests;
the maintainer's Mac verifies the attestation, then signs, notarizes and publishes.**

- `.github/workflows/release.yml` builds the unsigned bundle with no secret. A second job,
  which runs no project code, attests it with `actions/attest`. That job has `id-token:
  write`; the build job does not, so no crate's build script can mint the OIDC token.
- `scripts/sign-release.sh <tag>` runs on the Mac:
  1. Refuses a tag not on `origin/master`, and any commit since the previous release that
     came through no pull request merged into `master`.
  2. Downloads the run's artifact.
  3. Runs `gh attestation verify` with the exact `--cert-identity` of `release.yml` at the
     tag, `--source-ref refs/tags/<tag>`, `--source-digest <commit>` and
     `--deny-self-hosted-runners`. A build from a branch workflow, or another commit, fails
     here. The attest job checks separately that the build job ran on a GitHub-hosted
     runner, since the certificate names only the attest job's runner.
  4. Lists the commits since the previous release and waits for the maintainer to type the
     tag, unless `scripts/release.sh` already had it typed before pushing the tag.
  5. Signs with the keychain identity of `RELEASE_TEAM_ID`, notarizes the app and its disk
     image through a notarytool keychain profile, and creates a draft release.
- `scripts/check.sh` ("no secrets in workflows") fails on any `secrets.` or `secrets[` in
  `.github/workflows`.
- `scripts/secure-repo.sh --check` fails when any Actions secret, at repository or environment
  level, is named like an Apple credential. It also fails when the secret list cannot be read.

## Why This Matters

Whoever holds the Developer ID key can ship code that every installed copy trusts. The updater
installs any newer bundle with the release identifier, signed by `RELEASE_TEAM_ID` and
notarized. A secret on GitHub is only as
safe as the weakest admin credential, and those include long-lived CLI tokens. With the key
on the Mac, a repository takeover can build what it likes, but the maintainer refuses to sign
it and Gatekeeper and the updater refuse to run it.

## When to Apply

- Any proposal to automate signing or notarization in CI.
- Any new Actions secret. The check fails, and the reason must survive this doc.
- Reviewing a claim that an approval step protects a secret: ask whether an API call that a
  stolen token can make satisfies it.

## Examples

Before, a publish job read secrets in a reviewed environment:

```yaml
environment: release
env:
  DEVELOPER_ID_P12: ${{ secrets.DEVELOPER_ID_P12 }}
```

After, the job reads nothing secret, and the Mac signs:

```sh
git push origin v0.1.912
scripts/sign-release.sh v0.1.912
```

## Verified By

- A read-only security review on 2026-12-21 traced the attack.
- `scripts/tests/sign-release.test.sh` runs the main refusals of `sign-release.sh` against
  fake `gh`, `security`, `codesign`, `xcrun` and `spctl`. A failed attestation, a tag off `master` and a
  mismatched commit stamp each stop the script before signing. Disabling the attestation or
  the `master` check makes the test fail.
- The `scripts/check.sh` step passes on the current tree. In a copy, it fails on an injected
  `${{ secrets.X }}` and on an injected `${{ secrets['X'] }}`.
- Not yet run against real Apple or GitHub services: unverified end to end.

## Related

- `docs/safety.md`, "Release signing": the threat model and the incident runbook.
- `.claude/rules/release.md`: the rule line.
- `docs/solutions/runtime-errors/userdefaults-handover-race-self-update-relaunch.md`: the
  relaunch the updater reuses.
