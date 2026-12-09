//! Purpose:
//! Panic-contained C ABI of the INI bridge: one handle per `parse_ini_*` call.
//!
//! Called from:
//! - The compiled `parse_ini_*` prelude through ordinary target-aware extern calls, and
//!   Magician's eval builtins through the same symbols.
//!
//! Key details:
//! - A handle owns the parsed events; the caller walks them with typed accessors, so no value
//!   is rendered to text and parsed back.
//! - Returned strings are NUL-terminated and valid until the next accessor call on the handle.
//! - The caller releases the handle exactly once; every accessor tolerates a null handle.

use std::cell::RefCell;
use std::ffi::{c_char, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::session::{Failure, Session};
use crate::value::{Event, OffsetKey, Value};

/// One live parse and the scratch string its accessors return.
pub struct Handle {
    session: Session,
    scratch: RefCell<CString>,
}

impl Handle {
    /// Stores `bytes` (cut at the first NUL) and returns a pointer to the stored copy.
    fn lend(&self, bytes: &[u8]) -> *const c_char {
        let cut = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        let text = CString::new(&bytes[..cut]).unwrap_or_default();
        let mut slot = self.scratch.borrow_mut();
        *slot = text;
        slot.as_ptr()
    }
}

unsafe fn slice<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(ptr, len)
    }
}

/// Starts a parse. `name` is the file name; `is_string` selects `parse_ini_string` rules.
///
/// # Safety
/// `input` and `name` must point to `len` and `name_len` readable bytes (or be empty).
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_open(
    input: *const u8,
    len: usize,
    mode: i64,
    name: *const u8,
    name_len: usize,
    is_string: i64,
) -> *mut Handle {
    catch_unwind(AssertUnwindSafe(|| {
        let input = slice(input, len);
        let name = slice(name, name_len);
        let session = Session::open(input, mode, if is_string != 0 { None } else { Some(name) });
        Box::into_raw(Box::new(Handle { session, scratch: RefCell::new(CString::default()) }))
    }))
    .unwrap_or(std::ptr::null_mut())
}

/// Frees a handle.
///
/// # Safety
/// `handle` must be null or a live handle, released once.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_release(handle: *mut Handle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !handle.is_null() {
            drop(Box::from_raw(handle));
        }
    }));
}

/// Zero when the parse succeeded, 1 for an invalid scanner mode, 2 for a syntax error.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_error_kind(handle: *const Handle) -> i64 {
    catch_unwind(AssertUnwindSafe(|| match handle.as_ref().and_then(|h| h.session.failure()) {
        None => 0,
        Some(Failure::InvalidMode) => 1,
        Some(Failure::Syntax(_)) => 2,
    }))
    .unwrap_or(2)
}

/// The warning text of a failed parse (empty when it did not fail).
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_error_message(handle: *const Handle) -> *const c_char {
    catch_unwind(AssertUnwindSafe(|| match handle.as_ref() {
        Some(h) => match h.session.failure() {
            Some(Failure::InvalidMode) => h.lend(b"Invalid scanner mode"),
            Some(Failure::Syntax(text)) => h.lend(text.as_bytes()),
            None => h.lend(b""),
        },
        None => c"".as_ptr(),
    }))
    .unwrap_or(c"".as_ptr())
}

/// How many constants the values name.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_constant_count(handle: *const Handle) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        handle.as_ref().map_or(0, |h| h.session.constant_names().len() as i64)
    }))
    .unwrap_or(0)
}

/// The name of constant `index`.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_constant_name(handle: *const Handle, index: i64) -> *const c_char {
    catch_unwind(AssertUnwindSafe(|| match handle.as_ref() {
        Some(h) => {
            let names = h.session.constant_names();
            let name = usize::try_from(index).ok().and_then(|i| names.get(i).copied()).unwrap_or(&[]);
            h.lend(name)
        }
        None => c"".as_ptr(),
    }))
    .unwrap_or(c"".as_ptr())
}

/// Answers constant `index`: `found` is zero for an undefined constant.
///
/// # Safety
/// `handle` must be null or live; `value` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_constant_set(
    handle: *mut Handle,
    index: i64,
    found: i64,
    value: *const u8,
    len: usize,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let (Some(h), Ok(i)) = (handle.as_mut(), usize::try_from(index)) {
            h.session.resolve(i, if found != 0 { Some(slice(value, len).to_vec()) } else { None });
        }
    }));
}

/// Parses again with the constants' answers.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_finish(handle: *mut Handle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(h) = handle.as_mut() {
            h.session.finish();
        }
    }));
}

