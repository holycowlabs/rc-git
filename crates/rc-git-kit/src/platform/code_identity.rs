//! Whether macOS still knows the running app as the code it launched. When the bundle on disk
//! is replaced while the app runs, macOS can stop matching the process to signed code, and
//! system services that check their caller (the Open panel) refuse it without telling the app.

/// The running process's code identity, as system services see it.
pub trait CodeIdentity: Send + Sync {
    /// Checks that macOS still matches this process to its signed code.
    ///
    /// # Errors
    /// A message naming the failed check and its status when macOS does not.
    fn check(&self) -> Result<(), String>;
}

/// An identity that always checks out: for headless renders and tests.
#[derive(Debug, Clone, Copy, Default)]
pub struct Recognized;

impl CodeIdentity for Recognized {
    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}
