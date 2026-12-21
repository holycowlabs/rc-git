//! The updater's release read and asset download against the testkit's fake GitHub host, which
//! answers a release read only without a token, and a second fake standing in for the storage
//! host GitHub's redirect names, which records every request's headers.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rc_git_testkit::Fixture;
use rc_git_testkit::github::{GitHubServer, LogsAnswer, StorageBehaviour, StorageServer};
use serde_json::{Value, json};

use super::*;
use crate::actions::remote::Cancel;

const OWNER: &str = "octo";
const NAME: &str = "rc-git";
const REPOSITORY: &str = "octo/rc-git";
const ASSET: u64 = 77;
const ZIP: &str = "RCGit-1.2.3.zip";
const SIGNATURE: &str = "c2lnbmF0dXJlLXNlY3JldC0xMjM0NTY3ODkw";

fn repo(server: &GitHubServer) -> ReleaseRepo {
    let host = GitHubHost::parse(&server.host()).unwrap();
    ReleaseRepo::on_host(host, OWNER, NAME).unwrap()
}

/// The API address of asset `id` on `server`.
fn asset_url(server: &GitHubServer, id: u64) -> String {
    format!(
        "{}/api/v3/repos/{REPOSITORY}/releases/assets/{id}",
        server.origin()
    )
}

fn asset_json(server: &GitHubServer, id: u64, name: &str, size: usize) -> Value {
    json!({ "id": id, "name": name, "size": size, "url": asset_url(server, id),
        "browser_download_url": format!("https://github.com/{REPOSITORY}/releases/download/v1.2.3/{name}") })
}

fn release_json(server: &GitHubServer, assets: &[Value]) -> String {
    json!({
        "tag_name": "v1.2.3\u{202e}",
        "body": "## Fixed\r\n- a \u{1b}[31mthing\u{1b}[0m\u{200b}",
        "html_url": format!("{}/{REPOSITORY}/releases/tag/v1.2.3", server.origin()),
        "assets": assets,
    })
    .to_string()
}

/// The signed address of the asset on `storage`.
fn signed(storage: &StorageServer) -> String {
    format!(
        "{}/github-production-release-asset/{ZIP}?X-Amz-Signature={SIGNATURE}",
        storage.origin()
    )
}

/// The latest release on `server` with the one app archive of `size` bytes, its address
/// redirecting to `location`.
fn script(server: &GitHubServer, size: usize, location: &str) {
    let assets = [
        json!({ "id": 5, "name": "RCGit-1.2.3.dmg", "size": 3, "url": asset_url(server, 5) }),
        asset_json(server, ASSET, ZIP, size),
        json!({ "id": 6, "name": "RCGit-1.2.3.zip.sig", "size": 3, "url": asset_url(server, 6) }),
    ];
    server.script_latest_release(REPOSITORY, "200 OK", &release_json(server, &assets));
    redirect_to(server, location);
}

fn redirect_to(server: &GitHubServer, location: &str) {
    server.script_release_asset(
        REPOSITORY,
        ASSET,
        LogsAnswer::Redirect {
            status: "302 Found",
            location: location.to_owned(),
        },
    );
}

/// The archive's bytes, `size` of them.
fn archive(size: usize) -> Vec<u8> {
    b"PK\x03\x04zip"
        .iter()
        .copied()
        .cycle()
        .take(size)
        .collect()
}

fn latest(server: &GitHubServer) -> Result<LatestRelease, ReleaseError> {
    latest_release(&repo(server), &Cancel::new())
}

/// Downloads the latest release's archive into `dest`, checking that no message carries the
/// signed address; the answer and every progress report.
fn fetch_update(
    server: &GitHubServer,
    dest: &Path,
    cancel: &Cancel,
) -> (Result<PathBuf, ReleaseError>, Vec<(u64, u64)>) {
    let release = latest(server).unwrap();
    let heard = Mutex::new(Vec::new());
    let progress = |received, total| heard.lock().unwrap().push((received, total));
    let result = download_release_asset(&release.asset, dest, cancel, &progress);
    let printed = match &result {
        Ok(path) => format!("{path:?}"),
        Err(error) => format!("{error} {error:?}"),
    };
    for secret in [
        SIGNATURE,
        "X-Amz-Signature",
        "github-production-release-asset",
    ] {
        assert!(!printed.contains(secret), "{secret}: {printed}");
    }
    (result, heard.into_inner().unwrap())
}

/// Whether `dest` holds no file.
fn empty(dest: &Path) -> bool {
    std::fs::read_dir(dest).map_or(true, |mut entries| entries.next().is_none())
}

