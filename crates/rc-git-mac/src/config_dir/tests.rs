use std::os::unix::fs::PermissionsExt;

use rc_git_kit::platform::settings::{SettingsStore, Value};

use super::*;

const KEY: &str = "rc-git.test.configDir";

fn path_of(folder: &tempfile::TempDir) -> String {
    folder.path().to_string_lossy().into_owned()
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test makes the folder modes it checks"
)]
fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test plants the files it checks"
)]
fn write(path: &Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap();
}

fn clear(settings: &Preferences) {
    settings.set_value(KEY, None).unwrap();
    settings.synchronize().unwrap();
}

#[test]
fn two_config_dirs_do_not_see_each_others_settings() {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let first = ConfigDir::open(&path_of(&first)).unwrap();
    let second = ConfigDir::open(&path_of(&second)).unwrap();
    let (one, two) = (first.settings().unwrap(), second.settings().unwrap());

    one.set_value(KEY, Some(Value::String("first".to_owned())))
        .unwrap();
    one.synchronize().unwrap();

    assert_eq!(two.value(KEY), None);
    assert_eq!(
        first.settings().unwrap().value(KEY),
        Some(Value::String("first".to_owned()))
    );
    assert!(Path::new(first.path()).join("settings.plist").is_file());
    assert_ne!(first.keychain_service(), second.keychain_service());
    clear(&one);
}

#[test]
fn an_alias_of_a_folder_is_the_same_config_dir() {
    let folder = tempfile::tempdir().unwrap();
    let canonical = std::fs::canonicalize(folder.path()).unwrap();
    let canonical = canonical.to_string_lossy();
    let opened = ConfigDir::open(&format!("{canonical}/.")).unwrap();

    assert_eq!(opened.path(), canonical);
    assert_eq!(
        opened.keychain_service(),
        ConfigDir::open(&canonical).unwrap().keychain_service()
    );
}

#[test]
fn the_keychain_service_is_one_the_token_store_takes() {
    let folder = tempfile::tempdir().unwrap();
    let opened = ConfigDir::open(&path_of(&folder)).unwrap();

    assert!(opened.keychain_service().starts_with("rc-git-cfg-"));
    assert_eq!(opened.keychain_service().len(), "rc-git-cfg-".len() + 16);
    assert!(opened.api_tokens().is_ok());
}

#[test]
fn a_relative_path_is_refused() {
    let error = ConfigDir::open("relative/dir").unwrap_err();

    assert_eq!(error.path, "relative/dir");
    assert!(error.reason.contains("absolute"), "{error}");
}

#[test]
fn a_missing_folder_is_refused_with_how_to_make_it() {
    let folder = tempfile::tempdir().unwrap();
    let missing = format!("{}/missing", path_of(&folder));

    let error = ConfigDir::open(&missing).unwrap_err();

    assert!(error.reason.contains("mkdir -m 700"), "{error}");
}

#[test]
fn a_folder_it_cannot_reach_is_refused_without_how_to_make_it() {
    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().join("config");
    make_dir(&folder);
    chmod(parent.path(), 0o000);

    let error = ConfigDir::open(&folder.to_string_lossy()).unwrap_err();
    chmod(parent.path(), 0o700);

    assert!(error.reason.contains("cannot read it"), "{error}");
    assert!(!error.reason.contains("mkdir"), "{error}");
}

#[test]
fn a_file_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("file");
    write(&file, b"");

    let error = ConfigDir::open(&file.to_string_lossy()).unwrap_err();

    assert!(error.reason.contains("not a folder"), "{error}");
}

#[test]
fn a_folder_others_can_write_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    chmod(folder.path(), 0o775);

    let error = ConfigDir::open(&path_of(&folder)).unwrap_err();

    assert!(error.reason.contains("writable by a group"), "{error}");
}

#[test]
fn a_settings_file_others_can_write_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let settings = folder.path().join("settings.plist");
    write(&settings, b"");
    chmod(&settings, 0o666);

    let error = ConfigDir::open(&path_of(&folder)).unwrap_err();

    assert!(error.reason.contains("settings.plist"), "{error}");
}

#[test]
fn a_settings_symlink_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("settings.plist");
    write(&target, b"");
    link(&target, &folder.path().join("settings.plist"));

    let error = ConfigDir::open(&path_of(&folder)).unwrap_err();

    assert!(error.reason.contains("not a plain file"), "{error}");
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test plants the symlink it checks"
)]
fn link(target: &Path, at: &Path) {
    std::os::unix::fs::symlink(target, at).unwrap();
}

#[test]
fn a_folder_under_a_parent_others_can_write_is_refused() {
    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().join("config");
    make_dir(&folder);
    chmod(parent.path(), 0o777);

    let error = ConfigDir::open(&folder.to_string_lossy()).unwrap_err();
    chmod(parent.path(), 0o700);

    assert!(
        error.reason.contains("another user could replace"),
        "{error}"
    );
}

#[test]
fn a_folder_in_a_sticky_root_folder_is_accepted() {
    let folder = tempfile::tempdir_in("/tmp").unwrap();

    assert!(ConfigDir::open(&path_of(&folder)).is_ok());
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test makes the folder it checks"
)]
fn make_dir(path: &Path) {
    std::fs::create_dir(path).unwrap();
    chmod(path, 0o700);
}
