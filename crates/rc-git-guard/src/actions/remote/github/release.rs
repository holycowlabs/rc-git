//! The updater's two reads of rc-git's own GitHub releases, for a released copy of the app. Both
//! are reads: nothing on GitHub changes, so neither has an `Action` or a challenge. Neither sends
//! a token: the release is public, and the request types they go out as
//! ([`PublicRequest`], [`FileDownload`]) have no token field, so no account's token can reach them.
//!
//! - [`latest_release`] reads `GET /repos/{owner}/{repo}/releases/latest` ("Get the latest
//!   release") from github.com's API host, and keeps its tag, its notes (neutralized as a
//!   description is), its page (only as a [`ServerLink`]) and its one asset named
//!   `RCGit-<major>.<minor>.<patch>.zip`. No such asset, or more than one, is an error, and so is
//!   an asset whose API address is not the one rc-git builds for it on the host the release was
//!   read from: the download only ever starts from github.com's API.
//! - [`download_release_asset`] asks the asset's API address for the file
//!   (`Accept: application/octet-stream`, "Get a release asset"). GitHub answers `302 Found` with
//!   where the file is kept; the address passes [`DownloadUrl::parse`] (`https://`, a public DNS
//!   name, as for a job log), and one `GET` goes there, following no redirect, its body streamed
//!   into a new file the user alone can read ([`DownloadFile`]) and refused past the size the
//!   release declares. A body shorter than that is refused too. On any failure or cancel the
//!   partial file is removed.
//!
//! What the file holds is not judged here: the caller checks its signature before it is used.

use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::api::{API_BODY_LIMIT, judge};
use super::download::DownloadUrl;
use super::host::{ApiUrl, DEV_ALLOWANCE, GitHubHost, PLAIN_HTTP};
use super::http::{
    Answered, FileDownload, FileDownloaded, Location, PublicRequest, download_to_file, send_public,
    send_public_reading_redirect,
};
use super::links::{ServerLink, server_link};
use super::text::{is_owner_name, is_repository_name, multi_line, single_line};
use super::{GitHubError, GitHubResult};
use crate::actions::remote::Cancel;
use crate::actions::write::{DownloadFile, discard_download};

/// The media type the release read asks for.
const RELEASE_ACCEPT: &str = "application/vnd.github+json";

/// The media type that makes GitHub answer an asset's API address with the file.
const ASSET_ACCEPT: &str = "application/octet-stream";

/// The largest asset rc-git downloads, in bytes, whatever the release declares.
pub const MAX_ASSET_BYTES: u64 = 1024 * 1024 * 1024;

/// The most characters of the release notes kept.
const MAX_NOTES_CHARS: usize = 65_536;

/// The most characters of the tag kept.
const MAX_TAG_CHARS: usize = 100;

/// What an asset's name starts and ends with.
const ASSET_PREFIX: &str = "RCGit-";
const ASSET_SUFFIX: &str = ".zip";

/// The longest version number part rc-git reads in an asset's name, in digits.
const MAX_PART_DIGITS: usize = 9;

/// The repository whose releases the updater reads: github.com, an owner and a name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReleaseRepo {
    host: GitHubHost,
    owner: String,
    name: String,
}

impl ReleaseRepo {
    /// `owner/name` on github.com. Owner and name must be `[A-Za-z0-9._-]+`, not `.` or `..`, the
    /// owner at most 39 characters and the name at most 100, as GitHub allows.
    ///
    /// # Errors
    /// [`GitHubError::InvalidValue`] naming the owner or the name.
    pub fn new(owner: &str, name: &str) -> GitHubResult<Self> {
        Self::on_host(GitHubHost::github_com(), owner, name)
    }

