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
//!   is therefore recognized by its address, not its text: a request that wrote back the value
//!   it found still left its own string in the table, which the next request overwrites.
//! - A replaced entry is removed before it is set again, so libc allocates a string of its own
//!   instead of writing into the request's.
//! - Most requests change nothing: the check compares addresses, without copying the table.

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
    /// Where each entry of the live table is, while it holds the baseline.
    addresses: Vec<usize>,
}

/// Records the baseline once, before the first request runs.
pub(crate) fn capture() {
    lock().get_or_insert_with(|| Baseline {
        entries: entries().map(|(_, entry)| entry.to_vec()).collect(),
        addresses: entries().map(|(address, _)| address).collect(),
    });
}

/// Undoes every environment change made since [`capture`].
pub(crate) fn restore() {
    let mut guard = lock();
    let Some(baseline) = guard.as_mut() else { return };
    if entries().map(|(address, _)| address).eq(baseline.addresses.iter().copied()) {
        return;
    }
    let untouched: HashSet<usize> = baseline.addresses.iter().copied().collect();
    let replaced: HashSet<OsString> = entries()
        .filter(|(address, _)| !untouched.contains(address))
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
    baseline.addresses = entries().map(|(address, _)| address).collect();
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
fn entries() -> impl Iterator<Item = (usize, &'static [u8])> {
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
    }
}
