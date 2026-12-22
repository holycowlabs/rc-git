# Security

## Reporting a vulnerability

Report it privately through GitHub: the repository's **Security** tab, **Report a
vulnerability**. Do not open a public issue. Include what an attacker needs (a crafted
repository, a remote, a network position) and what they get.

Only the latest release is supported. A fix ships as a new release.

## Verifying a download

Every release disk image, and the app in it and in the release zip, is signed with the
project's Developer ID and notarized by Apple. The release notes name the team and both
notarizations, and GitHub lists each download's SHA-256 beside it. Check them before you open
the app:

```sh
shasum -a 256 RCGit-<version>.dmg          # compare with the digest the release lists
spctl --assess --type open --context context:primary-signature --verbose=2 RCGit-<version>.dmg
hdiutil attach -nobrowse -readonly RCGit-<version>.dmg   # prints the mount point, /Volumes/RCGit
spctl --assess --type execute --verbose=2 /Volumes/RCGit/RCGit.app
codesign --display --verbose=2 /Volumes/RCGit/RCGit.app   # TeamIdentifier: the notes' team
```

Use the mount point `hdiutil` prints if it is not `/Volumes/RCGit`.

Each `spctl` must print `accepted` and `source=Notarized Developer ID`.

The app's own updater checks every update before it installs it: the bundle must be signed by
the team in `RELEASE_TEAM_ID` (`crates/rc-git-kit/src/app_build.rs`) with a Developer ID
certificate that is not revoked, carry the release bundle identifier, be notarized, pass
Gatekeeper's assessment, and be newer than the running version.

## What rc-git promises

`docs/safety.md` is the full model: what the app reads and never writes, what each write
asks first, where a token is sent, and how a release is signed and who can publish one.