    /// `owner/name` on `host`, which must be github.com, or a loopback host under the dev
    /// allowance ([`DEV_ALLOWANCE`]), for tests against a local fake server.
    ///
    /// # Errors
    /// [`GitHubError::InvalidHost`] for any other host, and as [`ReleaseRepo::new`].
    pub fn on_host(host: GitHubHost, owner: &str, name: &str) -> GitHubResult<Self> {
        let dev_loopback = DEV_ALLOWANCE && host.is_loopback();
        if !(host.is_github_com() || dev_loopback) {
            return Err(GitHubError::InvalidHost {
                input: host.to_string(),
                reason: "rc-git reads its releases from github.com only",
            });
        }
        if !is_owner_name(owner) {
            return Err(GitHubError::InvalidValue {
                field: "release repository owner",
                value: single_line(owner, 80),
                reason: "an owner is 1 to 39 of letters, digits, '.', '_' or '-', and not . or ..",
            });
        }
        if !is_repository_name(name) {
            return Err(GitHubError::InvalidValue {
                field: "release repository name",
                value: single_line(name, 120),
                reason: "a name is 1 to 100 of letters, digits, '.', '_' or '-', and not . or ..",
            });
        }
        Ok(Self {
            host,
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    /// The host.
    #[must_use]
    pub fn host(&self) -> &GitHubHost {
        &self.host
    }

    /// The owning user or organization.
    #[must_use]
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// The repository's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    fn rest_url(&self, rest: &[&str]) -> GitHubResult<ApiUrl> {
        let mut segments = vec!["repos", self.owner.as_str(), self.name.as_str(), "releases"];
        segments.extend_from_slice(rest);
        self.host.rest_url(&segments, "")
    }
}

impl fmt::Display for ReleaseRepo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}/{}", self.host, self.owner, self.name)
    }
}

/// A repository's latest release, as GitHub's read names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    /// The tag, single-line.
    pub tag: String,
    /// The release notes, neutralized as a description is; empty when it has none.
    pub notes: String,
    /// The release's page, when GitHub named one rc-git keeps.
    pub page: Option<ServerLink>,
    /// Its one `RCGit-<major>.<minor>.<patch>.zip` asset.
    pub asset: ReleaseAsset,
}

/// A release's app archive: its name, the size the release declares, and its API address on the
/// host the release was read from. Built only by [`latest_release`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    repo: ReleaseRepo,
    name: String,
    version: (u32, u32, u32),
    size: u64,
    url: ApiUrl,
}

impl ReleaseAsset {
    /// The file name, `RCGit-<major>.<minor>.<patch>.zip`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The version its name carries: major, minor, patch.
    #[must_use]
    pub fn version(&self) -> (u32, u32, u32) {
        self.version
    }

    /// The size the release declares, in bytes: 1 to [`MAX_ASSET_BYTES`].
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Its API address, `https://api.github.com/repos/<owner>/<name>/releases/assets/<id>`.
    #[must_use]
    pub fn url(&self) -> &str {
        self.url.as_str()
    }
}

/// Why the updater has no release or no file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReleaseError {
    /// A request failed, or GitHub's release read is not one: transport, status, rate limit,
    /// cancel, a body over its cap, an answer without the fields a release has.
    #[error("{0}")]
    Failed(GitHubError),
    /// The latest release has no `RCGit-<major>.<minor>.<patch>.zip` asset.
    #[error("the latest release {tag} of {repository} has no RCGit-<version>.zip asset")]
    NoAsset {
        /// The repository, `host/owner/name`.
        repository: String,
        /// The release's tag, single-line.
        tag: String,
    },
    /// The latest release has several, so rc-git cannot tell which is the app.
    #[error(
        "the latest release {tag} of {repository} has {count} RCGit-<version>.zip assets; \
         rc-git downloads one only when it is the only one"
    )]
    SeveralAssets {
        /// The repository, `host/owner/name`.
        repository: String,
        /// The release's tag, single-line.
        tag: String,
        /// How many.
        count: usize,
    },
    /// The asset is not one rc-git downloads: its API address is not the one rc-git builds for
    /// it on the host the release was read from, or its declared size is 0 or over
    /// [`MAX_ASSET_BYTES`], or GitHub's answer lacks its id, size or address. Nothing was sent.
    #[error("asset {asset} of {repository} is refused: {reason}; nothing was downloaded")]
    AssetRefused {
        /// The repository, `host/owner/name`.
        repository: String,
        /// The asset's name.
        asset: String,
        /// Why.
        reason: String,
    },
    /// GitHub's redirect for the asset named an address rc-git does not download from. Nothing
    /// was sent to it. The address carries a signature, so only its host is named.
    #[error(
        "download {asset}: GitHub named a download address on {host} that rc-git refuses \
         ({reason}); nothing was sent there"
    )]
    DownloadRefused {
        /// The asset's name.
        asset: String,
        /// The address's host, single-line, or a phrase saying none could be read.
        host: String,
        /// What is wrong with the address.
        reason: &'static str,
    },
    /// The storage host's answer is not the asset: another status, or fewer bytes than the
    /// release declares. Only its host is named, never the signed address. The partial file
    /// was removed.
    #[error("download {asset} from {host}: {reason}")]
    Download {
        /// The asset's name.
        asset: String,
        /// The storage host.
        host: String,
        /// What it answered.
        reason: String,
    },
    /// The file could not be made where the caller asked, or a failed download's partial file
    /// could not be removed.
    #[error("download {asset} into {}: {reason}", .path.display())]
    Destination {
        /// The asset's name.
        asset: String,
        /// The folder or the file.
        path: PathBuf,
        /// What went wrong.
        reason: String,
    },
}

