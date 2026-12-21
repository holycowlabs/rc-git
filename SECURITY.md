# Security

## Reporting a vulnerability

Report it privately through GitHub: the repository's **Security** tab, **Report a
vulnerability**. Do not open a public issue. Include what an attacker needs (a crafted
repository, a remote, a network position) and what they get.

Only the latest release is supported. A fix ships as a new release.

## Verifying a download

Every release zip is signed with the project's Developer ID and notarized by Apple. The
release notes name the team and the notarization. Check them before you open the app:

```sh
shasum -a 256 RCGit-<version>.zip          # compare with the release's .sha256 asset
ditto -x -k RCGit-<version>.zip . && spctl --assess --type execute --verbose=2 RCGit.app
codesign --display --verbose=2 RCGit.app   # TeamIdentifier: the team the release notes name
```

`spctl` must print `accepted` and `source=Notarized Developer ID`.

The app's own updater checks every update before it installs it: the bundle must be signed by
the team in `RELEASE_TEAM_ID` (`crates/rc-git-kit/src/app_build.rs`) with a Developer ID
certificate that is not revoked, carry the release bundle identifier, be notarized, pass
Gatekeeper's assessment, and be newer than the running version.

## What rc-git promises

`docs/safety.md` is the full model: what the app reads and never writes, what each write
asks first, where a token is sent, and how a release is signed and who can publish one.
