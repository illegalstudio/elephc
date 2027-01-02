//! Purpose:
//! Adapts native process creation to the application callback's original signal mask.
//!
//! Called from:
//! - Web-mode AOT helpers that run a command: `popen()`, `shell_exec()`, `exec()` and its family, `mail()`.
//!
//! Key details:
//! - Only the libc call runs with the original mask; PHP resumes under its deferral guard.
//! - Request lifecycle callbacks have no deferral, so the permit leaves their mask alone.

use elephc_process_context::SpawnPermit;

/// Opens a shell pipe whose child inherits the pre-callback signal mask.
///
/// # Safety
/// `command` and `mode` must be valid null-terminated C strings for libc popen.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_application_popen(
    command: *const libc::c_char,
    mode: *const libc::c_char,
) -> *mut libc::FILE {
    let _signals = SpawnPermit::new();
    libc::popen(command, mode)
}
