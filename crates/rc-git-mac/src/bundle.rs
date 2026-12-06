//! The running bundle's `Info.plist` (`Bundle.main.infoDictionary` in the Swift app), read
//! through `CFBundleGetMainBundle` and `CFBundleGetInfoDictionary`, for
//! [`rc_git_kit::app_build::AppBuild::from_info`]; and the `Info.plist` of a bundle on disk,
//! to tell when a rebuild replaced the running one.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;

use rc_git_kit::platform::settings::Value;

use crate::cf::{self, CFTypeRef};

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFBundleGetMainBundle() -> CFTypeRef;
    fn CFBundleGetInfoDictionary(bundle: CFTypeRef) -> CFTypeRef;
    fn CFPropertyListCreateWithData(
        allocator: *const c_void,
        data: CFTypeRef,
        options: usize,
        format: *mut isize,
        error: *mut CFTypeRef,
    ) -> CFTypeRef;
}

/// The main bundle's `Info.plist` string keys. Keys holding anything but a string are left
/// out, and a process with no bundle (a test binary, a bare `cargo run`) reads as whatever
/// `CoreFoundation` makes of its directory, usually nothing `AppBuild` reads: an unstamped
/// build.
#[must_use]
pub fn main_bundle_info() -> HashMap<String, String> {
    // SAFETY: `CFBundleGetMainBundle` takes no arguments and returns the main bundle, or null,
    // under the Get rule: it is not ours to release and lives as long as the process.
    let bundle = unsafe { CFBundleGetMainBundle() };
    if bundle.is_null() {
        return HashMap::new();
    }
    // SAFETY: `bundle` is the live main bundle. The dictionary comes back under the Get rule
    // (owned by the bundle) or null; `retained` takes a reference of our own before reading.
    let info = unsafe { cf::Owned::retained(CFBundleGetInfoDictionary(bundle)) };
    let Some(info) = info else {
        return HashMap::new();
    };
    // SAFETY: `info` is a live CF dictionary this function holds a reference to.
    let value = unsafe { cf::to_value(info.as_ptr()) };
    strings(value)
}

/// The string keys of `<bundle_path>/Contents/Info.plist` as the file reads now. Parsed from
/// the file's bytes rather than through `CFBundleCreate`, which caches a bundle by URL and
/// would keep answering the replaced bundle's dictionary. A missing or garbled file reads as
/// empty: an unstamped build.
#[must_use]
pub fn bundle_info_at(bundle_path: &str) -> HashMap<String, String> {
    let Ok(bytes) = std::fs::read(format!("{bundle_path}/Contents/Info.plist")) else {
        return HashMap::new();
    };
    let Some(data) = cf::data(&bytes) else {
        return HashMap::new();
    };
    // SAFETY: `data` is a live CF data object; null format and error pointers are allowed,
    // and the result is a new property list under the Create rule, or null.
    let plist = unsafe {
        cf::Owned::from_create(CFPropertyListCreateWithData(
            ptr::null(),
            data.as_ptr(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
        ))
    };
    let Some(plist) = plist else {
        return HashMap::new();
    };
    // SAFETY: `plist` is a live CF property list this function owns.
    strings(unsafe { cf::to_value(plist.as_ptr()) })
}

/// The string entries of a property-list dictionary.
fn strings(value: Option<Value>) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let Some(Value::Dict(entries)) = value else {
        return found;
    };
    for (key, entry) in entries {
        if let Value::String(text) = entry {
            found.insert(key, text);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn only_string_entries_are_kept() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "RCGitSourceRoot".to_owned(),
            Value::String("/src".to_owned()),
        );
        entries.insert("LSUIElement".to_owned(), Value::Bool(true));
        entries.insert("CFBundleVersion".to_owned(), Value::String("42".to_owned()));
        let found = strings(Some(Value::Dict(entries)));
        assert_eq!(found.len(), 2);
        assert_eq!(
            found.get("RCGitSourceRoot").map(String::as_str),
            Some("/src")
        );
        assert_eq!(found.get("CFBundleVersion").map(String::as_str), Some("42"));
    }

    #[test]
    fn anything_but_a_dictionary_reads_as_empty() {
        assert!(strings(None).is_empty());
        assert!(strings(Some(Value::String("x".to_owned()))).is_empty());
    }

    #[test]
    fn a_bundle_on_disk_reads_its_plist_string_keys() {
        let dir = rc_git_testkit::Fixture::standard();
        let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
            <plist version=\"1.0\"><dict>\
            <key>RCGitSourceRoot</key><string>/src</string>\
            <key>LSUIElement</key><true/>\
            </dict></plist>\n";
        dir.write("RCGit.app/Contents/Info.plist", plist.as_bytes());
        let bundle = dir.path().join("RCGit.app");
        let found = bundle_info_at(&bundle.to_string_lossy());
        assert_eq!(found.len(), 1);
        assert_eq!(
            found.get("RCGitSourceRoot").map(String::as_str),
            Some("/src")
        );
    }

    #[test]
    fn a_missing_or_garbled_plist_reads_as_empty() {
        let dir = rc_git_testkit::Fixture::standard();
        let bundle = dir.path().join("RCGit.app");
        assert!(bundle_info_at(&bundle.to_string_lossy()).is_empty());
        dir.write("RCGit.app/Contents/Info.plist", b"not a plist");
        assert!(bundle_info_at(&bundle.to_string_lossy()).is_empty());
    }

    #[test]
    fn the_test_binary_reads_without_crashing() {
        let info = main_bundle_info();
        assert!(info.values().all(|value| !value.contains('\0')));
    }
}
