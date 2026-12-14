//! [`CodeIdentity`] on the Security framework: asks the kernel for this process's code by pid,
//! the same lookup the Open panel service runs on its caller.

use std::ptr;

use rc_git_kit::platform::code_identity::CodeIdentity;
use rc_git_kit::platform::settings::Value;

use crate::cf::{self, CFTypeRef, Owned};

type OsStatus = i32;
const ERR_SEC_SUCCESS: OsStatus = 0;
const SEC_CS_DEFAULT_FLAGS: u32 = 0;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecGuestAttributePid: CFTypeRef;
    fn SecCodeCopyGuestWithAttributes(
        host: CFTypeRef,
        attributes: CFTypeRef,
        flags: u32,
        guest: *mut CFTypeRef,
    ) -> OsStatus;
}

/// This process, looked up by pid.
#[derive(Debug, Clone, Copy, Default)]
pub struct OwnProcess;

impl CodeIdentity for OwnProcess {
    fn check(&self) -> Result<(), String> {
        let pid = i64::from(std::process::id());
        let no_memory = || format!("code identity check for pid {pid}: out of memory");
        let number = cf::from_value(&Value::Int(pid)).ok_or_else(no_memory)?;
        // SAFETY: the key is a live framework constant and `number` lives for the call.
        let attributes = cf::dictionary(&[(unsafe { kSecGuestAttributePid }, number.as_ptr())])
            .ok_or_else(no_memory)?;
        let mut guest: CFTypeRef = ptr::null();
        // SAFETY: a null host asks the kernel; `attributes` lives for the call; on success the
        // guest is returned under the Create rule and owned below.
        let status = unsafe {
            SecCodeCopyGuestWithAttributes(
                ptr::null(),
                attributes.as_ptr(),
                SEC_CS_DEFAULT_FLAGS,
                &raw mut guest,
            )
        };
        // SAFETY: `guest` is null or the code object the call above handed over.
        drop(unsafe { Owned::from_create(guest) });
        if status == ERR_SEC_SUCCESS {
            Ok(())
        } else {
            Err(format!(
                "macOS has no signed code for this process (pid {pid}, status {status})"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_running_test_binary_has_signed_code() {
        assert_eq!(OwnProcess.check(), Ok(()));
    }
}