/// Asserts that no request `server` or `storage` received carried a token or a GitHub token
/// header of any spelling.
fn no_token_sent(server: &GitHubServer, storage: &StorageServer) {
    for request in server.recorded().iter().chain(storage.recorded().iter()) {
        for (name, value) in &request.headers {
            assert!(
                !name.contains("auth") && !value.contains("Bearer") && !value.contains("token"),
                "{}: {name}: {value}",
                request.target
            );
        }
    }
}

#[test]
fn the_latest_release_is_read_without_a_token_and_its_one_archive_kept() {
    let server = GitHubServer::start();
    script(&server, 10, "https://unused.example.com/x");
    let release = latest(&server).unwrap();
    assert_eq!(release.tag, "v1.2.3\\u{202e}");
    assert_eq!(release.notes, "## Fixed\n- a thing\\u{200b}");
    assert_eq!(
        release.page,
        Some(ServerLink::OnHost(format!(
            "{}/{REPOSITORY}/releases/tag/v1.2.3",
            server.origin()
        )))
    );
    let asset = &release.asset;
    assert_eq!(
        (asset.name(), asset.version(), asset.size()),
        (ZIP, (1, 2, 3), 10)
    );
    assert_eq!(asset.url(), asset_url(&server, ASSET));
    assert_eq!(server.release_reads(REPOSITORY), 1);
    let read = &server.recorded()[0];
    assert_eq!(read.header("authorization"), None);
    assert_eq!(read.header("accept"), Some("application/vnd.github+json"));
    assert_eq!(
        server.asset_requests(REPOSITORY, ASSET),
        0,
        "a read downloads nothing"
    );
}

