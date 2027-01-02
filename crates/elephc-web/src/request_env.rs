//! Purpose:
//! Ends every `putenv()` with the request that made it, as PHP restores the process environment
//! at request shutdown.
//!
//! Called from:
//! - `crate::worker::run_handler()` and the handler broker's request child, around each run of
//!   the compiled handler.
//!
//! Key details:
//! - The baseline is the environment before the first request this process serves; an application
//!   worker's bootstrap is part of it.
//! - The compiled `putenv()` hands libc a string that lives in the request's PHP heap. An entry
//!   is therefore recognized by its address and its text together. A request that wrote back
//!   the value it found still left its own string in the table, which the next request
//!   overwrites; and `setenv()` can rewrite a string in place or reuse a freed one, as Apple's
//!   libc does, which leaves the address and changes the text.
//! - A replaced entry is removed before it is set again, so libc allocates a string of its own
//!   instead of writing into the request's.
//! - Most requests change nothing: the check compares the table without copying it.

use std::collections::HashSet;
use std::ffi::{CStr, OsStr, OsString};
use std::os::raw::c_char;
use std::os::unix::ffi::OsStrExt;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The environment as it was before the first request.
static BASELINE: Mutex<Option<Baseline>> = Mutex::new(None);

/// The first request's starting environment, in table order.
struct Baseline {
    /// The raw `NAME=value` entries.
    entries: Vec<Vec<u8>>,
    /// The address and text of each entry of the live table, while it holds the baseline.
    table: Vec<(usize, Vec<u8>)>,
}

/// Records the baseline once, before the first request runs.
pub(crate) fn capture() {
    lock().get_or_insert_with(|| Baseline {
        entries: entries().map(|(_, entry)| entry.to_vec()).collect(),
        table: snapshot(),
    });
}

/// Undoes every environment change made since [`capture`].
pub(crate) fn restore() {
    let mut guard = lock();
    let Some(baseline) = guard.as_mut() else { return };
    let recorded = baseline.table.iter().map(|(address, entry)| (*address, entry.as_slice()));
    if entries().eq(recorded.clone()) {
        return;
    }
    let untouched: HashSet<(usize, &[u8])> = recorded.collect();
    let replaced: HashSet<OsString> = entries()
        .filter(|entry| !untouched.contains(entry))
        .filter_map(|(_, entry)| split(entry).map(|(name, _)| name.to_os_string()))
        .collect();
    for name in &replaced {
        std::env::remove_var(name);
    }
    let mut seen = HashSet::new();
    for entry in &baseline.entries {
        let Some((name, value)) = split(entry) else { continue };
        if seen.insert(name) && std::env::var_os(name).as_deref() != Some(value) {
            std::env::set_var(name, value);
        }
    }
    drop(untouched);
    baseline.table = snapshot();
}

/// Copies the live environment table, each entry with its address.
fn snapshot() -> Vec<(usize, Vec<u8>)> {
    entries().map(|(address, entry)| (address, entry.to_vec())).collect()
}

/// Locks the baseline; a panic while it was held leaves it usable.
fn lock() -> MutexGuard<'static, Option<Baseline>> {
    BASELINE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Splits one `NAME=value` entry the way the standard library reads the table.
fn split(entry: &[u8]) -> Option<(&OsStr, &OsStr)> {
    let separator = entry.iter().skip(1).position(|byte| *byte == b'=')? + 1;
    Some((OsStr::from_bytes(&entry[..separator]), OsStr::from_bytes(&entry[separator + 1..])))
}

/// Iterates over the raw entries of the live environment table, each with its address.
fn entries<'a>() -> impl Iterator<Item = (usize, &'a [u8])> {
    let mut cursor = table();
    std::iter::from_fn(move || {
        // SAFETY: libc keeps the table NULL-terminated and each entry NUL-terminated. The worker
        // is single-threaded, and no caller keeps an entry across an environment change.
        unsafe {
            if cursor.is_null() || (*cursor).is_null() {
                return None;
            }
            let address = *cursor;
            let entry = CStr::from_ptr(address).to_bytes();
            cursor = cursor.add(1);
            Some((address as usize, entry))
        }
    })
}

/// Returns the first slot of the live environment table.
fn table() -> *const *const c_char {
    #[cfg(target_vendor = "apple")]
    // SAFETY: the function returns the address of the process's own `environ` variable.
    unsafe {
        *libc::_NSGetEnviron() as *const *const c_char
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        extern "C" {
            static environ: *const *const c_char;
        }
        // SAFETY: `environ` is the C library's own variable, read by value.
        unsafe { environ }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Additions, changes and removals are all undone; an empty value stays empty.
    #[test]
    fn restore_returns_the_environment_to_its_baseline() {
        std::env::set_var("ELEPHC_ENV_CHANGED", "before");
        std::env::set_var("ELEPHC_ENV_REMOVED", "");
        std::env::remove_var("ELEPHC_ENV_ADDED");
        capture();
        restore();
        assert_eq!(std::env::var("ELEPHC_ENV_CHANGED").as_deref(), Ok("before"));

        std::env::set_var("ELEPHC_ENV_CHANGED", "after=x");
        std::env::remove_var("ELEPHC_ENV_REMOVED");
        std::env::set_var("ELEPHC_ENV_ADDED", "new");
        restore();
        assert_eq!(std::env::var("ELEPHC_ENV_CHANGED").as_deref(), Ok("before"));
        assert_eq!(std::env::var("ELEPHC_ENV_REMOVED").as_deref(), Ok(""));
        assert!(std::env::var_os("ELEPHC_ENV_ADDED").is_none());

        // `putenv()` of the value already there still leaves the caller's string in the table.
        let mut owned = b"ELEPHC_ENV_CHANGED=before\0".to_vec();
        // SAFETY: `owned` is NUL-terminated and outlives its place in the environment.
        unsafe { libc::putenv(owned.as_mut_ptr().cast()) };
        restore();
        owned.copy_from_slice(b"ELEPHC_ENV_CHANGED=reused\0");
        assert_eq!(std::env::var("ELEPHC_ENV_CHANGED").as_deref(), Ok("before"));

        // Apple's `setenv()` rewrites a string in place: the address stays, the text does not.
        // SAFETY: the name is NUL-terminated, and the value is overwritten within its length.
        unsafe {
            let value = libc::getenv(b"ELEPHC_ENV_CHANGED\0".as_ptr().cast());
            std::ptr::copy_nonoverlapping(b"edited".as_ptr(), value.cast(), 6);
        }
        restore();
        assert_eq!(std::env::var("ELEPHC_ENV_CHANGED").as_deref(), Ok("before"));
    }
}
