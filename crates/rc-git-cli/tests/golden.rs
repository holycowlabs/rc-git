//! Golden outputs: what each read command prints on fixed fixtures, compared with the files in
//! `tests/golden/`. Object ids are written as the revision that names them (`<main>`,
//! `<main:README.md>`) and the fixture path as `<repo>`, so a golden holds no hard-coded hash
//! and no temp path. `UPDATE_GOLDEN=1 cargo test -p rc-git-cli --test golden` rewrites them.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers panic when the binary or the fixture cannot run"
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use rc_git_testkit::Fixture;

#[expect(clippy::disallowed_methods, reason = "tests run the built binary")]
fn rc_git(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rc-git"))
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args(args)
        .output()
        .unwrap()
}

/// The standard fixture plus a fourth commit on `main` that edits two files, so diffs carry
/// hunks and blame spans more than one commit.
fn history_fixture() -> Fixture {
    let fx = Fixture::standard();
    fx.write("README.md", b"# fixture\n\nhello\nworld\n");
    fx.write(
        "src/main.rs",
        b"fn main() {\n    println!(\"hello\");\n    println!(\"bye\");\n}\n",
    );
    fx.commit("Edit readme and main", "2024-01-04T00:00:00+0000");
    fx
}

fn dirty_fixture() -> Fixture {
    let fx = history_fixture();
    fx.write("alpha.txt", b"alpha\nchanged\n");
    fx.remove("Zeta.txt");
    fx.write("docs/new.md", b"new\n");
    fx
}

fn stash_fixture() -> Fixture {
    let fx = history_fixture();
    for (text, message, date) in [
        ("stash one\n", "first", "2024-01-05T00:00:00+0000"),
        ("stash two\n", "second", "2024-01-06T00:00:00+0000"),
    ] {
        fx.write("alpha.txt", text.as_bytes());
        fx.git_with_env(
            &["stash", "push", "-q", "-m", message],
            &[("GIT_AUTHOR_DATE", date), ("GIT_COMMITTER_DATE", date)],
        );
    }
    fx
}

/// Every object id the fixture can print, named by the first revision that reaches it: the
/// commits on `main` by their distance from it, then the other refs and stash entries, then
/// each one's tree and every entry in it as `<rev:path>`.
fn id_names(fx: &Fixture) -> BTreeMap<String, String> {
    let mut revs: Vec<String> = ["main", "main~1", "main~2", "feature"]
        .map(String::from)
        .to_vec();
    let refs = fx.git_output(&["for-each-ref", "--format=%(refname:short)"]);
    revs.extend(refs.lines().map(str::to_owned));
    let stashes = fx.git_output(&["stash", "list", "--format=%gd"]);
    for entry in stashes.lines() {
        revs.extend([entry.to_owned(), format!("{entry}^2")]);
    }
    let mut names = BTreeMap::new();
    for rev in &revs {
        names.entry(fx.rev_parse(rev)).or_insert(rev.clone());
    }
    for rev in &revs {
        let tree = fx.rev_parse(&format!("{rev}^{{tree}}"));
        names.entry(tree).or_insert(format!("{rev}^{{tree}}"));
        for line in fx.git_output(&["ls-tree", "-r", "-t", rev]).lines() {
            let (meta, path) = line.split_once('\t').unwrap();
            let id = meta.split(' ').nth(2).unwrap();
            names
                .entry(id.to_owned())
                .or_insert(format!("{rev}:{path}"));
        }
    }
    names
}

