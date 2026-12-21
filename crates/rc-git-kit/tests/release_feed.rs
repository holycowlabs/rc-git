//! The live release feed against testkit's fake GitHub host and storage host: the newest
//! release read, the version checks between the tag and its zip, and the download of the zip
//! the last read found.

#![expect(
    clippy::unwrap_used,
    reason = "helpers outside the tests unwrap fixture setup"
)]

use std::sync::Mutex;

use rc_git_guard::actions::github::{GitHubHost, ReleaseRepo};
use rc_git_kit::guard_bridge::CancelToken;
use rc_git_kit::release_update::{GitHubReleases, ReleaseFeed, ReleaseVersion};
use rc_git_testkit::Fixture;
use rc_git_testkit::github::{GitHubServer, LogsAnswer, StorageBehaviour, StorageServer};

const REPOSITORY: &str = "octo/rc-git";

fn feed(server: &GitHubServer) -> GitHubReleases {
    let host = GitHubHost::parse(&server.host()).unwrap();
    GitHubReleases::new(ReleaseRepo::on_host(host, "octo", "rc-git").unwrap())
}

fn publish(server: &GitHubServer, tag: &str, zip: &str, size: usize, storage: &StorageServer) {
    let url = format!(
        "{}/api/v3/repos/{REPOSITORY}/releases/assets/9",
        server.origin()
    );
    // Only plain ASCII goes in, so the JSON needs no escaping.
    let origin = server.origin();
    let release = format!(
        r#"{{"tag_name":"{tag}","body":"Fixed a thing","html_url":"{origin}/{REPOSITORY}/releases/tag/{tag}","assets":[{{"id":9,"name":"{zip}","size":{size},"url":"{url}"}}]}}"#
    );
    server.script_latest_release(REPOSITORY, "200 OK", &release);
    server.script_release_asset(
        REPOSITORY,
        9,
        LogsAnswer::Redirect {
            status: "302 Found",
            location: format!(
                "{}/asset/{zip}?X-Amz-Signature=abcdefgh12345678",
                storage.origin()
            ),
        },
    );
}

fn storage(body: &[u8]) -> StorageServer {
    StorageServer::start(StorageBehaviour::Answer {
        status: "200 OK",
        headers: Vec::new(),
        body: body.to_vec(),
    })
}

#[test]
fn the_newest_release_is_read_and_its_zip_downloaded() {
    let server = GitHubServer::start();
    let body = b"PK\x03\x04 release zip".to_vec();
    let store = storage(&body);
    publish(&server, "v0.1.50", "RCGit-0.1.50.zip", body.len(), &store);
    let feed = feed(&server);
    let cancel = CancelToken::new();

    let found = feed.latest(&cancel).unwrap();
    assert_eq!(found.version, ReleaseVersion::parse("0.1.50").unwrap());
    assert!(found.notes.contains("a thing"), "{}", found.notes);
    assert!(
        found.page.ends_with("/releases/tag/v0.1.50"),
        "{}",
        found.page
    );

    let fx = Fixture::empty_dir();
    let heard = Mutex::new(Vec::new());
    let zip = feed
        .fetch_zip(
            found.version,
            &fx.path().join("updates"),
            &cancel,
            &|now, of| {
                heard.lock().unwrap().push((now, of));
            },
        )
        .unwrap();
    assert_eq!(std::fs::read(zip).unwrap(), body);
    let size = body.len() as u64;
    assert_eq!(heard.lock().unwrap().last(), Some(&(size, size)));
}

#[test]
fn a_tag_that_is_not_a_version_is_refused() {
    let server = GitHubServer::start();
    let store = storage(b"zip");
    publish(&server, "nightly", "RCGit-0.1.50.zip", 3, &store);
    let error = feed(&server).latest(&CancelToken::new()).unwrap_err();
    assert!(error.contains("is not v<major>.<minor>.<patch>"), "{error}");
}

#[test]
fn a_zip_of_another_version_than_its_tag_is_refused() {
    let server = GitHubServer::start();
    let store = storage(b"zip");
    publish(&server, "v0.1.50", "RCGit-0.1.49.zip", 3, &store);
    let error = feed(&server).latest(&CancelToken::new()).unwrap_err();
    assert!(error.contains("a zip of another version"), "{error}");
}

#[test]
fn a_download_needs_the_version_the_last_read_found() {
    let server = GitHubServer::start();
    let store = storage(b"zip");
    let feed = feed(&server);
    let fx = Fixture::empty_dir();
    let cancel = CancelToken::new();
    let version = ReleaseVersion::parse("0.1.50").unwrap();
    let error = feed
        .fetch_zip(version, fx.path(), &cancel, &|_, _| {})
        .unwrap_err();
    assert_eq!(error, "check for updates first");

    publish(&server, "v0.1.51", "RCGit-0.1.51.zip", 3, &store);
    feed.latest(&cancel).unwrap();
    let error = feed
        .fetch_zip(version, fx.path(), &cancel, &|_, _| {})
        .unwrap_err();
    assert!(error.contains("now v0.1.51, not 0.1.50"), "{error}");
    assert_eq!(server.asset_requests(REPOSITORY, 9), 0);
}
