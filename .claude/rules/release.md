---
description: how releases are built, signed and published, and where the signing keys may live
paths:
  - .github/workflows/**
  - scripts/sign-release.sh
  - scripts/secure-repo.sh
  - scripts/notary-audit.sh
  - scripts/build-app.sh
---

# Releases

- Never put an Apple signing or notary key in an Actions secret, and never sign in CI: a stolen
  repo-admin token can push a workflow, tag it and approve its environment through the API.
  `scripts/sign-release.sh` builds the tag in a fresh worktree on the maintainer's Mac, never
  the working tree, and signs there. `scripts/check.sh` fails on any `secrets.` in a workflow
  (`docs/solutions/architecture-patterns/ci-signing-secret-reachable-by-stolen-admin-token.md`).
