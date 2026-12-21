//! The kit's release install run with the live process runner: real `ditto`, `mv` and `rm` on
//! scratch bundles, a verifier that accepts, and the live `Info.plist` reader.

#![expect(
    clippy::disallowed_methods,
    reason = "the test plants bundles and zips them in a scratch folder"
)]
#![expect(
    clippy::unwrap_used,
    reason = "plant, a helper outside the tests, unwraps"
)]

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use rc_git_kit::app_build::RELEASE_BUNDLE_IDENTIFIER;
use rc_git_kit::guard_bridge::CancelToken;
use rc_git_kit::release_install::{
    BundleVerifier, InstallError, InstallPlan, Installer, backup_path, install,
};
use rc_git_mac::ShellRunner;
use rc_git_mac::bundle::bundle_info_at;

struct Accepts;

impl BundleVerifier for Accepts {
    fn verify(&self, _bundle: &Path) -> Result<(), String> {
        Ok(())
    }
}

fn plant(bundle: &Path, build: &str, marker: &str) {
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
         <key>CFBundleIdentifier</key><string>{RELEASE_BUNDLE_IDENTIFIER}</string>\
         <key>RCGitChannel</key><string>release</string>\
         <key>CFBundleVersion</key><string>{build}</string>\
         <key>CFBundleShortVersionString</key><string>0.1.{build}</string>\
         </dict></plist>\n"
    );
    std::fs::write(bundle.join("Contents/Info.plist"), plist).unwrap();
    std::fs::write(bundle.join("Contents/MacOS/marker"), marker).unwrap();
}

fn read_info(bundle: &Path) -> HashMap<String, String> {
    bundle_info_at(&bundle.to_string_lossy())
}

#[test]
fn a_release_zip_replaces_the_bundle_with_the_real_tools() {
    let dir = tempfile::tempdir().unwrap();
    let apps = dir.path().join("Apps with space");
    let staging = dir.path().join("staging");
    let source = dir.path().join("source");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::create_dir_all(&staging).unwrap();
    let target = apps.join("RCGit.app");
    plant(&target, "40", "old");
    plant(&source.join("RCGit.app"), "50", "new");
    let archive = staging.join("RCGit-0.1.50.zip");
    let zipped = Command::new("/usr/bin/ditto")
        .args(["-c", "-k", "--keepParent"])
        .arg(source.join("RCGit.app"))
        .arg(&archive)
        .status()
        .unwrap();
    assert!(zipped.success());

    let plan = InstallPlan {
        archive,
        unpack_dir: staging.join("unpacked"),
        target: target.clone(),
        running_build: 40,
    };
    let installer = Installer {
        runner: &ShellRunner,
        verifier: &Accepts,
        read_info: &read_info,
    };
    let installed = install(&plan, installer, &CancelToken::new()).unwrap();
    assert_eq!(installed.build, 50);
    assert!(installed.leftovers.is_empty(), "{:?}", installed.leftovers);
    assert_eq!(
        std::fs::read_to_string(target.join("Contents/MacOS/marker")).unwrap(),
        "new"
    );
    assert!(!backup_path(&target, 40).exists());
    assert!(!plan.unpack_dir.exists());

    // The same zip again is not newer than what is now installed.
    let again = InstallPlan {
        unpack_dir: staging.join("unpacked-again"),
        running_build: 50,
        ..plan
    };
    let error = install(&again, installer, &CancelToken::new()).unwrap_err();
    assert_eq!(
        error,
        InstallError::NotNewer {
            found: 50,
            running: 50
        }
    );
}

#[test]
fn a_bundle_in_a_folder_the_user_cannot_write_stays() {
    let dir = tempfile::tempdir().unwrap();
    let apps = dir.path().join("locked");
    let staging = dir.path().join("staging");
    let source = dir.path().join("source");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::create_dir_all(&staging).unwrap();
    let target = apps.join("RCGit.app");
    plant(&target, "40", "old");
    plant(&source.join("RCGit.app"), "50", "new");
    let archive = staging.join("RCGit-0.1.50.zip");
    let zipped = Command::new("/usr/bin/ditto")
        .args(["-c", "-k", "--keepParent"])
        .arg(source.join("RCGit.app"))
        .arg(&archive)
        .status()
        .unwrap();
    assert!(zipped.success());
    let locked = Command::new("/bin/chmod")
        .args(["a-w"])
        .arg(&apps)
        .status()
        .unwrap();
    assert!(locked.success());

    let plan = InstallPlan {
        archive,
        unpack_dir: staging.join("unpacked"),
        target: target.clone(),
        running_build: 40,
    };
    let installer = Installer {
        runner: &ShellRunner,
        verifier: &Accepts,
        read_info: &read_info,
    };
    let error = install(&plan, installer, &CancelToken::new()).unwrap_err();
    let unlocked = Command::new("/bin/chmod")
        .args(["u+w"])
        .arg(&apps)
        .status()
        .unwrap();
    assert!(unlocked.success());
    assert!(matches!(error, InstallError::MoveAside { .. }), "{error}");
    assert!(error.to_string().contains("Permission denied"), "{error}");
    assert_eq!(
        std::fs::read_to_string(target.join("Contents/MacOS/marker")).unwrap(),
        "old"
    );
}
