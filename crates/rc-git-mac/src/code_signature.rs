//! [`BundleVerifier`] on the Security framework: a bundle on disk checked against a code
//! requirement with `SecStaticCodeCheckValidity`, the check Gatekeeper and `codesign --verify
//! -R` run. Every architecture, nested code and the resource seal are checked strictly, and a
//! symlink leaving the bundle or a layout no app has fails. The release check also forces the
//! certificate revocation check and asks Gatekeeper (`spctl --assess`), as a quarantined
//! download would be assessed: the updater's own download carries no quarantine flag, so
//! nothing else would.

use std::path::Path;
use std::ptr;

use rc_git_kit::app_build::RELEASE_TEAM_ID;
use rc_git_kit::guard_bridge::CancelToken;
use rc_git_kit::platform::process::{CommandSpec, ProcessRunner};
use rc_git_kit::release_install::{BundleVerifier, release_requirement};

use crate::cf::{self, CFTypeRef, Owned};
use crate::process::ShellRunner;

type OsStatus = i32;
const ERR_SEC_SUCCESS: OsStatus = 0;
const SEC_CS_DEFAULT_FLAGS: u32 = 0;
const SEC_CS_CHECK_ALL_ARCHITECTURES: u32 = 1 << 0;
const SEC_CS_CHECK_NESTED_CODE: u32 = 1 << 3;
const SEC_CS_STRICT_VALIDATE: u32 = 1 << 4;
const SEC_CS_RESTRICT_SYMLINKS: u32 = 1 << 7;
const SEC_CS_RESTRICT_TO_APP_LIKE: u32 = 1 << 8;
/// How strictly a release is checked: what `codesign --verify --strict --deep` checks, plus the
/// symlink and app-layout restrictions Gatekeeper applies to a download.
const VALIDITY_FLAGS: u32 = SEC_CS_CHECK_ALL_ARCHITECTURES
    | SEC_CS_CHECK_NESTED_CODE
    | SEC_CS_STRICT_VALIDATE
    | SEC_CS_RESTRICT_SYMLINKS
    | SEC_CS_RESTRICT_TO_APP_LIKE;
/// `kSecCSEnforceRevocationChecks` (`CSCommon.h`): checks the certificate chain's revocation
/// whatever the system preference says, so a revoked Developer ID fails.
const SEC_CS_ENFORCE_REVOCATION_CHECKS: u32 = 1 << 30;
/// How long Gatekeeper's assessment may take, network lookups included.
const ASSESS_LIMIT: std::time::Duration = std::time::Duration::from_mins(1);

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecStaticCodeCreateWithPath(path: CFTypeRef, flags: u32, code: *mut CFTypeRef) -> OsStatus;
    fn SecRequirementCreateWithString(
        text: CFTypeRef,
        flags: u32,
        requirement: *mut CFTypeRef,
    ) -> OsStatus;
    fn SecStaticCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> OsStatus;
    fn SecCopyErrorMessageString(status: OsStatus, reserved: *const u8) -> CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: *const u8,
        buffer: *const u8,
        length: isize,
        is_directory: u8,
    ) -> CFTypeRef;
}

/// Checks bundles against one code requirement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequirementVerifier {
    /// The requirement, or why there is none to check against.
    requirement: Result<String, String>,
    /// The `SecCSFlags` of the check.
    flags: u32,
    /// Whether Gatekeeper must also accept the bundle as notarized Developer ID code.
    gatekeeper: bool,
}

impl RequirementVerifier {
    /// The release check: rc-git's Developer ID team ([`RELEASE_TEAM_ID`]), the release bundle
    /// identifier, notarized. Until the team is set it refuses every bundle.
    #[must_use]
    pub fn release() -> Self {
        Self {
            flags: VALIDITY_FLAGS | SEC_CS_ENFORCE_REVOCATION_CHECKS,
            gatekeeper: true,
            ..Self::for_team(RELEASE_TEAM_ID)
        }
    }

    /// The release check for `team`.
    #[must_use]
    pub fn for_team(team: &str) -> Self {
        Self {
            requirement: release_requirement(team).ok_or_else(|| {
                if team.is_empty() {
                    "this build names no release signing team, so it installs no update".to_owned()
                } else {
                    format!("the release signing team '{team}' is not a 10-character team id")
                }
            }),
            flags: VALIDITY_FLAGS,
            gatekeeper: false,
        }
    }

    /// A check against any requirement text, for tests against code signed by others.
    #[must_use]
    pub fn with_requirement(requirement: &str) -> Self {
        Self {
            requirement: Ok(requirement.to_owned()),
            flags: VALIDITY_FLAGS,
            gatekeeper: false,
        }
    }
}