/// `repo`'s latest release: one token-free `GET` to github.com's API, its answer capped like
/// every API read, and its one `RCGit-<major>.<minor>.<patch>.zip` asset.
///
/// # Errors
/// [`ReleaseError::Failed`] for the request's transport, status, rate-limit, cancel and size
/// errors and an answer without a tag or an asset list; [`ReleaseError::NoAsset`],
/// [`ReleaseError::SeveralAssets`] and [`ReleaseError::AssetRefused`] as they say.
pub fn latest_release(repo: &ReleaseRepo, cancel: &Cancel) -> Result<LatestRelease, ReleaseError> {
    const OP: &str = "read the latest release";
    let url = repo.rest_url(&["latest"]).map_err(ReleaseError::Failed)?;
    let shown = url.as_str().to_owned();
    let request = PublicRequest {
        op: OP,
        url,
        accept: RELEASE_ACCEPT,
        limit: API_BODY_LIMIT,
    };
    let response = send_public(request, cancel).map_err(ReleaseError::Failed)?;
    let reply = judge(response, OP, &shown, &repo.host, &[]).map_err(ReleaseError::Failed)?;
    let malformed = |reason: &str| {
        ReleaseError::Failed(GitHubError::Malformed {
            op: OP,
            url: shown.clone(),
            reason: reason.to_owned(),
        })
    };
    let value = &reply.value;
    let Some(tag) = value.get("tag_name").and_then(Value::as_str) else {
        return Err(malformed("the release has no tag_name"));
    };
    let Some(assets) = value.get("assets").and_then(Value::as_array) else {
        return Err(malformed("the release has no assets list"));
    };
    let tag = single_line(tag, MAX_TAG_CHARS);
    let mut apps = Vec::new();
    for asset in assets {
        let name = asset.get("name").and_then(Value::as_str);
        if let Some(name) = name
            && let Some(version) = asset_version(name)
        {
            apps.push((asset, name, version));
        }
    }
    let asset = match apps.as_slice() {
        [] => {
            return Err(ReleaseError::NoAsset {
                repository: repo.to_string(),
                tag,
            });
        }
        [(asset, name, version)] => release_asset(repo, asset, name, *version)?,
        several => {
            return Err(ReleaseError::SeveralAssets {
                repository: repo.to_string(),
                tag,
                count: several.len(),
            });
        }
    };
    let notes = value
        .get("body")
        .and_then(Value::as_str)
        .map(|notes| multi_line(notes, MAX_NOTES_CHARS))
        .unwrap_or_default();
    let page = value
        .get("html_url")
        .and_then(Value::as_str)
        .and_then(|url| server_link(url, &repo.host));
    Ok(LatestRelease {
        tag,
        notes,
        page,
        asset,
    })
}

