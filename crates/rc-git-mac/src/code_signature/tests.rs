use super::*;

/// An app Apple signs and every macOS ships.
const SYSTEM_APP: &str = "/System/Applications/Calculator.app";

#[test]
fn a_bundle_meeting_the_requirement_passes() {
    let verifier = RequirementVerifier::with_requirement(
        "anchor apple and identifier \"com.apple.calculator\"",
    );
    assert_eq!(verifier.verify(Path::new(SYSTEM_APP)), Ok(()));
}

#[test]
fn a_bundle_another_signer_signed_fails_the_release_check() {
    let error = RequirementVerifier::for_team("AB12CD34EF")
        .verify(Path::new(SYSTEM_APP))
        .unwrap_err();
    assert!(
        error.starts_with(&format!("{SYSTEM_APP} fails the release signature check: ")),
        "{error}"
    );
    assert!(error.contains("(status -"), "{error}");
}

#[test]
fn a_missing_bundle_is_not_signed_code() {
    let error = RequirementVerifier::for_team("AB12CD34EF")
        .verify(Path::new("/nonexistent/RCGit.app"))
        .unwrap_err();
    assert!(error.contains("is not signed code"), "{error}");
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the test plants an unsigned bundle in a scratch folder"
)]
fn an_unsigned_bundle_fails() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("RCGit.app");
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    std::fs::write(bundle.join("Contents/MacOS/RCGit"), "#!/bin/sh\n").unwrap();
    let error = RequirementVerifier::for_team("AB12CD34EF")
        .verify(&bundle)
        .unwrap_err();
    assert!(error.starts_with(&bundle.display().to_string()), "{error}");
}

#[test]
fn without_a_team_every_bundle_is_refused() {
    let error = RequirementVerifier::for_team("")
        .verify(Path::new(SYSTEM_APP))
        .unwrap_err();
    assert_eq!(
        error,
        "this build names no release signing team, so it installs no update"
    );
    let error = RequirementVerifier::for_team("nope")
        .verify(Path::new(SYSTEM_APP))
        .unwrap_err();
    assert!(
        error.contains("'nope' is not a 10-character team id"),
        "{error}"
    );
}

#[test]
fn a_requirement_that_does_not_parse_says_so() {
    let error = RequirementVerifier::with_requirement("anchor apple and (")
        .verify(Path::new(SYSTEM_APP))
        .unwrap_err();
    assert!(
        error.starts_with("the release requirement does not parse"),
        "{error}"
    );
}

fn spctl_says(ok: bool, lines: &[&str]) -> rc_git_kit::platform::process::ScriptedRunner {
    use rc_git_kit::platform::process::{Outcome, ScriptedRunner, Termination};
    let runner = ScriptedRunner::new();
    runner.push(Outcome {
        status: i32::from(!ok) * 3,
        termination: Termination::Exit,
        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        stopped: None,
    });
    runner
}

#[test]
fn gatekeeper_must_accept_the_bundle_as_notarized_developer_id_code() {
    let bundle = Path::new("/Applications/RCGit.app");
    let accepted = spctl_says(
        true,
        &[
            "/Applications/RCGit.app: accepted",
            "source=Notarized Developer ID",
        ],
    );
    assert_eq!(assess(&accepted, bundle), Ok(()));
    let command = &accepted.commands()[0];
    assert_eq!(command.executable, "/usr/sbin/spctl");
    assert_eq!(
        command.arguments,
        [
            "--assess",
            "--type",
            "execute",
            "--verbose=2",
            "/Applications/RCGit.app"
        ]
    );

    let other_source = spctl_says(
        true,
        &["/Applications/RCGit.app: accepted", "source=Developer ID"],
    );
    let error = assess(&other_source, bundle).unwrap_err();
    assert!(
        error.contains("not as notarized Developer ID code"),
        "{error}"
    );

    let rejected = spctl_says(
        false,
        &[
            "/Applications/RCGit.app: rejected",
            "source=Unnotarized Developer ID",
        ],
    );
    let error = assess(&rejected, bundle).unwrap_err();
    assert!(
        error.starts_with("Gatekeeper rejects /Applications/RCGit.app"),
        "{error}"
    );
}

#[test]
fn the_release_check_enforces_revocation_and_asks_gatekeeper() {
    let release = RequirementVerifier::release();
    assert_eq!(
        release.flags & SEC_CS_ENFORCE_REVOCATION_CHECKS,
        SEC_CS_ENFORCE_REVOCATION_CHECKS
    );
    assert!(release.gatekeeper);
    let plain = RequirementVerifier::for_team("AB12CD34EF");
    assert!(!plain.gatekeeper);
}
