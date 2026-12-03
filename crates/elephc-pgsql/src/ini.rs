//! Purpose:
//! Owns the startup and local values of the six PgSql INI directives.
//!
//! Called from:
//! - The prelude bootstrap, INI accessors and libpq notice callback.
//!
//! Key details:
//! - Mutable flags preserve their PHP spelling and reset at the request boundary.

use std::{
    cell::RefCell,
    ffi::{c_char, CStr, CString},
    ptr,
};

const DEFAULTS: [&str; 6] = ["1", "-1", "-1", "0", "0", "0"];

struct Values {
    startup: [CString; 6],
    local: [CString; 6],
    limits: [i64; 3],
}

impl Default for Values {
    fn default() -> Self {
        let startup = DEFAULTS.map(|v| CString::new(v).unwrap());
        Self {
            local: startup.clone(),
            startup,
            limits: [-1, -1, 0],
        }
    }
}

thread_local! { static INI: RefCell<Values> = RefCell::default(); }

/// Copies settings before application code can open a connection.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_ini_boot(
    a: *const c_char,
    b: *const c_char,
    c: *const c_char,
    d: *const c_char,
    e: *const c_char,
    f: *const c_char,
) -> i64 {
    let values = [a, b, c, d, e, f];
    if values.iter().any(|p| p.is_null()) {
        return 0;
    }
    let startup = values.map(|p| CStr::from_ptr(p).to_owned());
    let limits = std::array::from_fn(|i| number(&startup[i + 1].to_string_lossy()));
    INI.with_borrow_mut(|s| {
        *s = Values {
            local: startup.clone(),
            startup,
            limits,
        }
    });
    1
}

/// Returns the raw INI spelling PHP exposes in ini_get and ini_get_all.
#[no_mangle]
pub extern "C" fn elephc_pg_ini_value(index: i64, startup: i64) -> *const c_char {
    INI.with_borrow(|s| {
        let values = if startup == 0 { &s.local } else { &s.startup };
        values
            .get(index as usize)
            .map_or(ptr::null(), |s| s.as_ptr())
    })
}

/// Updates or restores a PHP_INI_ALL directive, rejecting PHP_INI_SYSTEM rows.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_ini_change(index: i64, value: *const c_char) -> i64 {
    if !(4..=5).contains(&index) {
        return 0;
    }
    INI.with_borrow_mut(|s| {
        let i = index as usize;
        s.local[i] = if value.is_null() {
            s.startup[i].clone()
        } else {
            CStr::from_ptr(value).to_owned()
        };
    });
    1
}

/// Parses the leading decimal quantity used by PHP's INI handlers.
fn number(text: &str) -> i64 {
    let input = text.trim_start();
    let start = usize::from(input.starts_with(['+', '-']));
    let count = input.as_bytes()[start..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    if count == 0 {
        return 0;
    }
    input[..start + count]
        .parse()
        .unwrap_or(if input.starts_with('-') {
            i64::MIN
        } else {
            i64::MAX
        })
}

/// Returns a directive's effective boolean or integer, including spelling-preserving flags.
pub(super) fn integer(index: usize) -> i64 {
    INI.with_borrow(|s| {
        let text = s.local[index].to_string_lossy();
        if matches!(index, 0 | 4 | 5) {
            return i64::from(
                matches!(text.to_ascii_lowercase().as_str(), "yes" | "on" | "true")
                    || number(&text) != 0,
            );
        }
        s.limits[index - 1]
    })
}

/// Restores per-request settings without disturbing persistent connections.
pub(super) fn reset() {
    INI.with_borrow_mut(|s| s.local = s.startup.clone());
}

/// Returns a parsed setting for cache selection and connection limit enforcement.
#[no_mangle]
pub extern "C" fn elephc_pg_ini_integer(index: i64) -> i64 {
    if !(0..6).contains(&index) {
        return 0;
    }
    integer(index as usize)
}

/// Installs PHP's parsed startup quantities independently of their public spelling.
#[no_mangle]
pub extern "C" fn elephc_pg_ini_limits(links: i64, persistent: i64, reset: i64) -> i64 {
    INI.with_borrow_mut(|s| s.limits = [links, persistent, reset]);
    1
}