/// Downloads `asset` into a new file named after it in `dest`, and returns the file's path.
/// `dest` is made with mode 0700 when missing; an existing one must be a real folder the user
/// owns and no one else can write to, and must not hold a file of that name. `progress` hears
/// `(bytes received, bytes declared)` while the download runs, on the calling thread. On any
/// error or cancel, no file is left behind.
///
/// # Errors
/// [`ReleaseError::Failed`] for either request's transport, status, rate-limit and cancel
/// errors, a body over the declared size ([`GitHubError::TooLarge`]), a redirect from the storage
/// host ([`GitHubError::Redirected`], never followed), and GitHub answering the asset's address
/// without a redirect ([`GitHubError::Malformed`]); [`ReleaseError::DownloadRefused`] for an
/// address the download refuses; [`ReleaseError::Download`] for a storage answer that is not the
/// asset; [`ReleaseError::Destination`] for a `dest` or file refused or a partial file left.
pub fn download_release_asset(
    asset: &ReleaseAsset,
    dest: &Path,
    cancel: &Cancel,
    progress: &dyn Fn(u64, u64),
) -> Result<PathBuf, ReleaseError> {
    const OP: &str = "download the update";
    let Ok(limit) = usize::try_from(asset.size) else {
        return Err(refused(asset, "its size does not fit in memory addresses"));
    };
    let location = asset_location(OP, asset, cancel)?;
    let url = DownloadUrl::parse(location.text(), PLAIN_HTTP).map_err(|refused| {
        ReleaseError::DownloadRefused {
            asset: asset.name.clone(),
            host: refused
                .host
                .unwrap_or_else(|| "an address rc-git could not read".to_owned()),
            reason: refused.reason,
        }
    })?;
    let host = single_line(url.host(), 300);
    let file =
        DownloadFile::create(dest, &asset.name).map_err(|refused| ReleaseError::Destination {
            asset: asset.name.clone(),
            path: refused.path,
            reason: refused.reason,
        })?;
    let path = file.path().to_owned();
    let request = FileDownload {
        op: OP,
        url,
        limit,
        file,
    };
    let done = download_to_file(request, cancel, &|received| progress(received, asset.size));
    let judged = match done {
        Ok(done) => judge_download(done, asset, &host),
        Err(error) => Err(ReleaseError::Failed(error)),
    };
    match judged {
        Ok(()) => Ok(path),
        Err(error) => Err(discarded(error, asset, &path)),
    }
}

/// Where GitHub keeps `asset`: a token-free `GET` of its API address asking for the file, whose
/// answer is a redirect. Nothing here follows it; the `Location` comes back unjudged, a secret.
fn asset_location(
    op: &'static str,
    asset: &ReleaseAsset,
    cancel: &Cancel,
) -> Result<Location, ReleaseError> {
    let shown = asset.url.as_str().to_owned();
    let request = PublicRequest {
        op,
        url: asset.url.clone(),
        accept: ASSET_ACCEPT,
        limit: API_BODY_LIMIT,
    };
    let malformed = |reason: String| {
        ReleaseError::Failed(GitHubError::Malformed {
            op,
            url: shown.clone(),
            reason,
        })
    };
    match send_public_reading_redirect(request, cancel).map_err(ReleaseError::Failed)? {
        Answered::Redirect {
            status: 301 | 302 | 303 | 307 | 308,
            location: Some(location),
        } => Ok(location),
        Answered::Redirect { status, .. } => Err(malformed(format!(
            "GitHub answered HTTP {status} without the address of the asset"
        ))),
        Answered::Response(response) => {
            judge(response, op, &shown, &asset.repo.host, &[]).map_err(ReleaseError::Failed)?;
            Err(malformed(
                "GitHub answered without redirecting to the asset".to_owned(),
            ))
        }
    }
}

/// Whether the storage host's answer is the whole asset: a `200` with exactly the declared size.
fn judge_download(
    done: FileDownloaded,
    asset: &ReleaseAsset,
    host: &str,
) -> Result<(), ReleaseError> {
    let failed = |reason: String| ReleaseError::Download {
        asset: asset.name.clone(),
        host: host.to_owned(),
        reason,
    };
    if done.status != 200 {
        return Err(failed(format!(
            "the storage host answered HTTP {}",
            done.status
        )));
    }
    if done.received != asset.size {
        return Err(failed(format!(
            "the storage host sent {} bytes, not the {} the release declares",
            done.received, asset.size
        )));
    }
    Ok(())
}

/// `error`, once the partial file at `path` is removed; if it cannot be, the error says so.
fn discarded(error: ReleaseError, asset: &ReleaseAsset, path: &Path) -> ReleaseError {
    match discard_download(path) {
        Ok(()) => error,
        Err(removal) => ReleaseError::Destination {
            asset: asset.name.clone(),
            path: path.to_owned(),
            reason: format!("{error}; the partial file could not be removed: {removal}"),
        },
    }
}

/// [`ReleaseError::AssetRefused`] for `asset`.
fn refused(asset: &ReleaseAsset, reason: &str) -> ReleaseError {
    ReleaseError::AssetRefused {
        repository: asset.repo.to_string(),
        asset: asset.name.clone(),
        reason: reason.to_owned(),
    }
}