#[test]
fn a_release_without_exactly_one_archive_is_refused() {
    let server = GitHubServer::start();
    let other =
        json!({ "id": 5, "name": "RCGit-1.2.3.dmg", "size": 3, "url": asset_url(&server, 5) });
    server.script_latest_release(REPOSITORY, "200 OK", &release_json(&server, &[other]));
    let Err(ReleaseError::NoAsset { repository, tag }) = latest(&server) else {
        panic!("no archive");
    };
    assert_eq!(repository, format!("{}/{REPOSITORY}", server.host()));
    assert_eq!(tag, "v1.2.3\\u{202e}");
    let two = [
        asset_json(&server, ASSET, ZIP, 10),
        asset_json(&server, 78, "RCGit-1.2.4.zip", 10),
    ];
    server.script_latest_release(REPOSITORY, "200 OK", &release_json(&server, &two));
    assert!(
        matches!(
            latest(&server),
            Err(ReleaseError::SeveralAssets { count: 2, .. })
        ),
        "two archives"
    );
    server.script_latest_release(REPOSITORY, "200 OK", r#"{"tag_name":"v1"}"#);
    assert!(matches!(
        latest(&server),
        Err(ReleaseError::Failed(GitHubError::Malformed { .. }))
    ));
    server.script_latest_release(REPOSITORY, "404 Not Found", r#"{"message":"Not Found"}"#);
    assert!(matches!(
        latest(&server),
        Err(ReleaseError::Failed(GitHubError::Status {
            status: 404,
            ..
        }))
    ));
}

#[test]
fn an_archive_whose_address_or_size_rc_git_does_not_download_is_refused() {
    let server = GitHubServer::start();
    let elsewhere =
        format!("https://evil.example/api/v3/repos/{REPOSITORY}/releases/assets/{ASSET}");
    let another_id = asset_url(&server, ASSET + 1);
    let another_repo = format!(
        "{}/api/v3/repos/octo/other/releases/assets/{ASSET}",
        server.origin()
    );
    for (url, size) in [
        (elsewhere.as_str(), json!(10)),
        (another_id.as_str(), json!(10)),
        (another_repo.as_str(), json!(10)),
        (&asset_url(&server, ASSET), json!(0)),
        (&asset_url(&server, ASSET), json!(MAX_ASSET_BYTES + 1)),
        (&asset_url(&server, ASSET), json!(-1)),
    ] {
        let asset = json!({ "id": ASSET, "name": ZIP, "size": size, "url": url });
        server.script_latest_release(REPOSITORY, "200 OK", &release_json(&server, &[asset]));
        let result = latest(&server);
        let Err(ReleaseError::AssetRefused { asset, .. }) = &result else {
            panic!("{url} {size}: {result:?}");
        };
        assert_eq!(asset, ZIP);
        assert!(!result.unwrap_err().to_string().contains("evil.example"));
    }
    assert_eq!(server.asset_requests(REPOSITORY, ASSET), 0);
}

#[test]
fn the_archive_is_downloaded_through_one_redirect_without_a_token() {
    let server = GitHubServer::start();
    let body = archive(70_000);
    let storage = StorageServer::start(StorageBehaviour::Answer {
        status: "200 OK",
        headers: Vec::new(),
        body: body.clone(),
    });
    script(&server, body.len(), &signed(&storage));
    let fx = Fixture::empty_dir();
    let dest = fx.path().join("updates");
    let (result, heard) = fetch_update(&server, &dest, &Cancel::new());
    let path = result.unwrap();
    assert_eq!(path, dest.join(ZIP));
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert_eq!(heard.last(), Some(&(70_000, 70_000)));
    assert_eq!(server.asset_requests(REPOSITORY, ASSET), 1);
    let asset_read = server
        .recorded()
        .into_iter()
        .find(|request| request.target.ends_with("/releases/assets/77"))
        .unwrap();
    assert_eq!(
        asset_read.header("accept"),
        Some("application/octet-stream")
    );
    let downloads = storage.recorded();
    assert_eq!(
        downloads.len(),
        1,
        "exactly one request to the storage host"
    );
    assert_eq!(
        downloads[0].target,
        format!("/github-production-release-asset/{ZIP}?X-Amz-Signature={SIGNATURE}")
    );
    assert_eq!(downloads[0].header("x-github-api-version"), None);
    assert_eq!(downloads[0].header("range"), None);
    no_token_sent(&server, &storage);
}

#[test]
fn a_redirect_from_the_storage_host_is_refused_and_never_followed() {
    let server = GitHubServer::start();
    let second = StorageServer::start(StorageBehaviour::Answer {
        status: "200 OK",
        headers: Vec::new(),
        body: archive(10),
    });
    let storage = StorageServer::start(StorageBehaviour::Answer {
        status: "302 Found",
        headers: vec![("Location".to_owned(), signed(&second))],
        body: Vec::new(),
    });
    script(&server, 10, &signed(&storage));
    let fx = Fixture::empty_dir();
    let (result, _) = fetch_update(&server, fx.path(), &Cancel::new());
    let Err(ReleaseError::Failed(error @ GitHubError::Redirected { status: 302, .. })) = &result
    else {
        panic!("{result:?}");
    };
    assert!(error.to_string().contains(&storage.origin()), "{error}");
    assert_eq!((storage.requests(), second.requests()), (1, 0));
    assert!(empty(fx.path()), "the partial file is removed");
}

#[test]
fn a_download_address_rc_git_refuses_gets_no_request_and_no_file() {
    let server = GitHubServer::start();
    let storage = StorageServer::start(StorageBehaviour::Answer {
        status: "200 OK",
        headers: Vec::new(),
        body: archive(10),
    });
    let origin = storage.origin();
    let at = origin.trim_start_matches("http://").to_owned();
    let port = at.rsplit_once(':').unwrap().1.to_owned();
    let fx = Fixture::empty_dir();
    let dest = fx.path().join("updates");
    for location in [
        format!("https://10.0.0.1/x?sig={SIGNATURE}"),
        format!("https://169.254.169.254/latest?sig={SIGNATURE}"),
        format!("https://[::1]:{port}/x?sig={SIGNATURE}"),
        format!("https://printer.local/x?sig={SIGNATURE}"),
        format!("https://localhost.localdomain.localhost/x?sig={SIGNATURE}"),
        format!("https://intranet-host/x?sig={SIGNATURE}"),
        format!("http://storage.example:{port}/x?sig={SIGNATURE}"),
        format!("http://127.0.0.2:{port}/x?sig={SIGNATURE}"),
        format!("http://user:{SIGNATURE}@{at}/x"),
        format!("ftp://{at}/x?sig={SIGNATURE}"),
        format!("/x?sig={SIGNATURE}"),
    ] {
        script(&server, 10, &location);
        let (result, _) = fetch_update(&server, &dest, &Cancel::new());
        assert!(
            matches!(result, Err(ReleaseError::DownloadRefused { .. })),
            "{location}: {result:?}"
        );
        assert!(!dest.exists(), "{location}: nothing was made");
    }
    assert_eq!(storage.requests(), 0, "no refused address was contacted");
}

#[test]
fn a_body_longer_than_the_declared_size_is_refused_and_its_file_removed() {
    let server = GitHubServer::start();
    let storage = StorageServer::start(StorageBehaviour::Answer {
        status: "200 OK",
        headers: Vec::new(),
        body: archive(15),
    });
    script(&server, 10, &signed(&storage));
    let fx = Fixture::empty_dir();
    let (result, _) = fetch_update(&server, fx.path(), &Cancel::new());
    assert!(
        matches!(
            result,
            Err(ReleaseError::Failed(GitHubError::TooLarge {
                limit: 10,
                ..
            }))
        ),
        "a declared length over the size: {result:?}"
    );
    assert!(empty(fx.path()));
    storage.set(StorageBehaviour::Streamed { bytes: 200_000 });
    script(&server, 100_000, &signed(&storage));
    let (result, _) = fetch_update(&server, fx.path(), &Cancel::new());
    assert!(
        matches!(
            result,
            Err(ReleaseError::Failed(GitHubError::TooLarge {
                limit: 100_000,
                ..
            }))
        ),
        "a body without a length that runs over: {result:?}"
    );
    assert!(empty(fx.path()), "the partial file is removed");
}

#[test]
fn a_short_body_or_another_status_is_refused_and_its_file_removed() {
    let server = GitHubServer::start();
    let storage = StorageServer::start(StorageBehaviour::Answer {
        status: "200 OK",
        headers: Vec::new(),
        body: archive(9),
    });
    script(&server, 10, &signed(&storage));
    let fx = Fixture::empty_dir();
    let at = storage.origin().trim_start_matches("http://").to_owned();
    let (result, _) = fetch_update(&server, fx.path(), &Cancel::new());
    assert_eq!(
        result.unwrap_err().to_string(),
        format!(
            "download {ZIP} from {at}: the storage host sent 9 bytes, not the 10 the release \
             declares"
        )
    );
    assert!(empty(fx.path()));
    storage.set(StorageBehaviour::Answer {
        status: "403 Forbidden",
        headers: Vec::new(),
        body: b"<E/>".to_vec(),
    });
    let (result, _) = fetch_update(&server, fx.path(), &Cancel::new());
    assert_eq!(
        result.unwrap_err().to_string(),
        format!("download {ZIP} from {at}: the storage host answered HTTP 403")
    );
    assert!(empty(fx.path()));
}

#[test]
fn a_cancel_stops_the_download_and_removes_the_partial_file() {
    let server = GitHubServer::start();
    let storage = StorageServer::start(StorageBehaviour::PartThenStall {
        body: archive(4096),
        length: 10_000,
    });
    script(&server, 10_000, &signed(&storage));
    let fx = Fixture::empty_dir();
    let cancel = Cancel::new();
    let raise = cancel.clone();
    let partial = fx.path().join(ZIP);
    let started = Instant::now();
    let raiser = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(20);
        let written = || std::fs::metadata(&partial).map_or(0, |meta| meta.len());
        while written() < 4096 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = written();
        raise.signal();
        seen
    });
    let (result, heard) = fetch_update(&server, fx.path(), &cancel);
    assert_eq!(raiser.join().unwrap(), 4096, "the cancel came partway");
    assert!(
        matches!(
            result,
            Err(ReleaseError::Failed(GitHubError::Cancelled { .. }))
        ),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(30));
    assert!(empty(fx.path()), "the partial file is removed");
    assert!(heard.iter().all(|(_, total)| *total == 10_000), "{heard:?}");
}

