use super::*;

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test plants the files and folders it checks"
)]
fn plant(path: &Path, contents: Option<&str>) {
    match contents {
        Some(text) => std::fs::write(path, text).unwrap(),
        None => std::fs::create_dir(path).unwrap(),
    }
}

#[test]
fn lines_append_to_debug_log_and_the_folder_is_created() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("a").join("b");
    let log = DebugLog::open(&folder).unwrap();

    log.write("one\n").unwrap();
    log.write("two\n").unwrap();

    assert_eq!(log.path(), folder.join("debug.log"));
    assert_eq!(read(&log.path()), "one\ntwo\n");
}

#[test]
fn a_new_run_appends_to_what_is_there() {
    let root = tempfile::tempdir().unwrap();
    DebugLog::open(root.path()).unwrap().write("old\n").unwrap();

    let log = DebugLog::open(root.path()).unwrap();
    log.write("new\n").unwrap();

    assert_eq!(read(&log.path()), "old\nnew\n");
}

#[test]
fn the_file_rolls_to_dot_one_before_a_line_would_pass_the_cap() {
    let root = tempfile::tempdir().unwrap();
    let log = DebugLog::with_cap(root.path(), 10).unwrap();

    log.write("aaaa\n").unwrap();
    log.write("bbbb\n").unwrap();
    assert!(!root.path().join("debug.log.1").exists());
    log.write("cccc\n").unwrap();

    assert_eq!(read(&root.path().join("debug.log.1")), "aaaa\nbbbb\n");
    assert_eq!(read(&log.path()), "cccc\n");
}

#[test]
fn a_second_rollover_replaces_the_old_dot_one() {
    let root = tempfile::tempdir().unwrap();
    let log = DebugLog::with_cap(root.path(), 6).unwrap();

    for line in ["aaaa\n", "bbbb\n", "cccc\n"] {
        log.write(line).unwrap();
    }

    assert_eq!(read(&root.path().join("debug.log.1")), "bbbb\n");
    assert_eq!(read(&log.path()), "cccc\n");
}

#[test]
fn a_failed_write_reports_once_and_turns_the_log_off() {
    let root = tempfile::tempdir().unwrap();
    let log = DebugLog::with_cap(root.path(), 6).unwrap();
    log.write("aaaa\n").unwrap();
    let blocked = root.path().join("debug.log.1");
    plant(&blocked, None);
    plant(&blocked.join("keep"), Some("x"));

    let error = log.write("bbbb\n").unwrap_err();

    assert!(error.contains("debug.log"), "{error}");
    assert_eq!(log.write("cccc\n"), Ok(()));
}

#[test]
fn opening_under_a_file_fails_naming_the_path() {
    let root = tempfile::tempdir().unwrap();
    let blocker = root.path().join("blocker");
    plant(&blocker, Some("x"));

    let error = DebugLog::open(&blocker.join("logs")).err().unwrap();

    assert!(error.contains("cannot create folder"), "{error}");
    assert!(error.contains("blocker"), "{error}");
}