/// How many callbacks the parse made.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_count(handle: *const Handle) -> i64 {
    catch_unwind(AssertUnwindSafe(|| handle.as_ref().map_or(0, |h| h.session.events().len() as i64)))
        .unwrap_or(0)
}

fn event<'a>(handle: *const Handle, index: i64) -> Option<(&'a Handle, &'a Event)> {
    let h = unsafe { handle.as_ref() }?;
    let e = h.session.events().get(usize::try_from(index).ok()?)?;
    Some((h, e))
}

/// 0 section, 1 `name = value`, 2 `name[] = value`, 3 `name[offset] = value`.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_kind(handle: *const Handle, index: i64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| match event(handle, index) {
        Some((_, Event::Section(_))) => 0,
        Some((_, Event::Entry { .. })) => 1,
        Some((_, Event::Offset { sub: None, .. })) => 2,
        Some((_, Event::Offset { sub: Some(_), .. })) => 3,
        None => -1,
    }))
    .unwrap_or(-1)
}

/// The section name, entry name or string array name of an event.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_key(handle: *const Handle, index: i64) -> *const c_char {
    catch_unwind(AssertUnwindSafe(|| match event(handle, index) {
        Some((h, Event::Section(name))) => h.lend(name),
        Some((h, Event::Entry { key, .. })) => h.lend(key),
        Some((h, Event::Offset { key: OffsetKey::Str(name), .. })) => h.lend(name),
        Some((h, Event::Offset { key: OffsetKey::Int(_), .. })) => h.lend(b""),
        None => c"".as_ptr(),
    }))
    .unwrap_or(c"".as_ptr())
}

/// Whether an offset event's array name is an integer key.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_key_is_int(handle: *const Handle, index: i64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        i64::from(matches!(event(handle, index), Some((_, Event::Offset { key: OffsetKey::Int(_), .. }))))
    }))
    .unwrap_or(0)
}

/// An offset event's integer array key.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_key_int(handle: *const Handle, index: i64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| match event(handle, index) {
        Some((_, Event::Offset { key: OffsetKey::Int(key), .. })) => *key,
        _ => 0,
    }))
    .unwrap_or(0)
}

/// The `[offset]` text of a `name[offset] = value` event.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_sub(handle: *const Handle, index: i64) -> *const c_char {
    catch_unwind(AssertUnwindSafe(|| match event(handle, index) {
        Some((h, Event::Offset { sub: Some(sub), .. })) => h.lend(sub),
        Some((h, _)) => h.lend(b""),
        None => c"".as_ptr(),
    }))
    .unwrap_or(c"".as_ptr())
}

fn value_of<'a>(handle: *const Handle, index: i64) -> Option<(&'a Handle, &'a Value)> {
    match event(handle, index)? {
        (h, Event::Entry { value, .. }) | (h, Event::Offset { value, .. }) => Some((h, value)),
        _ => None,
    }
}

/// 0 string, 1 int, 2 float, 3 bool, 4 null.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_value_type(handle: *const Handle, index: i64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| match value_of(handle, index) {
        Some((_, Value::Str(_))) | None => 0,
        Some((_, Value::Int(_))) => 1,
        Some((_, Value::Float(_))) => 2,
        Some((_, Value::Bool(_))) => 3,
        Some((_, Value::Null)) => 4,
    }))
    .unwrap_or(0)
}

/// A string value.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_value_str(handle: *const Handle, index: i64) -> *const c_char {
    catch_unwind(AssertUnwindSafe(|| match value_of(handle, index) {
        Some((h, Value::Str(text))) => h.lend(text),
        Some((h, _)) => h.lend(b""),
        None => c"".as_ptr(),
    }))
    .unwrap_or(c"".as_ptr())
}

/// An integer value.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_value_int(handle: *const Handle, index: i64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| match value_of(handle, index) {
        Some((_, Value::Int(i))) => *i,
        _ => 0,
    }))
    .unwrap_or(0)
}

/// A float value.
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_value_float(handle: *const Handle, index: i64) -> f64 {
    catch_unwind(AssertUnwindSafe(|| match value_of(handle, index) {
        Some((_, Value::Float(f))) => *f,
        _ => 0.0,
    }))
    .unwrap_or(0.0)
}

/// A boolean value (1 or 0).
///
/// # Safety
/// `handle` must be null or live.
#[no_mangle]
pub unsafe extern "C" fn elephc_ini_event_value_bool(handle: *const Handle, index: i64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| match value_of(handle, index) {
        Some((_, Value::Bool(b))) => i64::from(*b),
        _ => 0,
    }))
    .unwrap_or(0)
}