#[test]
fn github_answering_the_asset_address_without_a_redirect_downloads_nothing() {
    let server = GitHubServer::start();
    script(&server, 10, "unused");
    server.script_release_asset(
        REPOSITORY,
        ASSET,
        LogsAnswer::Answer {
            status: "200 OK",
            body: "{}".to_owned(),
        },
    );
    let fx = Fixture::empty_dir();
    let (result, _) = fetch_update(&server, fx.path(), &Cancel::new());
    assert!(
        matches!(
            result,
            Err(ReleaseError::Failed(GitHubError::Malformed { .. }))
        ),
        "{result:?}"
    );
    assert!(empty(fx.path()));
}

#[test]
fn a_destination_rc_git_refuses_gets_no_download() {
    let server = GitHubServer::start();
    let storage = StorageServer::start(StorageBehaviour::Answer {
        status: "200 OK",
        headers: Vec::new(),
        body: archive(10),
    });
    script(&server, 10, &signed(&storage));
    let fx = Fixture::empty_dir();
    fx.write("real/keep", b"");
    fx.symlink("real", "link");
    fx.write(&format!("taken/{ZIP}"), b"old");
    for (folder, why) in [
        ("link", "the folder is a symbolic link"),
        ("taken", "it already exists"),
    ] {
        let (result, _) = fetch_update(&server, &fx.path().join(folder), &Cancel::new());
        let Err(ReleaseError::Destination { reason, .. }) = &result else {
            panic!("{folder}: {result:?}");
        };
        assert_eq!(reason, why, "{folder}");
    }
    assert_eq!(
        std::fs::read(fx.path().join("taken").join(ZIP)).unwrap(),
        b"old"
    );
    assert!(!fx.path().join("real").join(ZIP).exists());
    assert_eq!(storage.requests(), 0);
}