/// `text` with every id, full or abbreviated to 7 or more digits, replaced by its name, and the
/// fixture path by `<repo>`. A full id no revision names fails: the golden would hard-code it.
fn normalize(text: &str, fx: &Fixture, names: &BTreeMap<String, String>) -> String {
    let mut text = text.to_owned();
    for path in [fx.path().canonicalize().unwrap(), fx.path().to_path_buf()] {
        text = text.replace(path.to_str().unwrap(), "<repo>");
    }
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find(|c: char| c.is_ascii_hexdigit()) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(rest.len());
        let run = &rest[..end];
        let named = (run.len() >= 7)
            .then(|| names.iter().find(|(id, _)| id.starts_with(run)))
            .flatten();
        if let Some((_, spec)) = named {
            write!(out, "<{spec}>").unwrap();
        } else {
            assert!(run.len() < 40, "no revision names {run} in:\n{text}");
            out.push_str(run);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn check(fx: &Fixture, cases: &[(&str, &[&str])]) {
    let names = id_names(fx);
    let repo = fx.path().to_str().unwrap();
    let config = Fixture::empty_dir();
    let update = std::env::var_os("UPDATE_GOLDEN").is_some_and(|v| v == "1");
    let mut failures = Vec::new();
    for (name, args) in cases {
        let mut all: Vec<&str> = Vec::new();
        let shown: Vec<&str> = args
            .iter()
            .map(|arg| if *arg == "<repo>" { repo } else { arg })
            .collect();
        if args.first() == Some(&"dump") {
            all.extend(["--config-path", config.path().to_str().unwrap()]);
        }
        all.extend(&shown);
        let out = rc_git(&all);
        let raw = format!(
            "$ rc-git {}\nexit: {}\n{}{}",
            args.join(" "),
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout),
            prefixed_stderr(&out.stderr),
        );
        let actual = normalize(&raw, fx, &names);
        let path = golden_dir().join(format!("{name}.txt"));
        if update {
            write_golden(&path, &actual);
            continue;
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_default();
        if expected != actual {
            failures.push(format!(
                "tests/golden/{name}.txt\n{}",
                line_diff(&expected, &actual)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "golden output changed (rerun with UPDATE_GOLDEN=1 to accept):\n\n{}",
        failures.join("\n")
    );
}

fn prefixed_stderr(stderr: &[u8]) -> String {
    let mut out = String::new();
    for line in String::from_utf8_lossy(stderr).lines() {
        writeln!(out, "stderr: {line}").unwrap();
    }
    out
}

#[expect(
    clippy::disallowed_methods,
    reason = "UPDATE_GOLDEN rewrites the checked-in goldens"
)]
fn write_golden(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn line_diff(expected: &str, actual: &str) -> String {
    let old: Vec<&str> = expected.lines().collect();
    let new: Vec<&str> = actual.lines().collect();
    let mut lcs = vec![vec![0usize; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, String::new());
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            writeln!(out, "  {}", old[i]).unwrap();
            i += 1;
            j += 1;
        } else if i < old.len() && (j == new.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            writeln!(out, "- {}", old[i]).unwrap();
            i += 1;
        } else {
            writeln!(out, "+ {}", new[j]).unwrap();
            j += 1;
        }
    }
    out
}

#[test]
fn history_reads_match_their_goldens() {
    let fx = history_fixture();
    check(
        &fx,
        &[
            ("head", &["head", "<repo>"]),
            ("refs", &["refs", "<repo>"]),
            ("ls-root", &["ls", "<repo>"]),
            ("ls-src-at-v0.9", &["ls", "<repo>", "v0.9", "src"]),
            ("cat-readme", &["cat", "<repo>", "HEAD", "README.md"]),
            ("log", &["log", "<repo>"]),
            ("log-all", &["log", "<repo>", "--all"]),
            ("log-page", &["log", "<repo>", "-n", "1", "--skip", "1"]),
            ("filelog-readme", &["filelog", "<repo>", "README.md"]),
            ("search-message", &["search", "<repo>", "--message", "docs"]),
            ("show-head", &["show", "<repo>", "HEAD"]),
            ("show-annotated-tag", &["show", "<repo>", "v1.0"]),
            ("diff-commit", &["diff", "<repo>", "HEAD"]),
            ("diff-root-commit", &["diff", "<repo>", "v0.9"]),
            ("diff-range", &["diff", "<repo>", "feature", "main"]),
            (
                "diff-file-hunks",
                &["diff", "<repo>", "main~1", "main", "src/main.rs"],
            ),
            ("blame-main-rs", &["blame", "<repo>", "HEAD", "src/main.rs"]),
            ("blame-readme", &["blame", "<repo>", "HEAD", "README.md"]),
            ("resolve-tag", &["resolve", "<repo>", "v1.0"]),
            ("merge-base", &["merge-base", "<repo>", "main", "feature"]),
            ("default-branch", &["default-branch", "<repo>"]),
            ("grep", &["grep", "<repo>", "println"]),
            (
                "highlight-main-rs",
                &["highlight", "<repo>", "HEAD", "src/main.rs"],
            ),
            ("dump-files", &["dump", "<repo>"]),
            ("dump-history", &["dump", "<repo>", "--view", "history"]),
            ("dump-files-json", &["dump", "<repo>", "--json"]),
            (
                "dump-history-json",
                &["dump", "<repo>", "--view", "history", "--json"],
            ),
        ],
    );
}

#[test]
fn working_tree_reads_match_their_goldens() {
    let fx = dirty_fixture();
    check(
        &fx,
        &[
            ("status-root", &["status", "<repo>"]),
            ("status-docs", &["status", "<repo>", "docs"]),
            ("changes", &["changes", "<repo>"]),
            ("files", &["files", "<repo>"]),
            (
                "diff-worktree",
                &["diff", "<repo>", "--worktree", "alpha.txt"],
            ),
            (
                "grep-worktree",
                &["grep", "<repo>", "changed", "--worktree"],
            ),
            ("dump-files-dirty", &["dump", "<repo>"]),
        ],
    );
}

#[test]
fn the_stash_list_matches_its_golden() {
    let fx = stash_fixture();
    check(&fx, &[("stash", &["stash", "<repo>"])]);
}
