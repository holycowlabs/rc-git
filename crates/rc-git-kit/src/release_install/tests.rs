#![expect(
    clippy::disallowed_methods,
    reason = "the fake runner performs the moves for real on a scratch folder, so the tests \
              see the bundles where an install leaves them"
)]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::*;
use crate::platform::process::{OnOutput, Termination};

/// Performs `ditto`, `mv` and `rm` on the scratch folder with `std::fs`, and fails the calls
/// named in `fail` (by executable and 1-based call count of that executable).
struct FsRunner {
    /// What `ditto` unpacks: entry names under the unpack folder, each a bundle stamped with
    /// the given `Info.plist` values.
    archive: Vec<(String, HashMap<String, String>)>,
    fail: HashSet<(&'static str, usize)>,
    calls: Mutex<Vec<String>>,
}

impl FsRunner {
    fn new(archive: Vec<(String, HashMap<String, String>)>) -> Self {
        Self {
            archive,
            fail: HashSet::new(),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn failing(mut self, executable: &'static str, nth: usize) -> Self {
        self.fail.insert((executable, nth));
        self
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

fn outcome(ok: bool, line: &str) -> Outcome {
    Outcome {
        status: i32::from(!ok),
        termination: Termination::Exit,
        lines: if ok {
            Vec::new()
        } else {
            vec![line.to_owned()]
        },
        stopped: None,
    }
}

impl ProcessRunner for FsRunner {
    fn run(
        &self,
        command: &CommandSpec,
        _cancel: &CancelToken,
        _on_output: Option<OnOutput<'_>>,
    ) -> Outcome {
        let name = Path::new(&command.executable)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let nth = {
            let mut calls = self.calls.lock().unwrap();
            calls.push(format!("{name} {}", command.arguments.join(" ")));
            calls
                .iter()
                .filter(|call| call.starts_with(&format!("{name} ")))
                .count()
        };
        let executable: &'static str = match name.as_str() {
            "ditto" => "ditto",
            "mv" => "mv",
            "rm" => "rm",
            other => panic!("unexpected command {other}"),
        };
        if self.fail.contains(&(executable, nth)) {
            return outcome(false, &format!("{name}: injected failure"));
        }
        let args = &command.arguments;
        match executable {
            "ditto" => {
                let dir = PathBuf::from(&args[3]);
                fs::create_dir(&dir).unwrap();
                for (entry, info) in &self.archive {
                    plant_bundle(&dir.join(entry), info, "new");
                }
            }
            "mv" => fs::rename(&args[1], &args[2]).unwrap(),
            _ => fs::remove_dir_all(&args[2]).unwrap(),
        }
        outcome(true, "")
    }
}

struct Verifier(Result<(), String>);

impl BundleVerifier for Verifier {
    fn verify(&self, bundle: &Path) -> Result<(), String> {
        if !bundle.ends_with("RCGit.app") {
            return Err(format!("asked to verify {}", bundle.display()));
        }
        self.0.clone()
    }
}

/// A bundle folder whose `Contents/Info.plist` is a line per key, and whose `marker` file says
/// which build it is.
fn plant_bundle(path: &Path, info: &HashMap<String, String>, marker: &str) {
    fs::create_dir_all(path.join("Contents")).unwrap();
    let mut text = String::new();
    for (key, value) in info {
        text.push_str(key);
        text.push('=');
        text.push_str(value);
        text.push('\n');
    }
    fs::write(path.join("Contents/Info.plist"), text).unwrap();
    fs::write(path.join("marker"), marker).unwrap();
}

fn read_info(bundle: &Path) -> HashMap<String, String> {
    let text = fs::read_to_string(bundle.join("Contents/Info.plist")).unwrap_or_default();
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

fn release_info(build: &str) -> HashMap<String, String> {
    [
        ("CFBundleIdentifier", RELEASE_BUNDLE_IDENTIFIER),
        ("RCGitChannel", "release"),
        ("CFBundleVersion", build),
        ("CFBundleShortVersionString", "0.1.50"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect()
}

struct Scene {
    _dir: tempfile::TempDir,
    plan: InstallPlan,
}

impl Scene {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("Applications");
        let staging = dir.path().join("staging");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(&staging).unwrap();
        let target = apps.join("RCGit.app");
        plant_bundle(&target, &release_info("40"), "old");
        let plan = InstallPlan {
            archive: staging.join("RCGit-0.1.50.zip"),
            unpack_dir: staging.join("unpacked-1"),
            target,
            running_build: 40,
        };
        Self { _dir: dir, plan }
    }

    fn marker(&self) -> String {
        fs::read_to_string(self.plan.target.join("marker")).unwrap_or_else(|_| "gone".to_owned())
    }

    fn backup(&self) -> PathBuf {
        backup_path(&self.plan.target, 40)
    }

    fn run(&self, runner: &FsRunner, verifier: &Verifier) -> Result<Installed, InstallError> {
        self.run_with(runner, verifier, &CancelToken::new())
    }

    fn run_with(
        &self,
        runner: &FsRunner,
        verifier: &Verifier,
        cancel: &CancelToken,
    ) -> Result<Installed, InstallError> {
        let installer = Installer {
            runner,
            verifier,
            read_info: &read_info,
        };
        install(&self.plan, installer, cancel)
    }
}

fn one_bundle(build: &str) -> FsRunner {
    FsRunner::new(vec![("RCGit.app".to_owned(), release_info(build))])
}

const OK: Verifier = Verifier(Ok(()));

/// A refusal before the swap moves nothing and leaves no unpacked copy behind.
fn assert_no_move(scene: &Scene, runner: &FsRunner) {
    let calls = runner.calls();
    assert!(
        !calls.iter().any(|call| call.starts_with("mv ")),
        "{calls:?}"
    );
    assert!(!scene.plan.unpack_dir.exists(), "{calls:?}");
}

/// Accepts the first bundle it checks and refuses every later one: the copy that sits at the
/// target after the move fails.
struct ChangesAfterTheMove(Mutex<usize>);

impl BundleVerifier for ChangesAfterTheMove {
    fn verify(&self, _bundle: &Path) -> Result<(), String> {
        let mut seen = self.0.lock().unwrap();
        *seen += 1;
        if *seen == 1 {
            Ok(())
        } else {
            Err("not signed by team AB12CD34EF".to_owned())
        }
    }
}

impl Scene {
    fn run_verified_by(
        &self,
        runner: &FsRunner,
        verifier: &dyn BundleVerifier,
    ) -> Result<Installed, InstallError> {
        let installer = Installer {
            runner,
            verifier,
            read_info: &read_info,
        };
        install(&self.plan, installer, &CancelToken::new())
    }
}

#[test]
fn a_bundle_that_fails_its_check_after_the_move_is_replaced_by_the_old_one() {
    let scene = Scene::new();
    let runner = one_bundle("50");
    let error = scene
        .run_verified_by(&runner, &ChangesAfterTheMove(Mutex::new(0)))
        .unwrap_err();
    assert!(
        error.to_string().contains("after it was moved into place"),
        "{error}"
    );
    assert_eq!(scene.marker(), "old");
    assert!(!scene.backup().exists());
    assert!(
        !scene.plan.unpack_dir.exists(),
        "the rejected copy goes with it"
    );
}

#[test]
fn a_bundle_that_fails_after_the_move_and_cannot_be_moved_out_names_the_backup() {
    let scene = Scene::new();
    let runner = one_bundle("50").failing("mv", 3);
    let error = scene
        .run_verified_by(&runner, &ChangesAfterTheMove(Mutex::new(0)))
        .unwrap_err();
    let InstallError::NotRestored { backup, .. } = &error else {
        panic!("expected NotRestored, got {error}");
    };
    assert_eq!(*backup, scene.backup().display().to_string());
    assert_eq!(
        fs::read_to_string(scene.backup().join("marker")).unwrap(),
        "old"
    );
}

#[test]
fn a_newer_signed_release_replaces_the_running_bundle() {
    let scene = Scene::new();
    let runner = one_bundle("50");
    let installed = scene.run(&runner, &OK).unwrap();
    assert_eq!(installed.build, 50);
    assert_eq!(installed.version, "0.1.50");
    assert!(installed.leftovers.is_empty());
    assert_eq!(scene.marker(), "new");
    assert!(!scene.backup().exists(), "the old bundle is removed");
    assert!(
        !scene.plan.unpack_dir.exists(),
        "the unpacked folder is removed"
    );
    let commands: Vec<String> = runner
        .calls()
        .iter()
        .map(|call| call.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(commands, ["ditto", "mv", "mv", "rm", "rm"]);
}

#[test]
fn a_translocated_app_is_refused_before_anything_runs() {
    let runner = one_bundle("50");
    let plan = InstallPlan {
        archive: "/tmp/x.zip".into(),
        unpack_dir: "/tmp/x".into(),
        target: "/private/var/folders/x/AppTranslocation/ABC/d/RCGit.app".into(),
        running_build: 40,
    };
    let installer = Installer {
        runner: &runner,
        verifier: &OK,
        read_info: &read_info,
    };
    let error = install(&plan, installer, &CancelToken::new()).unwrap_err();
    assert!(matches!(error, InstallError::Translocated(_)), "{error}");
    assert!(
        error
            .to_string()
            .contains("move RCGit.app into Applications")
    );
    assert!(runner.calls().is_empty());
}

#[test]
fn a_target_that_is_not_an_app_folder_is_refused() {
    let scene = Scene::new();
    let not_app = scene.plan.target.with_file_name("RCGit");
    fs::create_dir(&not_app).unwrap();
    assert!(matches!(
        check_target(&not_app),
        Err(InstallError::NotABundle(_))
    ));
    assert!(matches!(
        check_target(&scene.plan.target.with_file_name("Missing.app")),
        Err(InstallError::NotABundle(_))
    ));
    assert_eq!(check_target(&scene.plan.target), Ok(()));
}

#[test]
fn an_unpack_failure_leaves_the_running_bundle() {
    let scene = Scene::new();
    let runner = one_bundle("50").failing("ditto", 1);
    let error = scene.run(&runner, &OK).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("ditto failed (status 1): ditto: injected failure"),
        "{error}"
    );
    assert_eq!(scene.marker(), "old");
}

#[test]
fn an_archive_with_anything_but_one_bundle_is_refused() {
    for archive in [
        vec![
            ("RCGit.app".to_owned(), release_info("50")),
            ("Extra.app".to_owned(), release_info("50")),
        ],
        vec![("Other.app".to_owned(), release_info("50"))],
        Vec::new(),
    ] {
        let scene = Scene::new();
        let runner = FsRunner::new(archive);
        let error = scene.run(&runner, &OK).unwrap_err();
        assert!(
            matches!(error, InstallError::UnexpectedContents { .. }),
            "{error}"
        );
        assert_eq!(scene.marker(), "old");
        assert_no_move(&scene, &runner);
    }
}

#[test]
fn a_bundle_failing_the_signature_check_is_refused() {
    let scene = Scene::new();
    let runner = one_bundle("50");
    let refusing = Verifier(Err("not signed by team ABCDE12345".to_owned()));
    let error = scene.run(&runner, &refusing).unwrap_err();
    assert_eq!(
        error.to_string(),
        "refused the downloaded bundle: not signed by team ABCDE12345"
    );
    assert_eq!(scene.marker(), "old");
    assert_no_move(&scene, &runner);
}

#[test]
fn a_bundle_that_is_not_a_newer_release_is_refused() {
    let mut wrong_id = release_info("50");
    wrong_id.insert(
        "CFBundleIdentifier".into(),
        "com.timeturnback.rcgit.dev".into(),
    );
    let mut dev = release_info("50");
    dev.insert("RCGitChannel".into(), "dev".into());
    let cases = [
        (
            wrong_id,
            "its CFBundleIdentifier is 'com.timeturnback.rcgit.dev'",
        ),
        (dev, "its RCGitChannel is 'dev'"),
        (release_info("fifty"), "its CFBundleVersion is 'fifty'"),
        (
            release_info("40"),
            "build 40 is not newer than the running 40",
        ),
        (
            release_info("39"),
            "build 39 is not newer than the running 40",
        ),
    ];
    for (info, message) in cases {
        let scene = Scene::new();
        let runner = FsRunner::new(vec![("RCGit.app".to_owned(), info)]);
        let error = scene.run(&runner, &OK).unwrap_err();
        assert!(
            error.to_string().contains(message),
            "{error} lacks {message}"
        );
        assert_eq!(scene.marker(), "old");
        assert_no_move(&scene, &runner);
    }
}

#[test]
fn a_failed_move_aside_changes_nothing() {
    let scene = Scene::new();
    let runner = one_bundle("50").failing("mv", 1);
    let error = scene.run(&runner, &OK).unwrap_err();
    assert!(matches!(error, InstallError::MoveAside { .. }), "{error}");
    assert!(error.to_string().contains("a folder you can write to"));
    assert_eq!(scene.marker(), "old");
}

#[test]
fn a_failed_move_in_puts_the_old_bundle_back() {
    let scene = Scene::new();
    let runner = one_bundle("50").failing("mv", 2);
    let error = scene.run(&runner, &OK).unwrap_err();
    assert!(matches!(error, InstallError::MoveIn { .. }), "{error}");
    assert!(
        error
            .to_string()
            .contains("the running version is back in place")
    );
    assert_eq!(scene.marker(), "old");
    assert!(!scene.backup().exists());
}

#[test]
fn a_failed_restore_names_where_the_old_bundle_is() {
    let scene = Scene::new();
    let runner = one_bundle("50").failing("mv", 2).failing("mv", 3);
    let error = scene.run(&runner, &OK).unwrap_err();
    let InstallError::NotRestored { backup, .. } = &error else {
        panic!("expected NotRestored, got {error}");
    };
    assert_eq!(*backup, scene.backup().display().to_string());
    assert_eq!(
        fs::read_to_string(scene.backup().join("marker")).unwrap(),
        "old"
    );
    assert!(error.to_string().contains("by hand"));
}

#[test]
fn a_stale_backup_from_an_interrupted_install_is_cleared_first() {
    let scene = Scene::new();
    plant_bundle(&scene.backup(), &release_info("40"), "stale");
    let runner = one_bundle("50");
    scene.run(&runner, &OK).unwrap();
    assert_eq!(scene.marker(), "new");
    assert!(!scene.backup().exists());
    assert!(
        runner.calls()[1].starts_with("rm -rf -- "),
        "{:?}",
        runner.calls()
    );
}

#[test]
fn a_stale_backup_that_cannot_be_removed_stops_before_moving() {
    let scene = Scene::new();
    plant_bundle(&scene.backup(), &release_info("40"), "stale");
    let runner = one_bundle("50").failing("rm", 1);
    let error = scene.run(&runner, &OK).unwrap_err();
    assert!(error.to_string().contains("an earlier backup"), "{error}");
    assert_eq!(scene.marker(), "old");
    assert!(!runner.calls().iter().any(|call| call.starts_with("mv ")));
}

#[test]
fn a_cancel_before_the_swap_leaves_the_running_bundle() {
    let scene = Scene::new();
    let runner = one_bundle("50");
    let cancel = CancelToken::new();
    cancel.signal();
    let error = scene.run_with(&runner, &OK, &cancel).unwrap_err();
    assert_eq!(error, InstallError::Cancelled);
    assert_eq!(scene.marker(), "old");
}

#[test]
fn a_cleanup_failure_is_a_leftover_not_a_failed_install() {
    let scene = Scene::new();
    let runner = one_bundle("50").failing("rm", 1);
    let installed = scene.run(&runner, &OK).unwrap();
    assert_eq!(scene.marker(), "new");
    assert_eq!(installed.leftovers.len(), 1);
    assert!(installed.leftovers[0].contains(".RCGit.app.replaced-40"));
}

#[test]
fn the_backup_is_a_hidden_sibling_named_for_the_running_build() {
    assert_eq!(
        backup_path(Path::new("/Applications/RCGit.app"), 812),
        Path::new("/Applications/.RCGit.app.replaced-812")
    );
    assert_eq!(
        backup_path(Path::new("/Users/a/Apps/rc-git.app"), 3),
        Path::new("/Users/a/Apps/.rc-git.app.replaced-3")
    );
}

#[test]
fn the_requirement_pins_developer_id_the_team_the_identifier_and_notarization() {
    let requirement = release_requirement("AB12CD34EF").unwrap();
    for part in [
        "anchor apple generic",
        "certificate 1[field.1.2.840.113635.100.6.2.6] exists",
        "certificate leaf[field.1.2.840.113635.100.6.1.13] exists",
        "certificate leaf[subject.OU] = \"AB12CD34EF\"",
        "identifier \"com.timeturnback.rcgit\"",
        "and notarized",
    ] {
        assert!(requirement.contains(part), "{requirement} lacks {part}");
    }
}

#[test]
fn no_requirement_exists_for_a_missing_or_malformed_team() {
    for team in [
        "",
        "AB12CD34E",
        "AB12CD34EFG",
        "ab12cd34ef",
        "AB12CD34E\"",
        "AB12 D34EF",
    ] {
        assert_eq!(release_requirement(team), None, "team {team:?}");
    }
}

#[test]
fn the_shipped_release_team_makes_a_requirement() {
    // A typo here would leave every installed copy refusing every update.
    assert!(
        release_requirement(crate::app_build::RELEASE_TEAM_ID).is_some(),
        "RELEASE_TEAM_ID '{}' is not a 10-character team id",
        crate::app_build::RELEASE_TEAM_ID
    );
}
