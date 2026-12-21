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