/// The asset `value` (named `name`, carrying `version`) as rc-git downloads it: its API address
/// must be the one rc-git builds from its id on `repo`'s host, and its size 1 to
/// [`MAX_ASSET_BYTES`].
fn release_asset(
    repo: &ReleaseRepo,
    value: &Value,
    name: &str,
    version: (u32, u32, u32),
) -> Result<ReleaseAsset, ReleaseError> {
    let refuse = |reason: String| ReleaseError::AssetRefused {
        repository: repo.to_string(),
        asset: name.to_owned(),
        reason,
    };
    let id = value.get("id").and_then(Value::as_u64);
    let size = value.get("size").and_then(Value::as_u64);
    let url = value.get("url").and_then(Value::as_str);
    let (Some(id), Some(size), Some(url)) = (id, size, url) else {
        return Err(refuse(
            "GitHub's answer lacks its id, size or address".to_owned(),
        ));
    };
    if size == 0 || size > MAX_ASSET_BYTES {
        return Err(refuse(format!(
            "it declares {size} bytes; rc-git downloads 1 to {MAX_ASSET_BYTES}"
        )));
    }
    let expected = repo
        .rest_url(&["assets", &id.to_string()])
        .map_err(ReleaseError::Failed)?;
    if url != expected.as_str() {
        return Err(refuse(format!(
            "its address is not {}, on the host the release was read from",
            expected.as_str()
        )));
    }
    Ok(ReleaseAsset {
        repo: repo.clone(),
        name: name.to_owned(),
        version,
        size,
        url: expected,
    })
}

/// The version an app asset's name carries: `RCGit-<major>.<minor>.<patch>.zip`, each part 1 to
/// 9 digits with no leading zero (but `0` itself); `None` for any other name.
fn asset_version(name: &str) -> Option<(u32, u32, u32)> {
    let version = name
        .strip_prefix(ASSET_PREFIX)?
        .strip_suffix(ASSET_SUFFIX)?;
    let mut parts = version.split('.');
    let mut next = || {
        let part = parts.next()?;
        let plain = !part.is_empty()
            && part.len() <= MAX_PART_DIGITS
            && part.bytes().all(|b| b.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'));
        plain.then(|| part.parse().ok()).flatten()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_app_archive_s_exact_name_carries_a_version() {
        assert_eq!(asset_version("RCGit-1.2.3.zip"), Some((1, 2, 3)));
        assert_eq!(asset_version("RCGit-0.10.0.zip"), Some((0, 10, 0)));
        assert_eq!(
            asset_version("RCGit-999999999.0.1.zip"),
            Some((999_999_999, 0, 1))
        );
        for name in [
            "RCGit-1.2.zip",
            "RCGit-1.2.3.4.zip",
            "RCGit-01.2.3.zip",
            "RCGit-1.2.3.zip.sig",
            "RCGit-1.2.3.tar.gz",
            "rcgit-1.2.3.zip",
            "RCGit-v1.2.3.zip",
            "RCGit-1..3.zip",
            "RCGit-1.2.-3.zip",
            "RCGit-1.2.+3.zip",
            "RCGit-1000000000.0.0.zip",
            "RCGit-1.2.3.zip ",
            "x/RCGit-1.2.3.zip",
        ] {
            assert_eq!(asset_version(name), None, "{name}");
        }
    }

    #[test]
    fn a_release_repository_is_on_github_com_with_github_s_names() {
        let repo = ReleaseRepo::new("holycowlabs", "rc-git").unwrap();
        assert!(repo.host().is_github_com());
        assert_eq!(repo.to_string(), "github.com/holycowlabs/rc-git");
        assert_eq!(
            repo.rest_url(&["latest"]).unwrap().as_str(),
            "https://api.github.com/repos/holycowlabs/rc-git/releases/latest"
        );
        for (owner, name) in [
            ("", "rc-git"),
            ("..", "rc-git"),
            ("a/b", "rc-git"),
            (&"o".repeat(40) as &str, "rc-git"),
            ("holycowlabs", ""),
            ("holycowlabs", "."),
            ("holycowlabs", "rc git"),
            ("holycowlabs", "rc-git?x=1"),
            ("holycowlabs", &"n".repeat(101)),
        ] {
            assert!(
                matches!(
                    ReleaseRepo::new(owner, name),
                    Err(GitHubError::InvalidValue { .. })
                ),
                "{owner}/{name}"
            );
        }
        let enterprise = GitHubHost::parse("github.example.com").unwrap();
        assert!(matches!(
            ReleaseRepo::on_host(enterprise, "o", "n"),
            Err(GitHubError::InvalidHost { .. })
        ));
        let loopback = GitHubHost::parse("127.0.0.1:4010").unwrap();
        assert!(ReleaseRepo::on_host(loopback, "o", "n").is_ok());
    }
}
