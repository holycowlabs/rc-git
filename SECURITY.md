# Security

## Reporting a vulnerability

Report it privately through GitHub: the repository's **Security** tab, **Report a
vulnerability**. Do not open a public issue. Include what an attacker needs (a crafted
repository, a remote, a network position) and what they get.

Only the latest release is supported. A fix ships as a new release, and released copies update
themselves to it.

## Verifying a download

Every release zip is signed with the project's Developer ID, notarized by Apple, and carries a
build provenance attestation that ties it to the workflow run and the tagged commit that built
it. Check any of them before you open the app:

```sh
gh attestation verify RCGit-<version>.zip -R holycowlabs/rc-git
shasum -a 256 RCGit-<version>.zip          # compare with the release's .sha256 asset
ditto -x -k RCGit-<version>.zip . && spctl --assess --type execute --verbose=2 RCGit.app
codesign --display --verbose=2 RCGit.app   # TeamIdentifier: the team the release notes name
```

`spctl` must print `accepted` and `source=Notarized Developer ID`.

The app's own updater runs the same signature check (team, bundle identifier, notarization)
on every update before it installs it, and refuses an older or equal version.

## What rc-git promises

`docs/safety.md` is the full model: what the app reads and never writes, what each write
asks first, where a token is sent, and how a release is signed and who can publish one.