impl BundleVerifier for RequirementVerifier {
    fn verify(&self, bundle: &Path) -> Result<(), String> {
        let requirement = self.requirement.as_ref().map_err(Clone::clone)?;
        check(bundle, requirement, self.flags)?;
        if self.gatekeeper {
            assess(&ShellRunner, bundle)?;
        }
        Ok(())
    }
}

/// Gatekeeper's verdict on `bundle` as code to run: accepted, and as notarized Developer ID
/// code.
///
/// # Errors
/// What `spctl` said when it refused, or accepted the bundle on other grounds.
pub fn assess(runner: &dyn ProcessRunner, bundle: &Path) -> Result<(), String> {
    let shown = bundle.display().to_string();
    let directory = bundle
        .parent()
        .map_or_else(|| "/".to_owned(), |parent| parent.display().to_string());
    let mut spec = CommandSpec::new(
        "/usr/sbin/spctl",
        &["--assess", "--type", "execute", "--verbose=2", &shown],
        &directory,
    );
    spec.timeout = Some(ASSESS_LIMIT);
    let outcome = runner.run(&spec, &CancelToken::new(), None);
    let said = outcome.lines.join("; ");
    if !outcome.succeeded() {
        return Err(format!("Gatekeeper rejects {shown}: {said}"));
    }
    if !outcome
        .lines
        .iter()
        .any(|line| line.trim() == "source=Notarized Developer ID")
    {
        return Err(format!(
            "Gatekeeper accepts {shown} but not as notarized Developer ID code: {said}"
        ));
    }
    Ok(())
}

fn check(bundle: &Path, requirement: &str, flags: u32) -> Result<(), String> {
    let shown = bundle.display();
    let bytes = bundle.as_os_str().as_encoded_bytes();
    let length = isize::try_from(bytes.len()).map_err(|_| format!("{shown}: path too long"))?;
    // SAFETY: the buffer and its length describe `bytes`, which lives for the call; a null
    // allocator is the default one; the URL comes back under the Create rule and is owned.
    let url = unsafe {
        Owned::from_create(CFURLCreateFromFileSystemRepresentation(
            ptr::null(),
            bytes.as_ptr(),
            length,
            1,
        ))
    }
    .ok_or_else(|| format!("{shown}: cannot make a file URL"))?;

    let mut code: CFTypeRef = ptr::null();
    // SAFETY: `url` lives for the call; on success the code object comes back under the
    // Create rule and is owned below, on failure `code` stays null.
    let status =
        unsafe { SecStaticCodeCreateWithPath(url.as_ptr(), SEC_CS_DEFAULT_FLAGS, &raw mut code) };
    // SAFETY: `code` is null or the object the call above handed over.
    let code = unsafe { Owned::from_create(code) };
    let (ERR_SEC_SUCCESS, Some(code)) = (status, code) else {
        return Err(format!("{shown} is not signed code: {}", message(status)));
    };

    let text = cf::string(requirement).ok_or_else(|| "out of memory".to_owned())?;
    let mut compiled: CFTypeRef = ptr::null();
    // SAFETY: `text` lives for the call; the requirement comes back under the Create rule.
    let status = unsafe {
        SecRequirementCreateWithString(text.as_ptr(), SEC_CS_DEFAULT_FLAGS, &raw mut compiled)
    };
    // SAFETY: `compiled` is null or the object the call above handed over.
    let compiled = unsafe { Owned::from_create(compiled) };
    let (ERR_SEC_SUCCESS, Some(compiled)) = (status, compiled) else {
        return Err(format!(
            "the release requirement does not parse: {}",
            message(status)
        ));
    };

    // SAFETY: both objects are live Security objects owned above.
    let status = unsafe { SecStaticCodeCheckValidity(code.as_ptr(), flags, compiled.as_ptr()) };
    if status == ERR_SEC_SUCCESS {
        Ok(())
    } else {
        Err(format!(
            "{shown} fails the release signature check: {}",
            message(status)
        ))
    }
}

/// The Security framework's words for `status`, with the number.
fn message(status: OsStatus) -> String {
    // SAFETY: a null reserved pointer is what the API takes; the string comes back under the
    // Copy rule and is owned.
    let text = unsafe { Owned::from_create(SecCopyErrorMessageString(status, ptr::null())) }
        // SAFETY: the object is a live CFString owned here.
        .and_then(|string| unsafe { cf::string_text(string.as_ptr()) });
    match text {
        Some(text) => format!("{text} (status {status})"),
        None => format!("status {status}"),
    }
}

#[cfg(test)]
mod tests;
