//! Purpose:
//! Implements the first host ABI v4 bridge slice: handed strings, scalar inspection
//! and retain/release over a runtime-installed hook table.
//!
//! Called from:
//! - The generated library once `--emit-abi 4` links this staticlib.
//! - Unit tests that install a mock hook table and exercise the C entry points.
//!
//! Key details:
//! - The bridge owns a generation-checked handle table; the runtime owns the cells.
//! - `box_string` returns an owned cell and the table owns that reference until release.
//! - Scalars are inline in `elephc_value`; no table entry exists for null/bool/int/float.
//! - v4.0 has one default context, so the incoming context pointer is accepted but not
//!   used for routing yet; a second context is rejected by the handle's context id.

use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};

use elephc_host_abi::handle::{Handle, HandleTable};
use elephc_host_abi::hooks::{RuntimeHooks, INVALID_CELL, RUNTIME_HOOKS_VERSION};
use elephc_host_abi::{status, tag, Value};

/// Context id used by the v4.0 default context.
const DEFAULT_CONTEXT_ID: u16 = 1;

/// Runtime state owned by the bridge.
struct HostState {
    hooks: RuntimeHooks,
    handles: HandleTable,
}

/// Installed hook table and handle table. `None` means no runtime bootstrapped yet.
static STATE: Mutex<Option<HostState>> = Mutex::new(None);

/// Locks the bridge state, mapping a poisoned mutex to a runtime failure.
fn lock_state() -> Result<MutexGuard<'static, Option<HostState>>, i32> {
    STATE.lock().map_err(|_| status::RUNTIME_FAILURE)
}

/// Runs `operation` with an installed bridge state.
fn with_state<T>(
    operation: impl FnOnce(&mut HostState) -> Result<T, i32>,
) -> Result<T, i32> {
    let mut guard = lock_state()?;
    let state = guard.as_mut().ok_or(status::CONTEXT_DESTROYED)?;
    operation(state)
}

/// Clears the bridge state; used by tests and context teardown.
#[cfg(test)]
fn reset_state() {
    if let Ok(mut guard) = lock_state() {
        *guard = None;
    }
}

/// Returns whether a tag is backed by a handle table entry.
fn is_handled_tag(value_tag: u32) -> bool {
    matches!(
        value_tag,
        tag::STRING
            | tag::ARRAY
            | tag::OBJECT
            | tag::EXCEPTION_DETAIL
            | tag::CALLABLE
            | tag::RESOURCE
            | tag::REFERENCE
            | tag::ITERABLE
    )
}

/// Resolves a handled value to its table handle and cell id.
fn resolve_handled(state: &HostState, value: &Value) -> Result<(Handle, u64), i32> {
    if !is_handled_tag(value.tag) {
        return Err(status::UNSUPPORTED_TYPE);
    }
    let handle = Handle::from_raw(value.handle).ok_or(status::INVALID_HANDLE)?;
    if handle.context() != DEFAULT_CONTEXT_ID {
        return Err(status::WRONG_CONTEXT);
    }
    let cell = state.handles.resolve(handle)?;
    Ok((handle, cell))
}

/// Installs the runtime hook table used by every value entry point.
///
/// # Safety
/// `hooks` must point to a readable [`RuntimeHooks`] whose function pointers stay valid
/// for the lifetime of the context.
#[no_mangle]
pub unsafe extern "C" fn elephc_host_abi_install_hooks(hooks: *const RuntimeHooks) -> i32 {
    if hooks.is_null() {
        return status::INVALID_ARGUMENT;
    }
    let hooks = unsafe { *hooks };
    if hooks.abi_version != RUNTIME_HOOKS_VERSION {
        return status::UNSUPPORTED_TYPE;
    }
    let handles = match HandleTable::new(DEFAULT_CONTEXT_ID) {
        Some(handles) => handles,
        None => return status::RUNTIME_FAILURE,
    };
    match lock_state() {
        Ok(mut guard) => {
            // `elephc_init` is idempotent: a repeated install with the same hook
            // version must keep the live handle table instead of invalidating
            // every value the host already holds.
            if let Some(existing) = guard.as_ref() {
                if existing.hooks.abi_version == hooks.abi_version {
                    return status::OK;
                }
                return status::UNSUPPORTED_TYPE;
            }
            *guard = Some(HostState { hooks, handles });
            status::OK
        }
        Err(error) => error,
    }
}

/// Writes a value's public tag.
///
/// # Safety
/// `value` and `out_tag` must be valid for reads and writes respectively.
#[no_mangle]
pub unsafe extern "C" fn elephc_value_type(
    _context: *mut c_void,
    value: *const Value,
    out_tag: *mut u32,
) -> i32 {
    if value.is_null() || out_tag.is_null() {
        return status::INVALID_ARGUMENT;
    }
    let value = unsafe { &*value };
    unsafe { *out_tag = value.tag };
    status::OK
}

/// Adds one host reference to a handled value.
///
/// # Safety
/// `value` must point to a readable [`Value`] obtained from this bridge.
#[no_mangle]
pub unsafe extern "C" fn elephc_value_retain(
    _context: *mut c_void,
    value: *const Value,
) -> i32 {
    if value.is_null() {
        return status::INVALID_ARGUMENT;
    }
    let value = unsafe { &*value };
    if !is_handled_tag(value.tag) {
        return status::OK;
    }
    with_state(|state| {
        let (handle, cell) = resolve_handled(state, value)?;
        let hook_status = unsafe { (state.hooks.retain)(cell) };
        if hook_status != status::OK {
            return Err(hook_status);
        }
        if let Err(error) = state.handles.retain(handle) {
            let _ = unsafe { (state.hooks.release)(cell) };
            return Err(error);
        }
        Ok(())
    })
    .map_or_else(|error| error, |_| status::OK)
}

/// Releases one host reference from a handled value.
///
/// # Safety
/// `value` must point to a readable [`Value`] obtained from this bridge.
#[no_mangle]
pub unsafe extern "C" fn elephc_value_release(
    _context: *mut c_void,
    value: *const Value,
) -> i32 {
    if value.is_null() {
        return status::INVALID_ARGUMENT;
    }
    let value = unsafe { &*value };
    if !is_handled_tag(value.tag) {
        return status::OK;
    }
    with_state(|state| {
        let (handle, cell) = resolve_handled(state, value)?;
        state.handles.release(handle)?;
        let hook_status = unsafe { (state.hooks.release)(cell) };
        if hook_status != status::OK {
            return Err(hook_status);
        }
        Ok(())
    })
    .map_or_else(|error| error, |_| status::OK)
}

/// Copies a byte string into a handled PHP string value.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len` is non-zero, and `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn elephc_string_new(
    _context: *mut c_void,
    ptr: *const u8,
    len: u64,
    out: *mut Value,
) -> i32 {
    if out.is_null() || (len > 0 && ptr.is_null()) {
        return status::INVALID_ARGUMENT;
    }
    with_state(|state| {
        let cell = unsafe { (state.hooks.box_string)(ptr, len) };
        if cell == INVALID_CELL {
            return Err(status::ALLOCATION_FAILURE);
        }
        let handle = match state.handles.insert(cell) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = unsafe { (state.hooks.release)(cell) };
                return Err(error);
            }
        };
        unsafe {
            *out = Value {
                handle: handle.raw(),
                tag: tag::STRING,
                flags: 0,
            };
        }
        Ok(())
    })
    .map_or_else(|error| error, |_| status::OK)
}

/// Borrows a handled string's bytes and length.
///
/// # Safety
/// `value`, `out_ptr` and `out_len` must be valid; the returned pointer is borrowed from
/// the cell and stays valid until the value is released.
#[no_mangle]
pub unsafe extern "C" fn elephc_string_view(
    _context: *mut c_void,
    value: *const Value,
    out_ptr: *mut *const u8,
    out_len: *mut u64,
) -> i32 {
    if value.is_null() || out_ptr.is_null() || out_len.is_null() {
        return status::INVALID_ARGUMENT;
    }
    let value = unsafe { &*value };
    if value.tag != tag::STRING {
        return status::UNSUPPORTED_TYPE;
    }
    with_state(|state| {
        let (_, cell) = resolve_handled(state, value)?;
        let hook_status = unsafe { (state.hooks.string_view)(cell, out_ptr, out_len) };
        if hook_status != status::OK {
            return Err(hook_status);
        }
        Ok(())
    })
    .map_or_else(|error| error, |_| status::OK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use elephc_host_abi::hooks::{BoxFloatFn, BoxIntFn, BoxNullFn, BoxStringFn, ReleaseFn, RetainFn, StringViewFn, UnboxFn};
    use std::collections::HashMap;
    use std::ptr;
    use std::slice;
    use std::sync::Mutex;

    /// One mock cell. Strings are the only payload the first slice needs.
    struct MockCell {
        refs: usize,
        bytes: Vec<u8>,
    }

    /// Mock runtime storage shared by the hook functions.
    struct MockRuntime {
        next_cell: u64,
        cells: HashMap<u64, MockCell>,
    }

    static MOCK: Mutex<Option<MockRuntime>> = Mutex::new(None);
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    /// Installs fresh mock hooks and returns the serialization guard for one test.
    fn install_mock() -> MutexGuard<'static, ()> {
        let guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        *MOCK.lock().unwrap_or_else(|error| error.into_inner()) = Some(MockRuntime {
            next_cell: 1,
            cells: HashMap::new(),
        });
        reset_state();
        let hooks = mock_hooks();
        let code = unsafe { elephc_host_abi_install_hooks(&hooks) };
        assert_eq!(code, status::OK, "mock hooks must install");
        guard
    }

    /// Builds the mock hook table used by every test.
    fn mock_hooks() -> RuntimeHooks {
        RuntimeHooks {
            abi_version: RUNTIME_HOOKS_VERSION,
            reserved: 0,
            box_null: mock_box_null as BoxNullFn,
            box_bool: mock_box_int as BoxIntFn,
            box_int: mock_box_int as BoxIntFn,
            box_float: mock_box_float as BoxFloatFn,
            box_string: mock_box_string as BoxStringFn,
            unbox: mock_unbox as UnboxFn,
            string_view: mock_string_view as StringViewFn,
            retain: mock_retain as RetainFn,
            release: mock_release as ReleaseFn,
        }
    }

    /// Boxes a mock null cell; the string slice never calls it.
    unsafe extern "C" fn mock_box_null() -> u64 {
        0
    }

    /// Boxes a mock integer cell; the string slice never calls it.
    unsafe extern "C" fn mock_box_int(_value: i64) -> u64 {
        0
    }

    /// Boxes a mock float cell; the string slice never calls it.
    unsafe extern "C" fn mock_box_float(_value: f64) -> u64 {
        0
    }

    /// Copies bytes into a new mock string cell.
    unsafe extern "C" fn mock_box_string(ptr: *const u8, len: u64) -> u64 {
        let bytes = if len == 0 {
            Vec::new()
        } else {
            unsafe { slice::from_raw_parts(ptr, len as usize) }.to_vec()
        };
        let mut guard = MOCK.lock().unwrap_or_else(|error| error.into_inner());
        let runtime = guard.as_mut().expect("mock runtime must be installed");
        let cell = runtime.next_cell;
        runtime.next_cell += 1;
        runtime.cells.insert(cell, MockCell { refs: 1, bytes });
        cell
    }

    /// Borrows a mock string cell's bytes.
    unsafe extern "C" fn mock_string_view(cell: u64, out_ptr: *mut *const u8, out_len: *mut u64) -> i32 {
        if out_ptr.is_null() || out_len.is_null() {
            return status::INVALID_ARGUMENT;
        }
        let guard = MOCK.lock().unwrap_or_else(|error| error.into_inner());
        let runtime = guard.as_ref().expect("mock runtime must be installed");
        let Some(cell) = runtime.cells.get(&cell) else {
            return status::INVALID_HANDLE;
        };
        unsafe {
            *out_ptr = cell.bytes.as_ptr();
            *out_len = cell.bytes.len() as u64;
        }
        status::OK
    }

    /// Unboxes a mock cell; the string slice never calls it.
    unsafe extern "C" fn mock_unbox(_cell: u64, _tag: *mut u32, _lo: *mut u64, _hi: *mut u64) -> i32 {
        status::UNSUPPORTED_TYPE
    }

    /// Adds one reference to a mock cell.
    unsafe extern "C" fn mock_retain(cell: u64) -> i32 {
        let mut guard = MOCK.lock().unwrap_or_else(|error| error.into_inner());
        let runtime = guard.as_mut().expect("mock runtime must be installed");
        let Some(cell) = runtime.cells.get_mut(&cell) else {
            return status::INVALID_HANDLE;
        };
        cell.refs += 1;
        status::OK
    }

    /// Releases one reference from a mock cell.
    unsafe extern "C" fn mock_release(cell: u64) -> i32 {
        let mut guard = MOCK.lock().unwrap_or_else(|error| error.into_inner());
        let runtime = guard.as_mut().expect("mock runtime must be installed");
        let Some(entry) = runtime.cells.get_mut(&cell) else {
            return status::INVALID_HANDLE;
        };
        entry.refs -= 1;
        if entry.refs == 0 {
            runtime.cells.remove(&cell);
        }
        status::OK
    }

    /// Creates a string, views it, retains it and releases it through the C entry points.
    #[test]
    fn string_roundtrip_and_refcount() {
        let _guard = install_mock();
        let input = b"A\0B";
        let mut value = Value { handle: 0, tag: 0, flags: 0 };
        let code = unsafe {
            elephc_string_new(ptr::null_mut(), input.as_ptr(), input.len() as u64, &mut value)
        };
        assert_eq!(code, status::OK);
        assert_eq!(value.tag, tag::STRING);
        assert_ne!(value.handle, 0);

        let mut ptr_out: *const u8 = ptr::null();
        let mut len_out = 0u64;
        let code = unsafe {
            elephc_string_view(ptr::null_mut(), &value, &mut ptr_out, &mut len_out)
        };
        assert_eq!(code, status::OK);
        assert_eq!(len_out, input.len() as u64);
        let bytes = unsafe { slice::from_raw_parts(ptr_out, len_out as usize) };
        assert_eq!(bytes, input);

        assert_eq!(unsafe { elephc_value_retain(ptr::null_mut(), &value) }, status::OK);
        assert_eq!(unsafe { elephc_value_release(ptr::null_mut(), &value) }, status::OK);
        assert_eq!(unsafe { elephc_value_release(ptr::null_mut(), &value) }, status::OK);
        assert_eq!(
            unsafe { elephc_value_release(ptr::null_mut(), &value) },
            status::INVALID_HANDLE
        );
        let code = unsafe {
            elephc_string_view(ptr::null_mut(), &value, &mut ptr_out, &mut len_out)
        };
        assert_eq!(code, status::INVALID_HANDLE);
    }

    /// A zero-length string accepts a null pointer and round-trips as empty bytes.
    #[test]
    fn empty_string_accepts_null_pointer() {
        let _guard = install_mock();
        let mut value = Value { handle: 0, tag: 0, flags: 0 };
        let code = unsafe {
            elephc_string_new(ptr::null_mut(), ptr::null(), 0, &mut value)
        };
        assert_eq!(code, status::OK);
        let mut ptr_out: *const u8 = ptr::null();
        let mut len_out = 7u64;
        let code = unsafe {
            elephc_string_view(ptr::null_mut(), &value, &mut ptr_out, &mut len_out)
        };
        assert_eq!(code, status::OK);
        assert_eq!(len_out, 0);
        assert_eq!(unsafe { elephc_value_release(ptr::null_mut(), &value) }, status::OK);
    }

    /// A non-empty string with a null pointer is rejected before calling the runtime.
    #[test]
    fn string_new_rejects_null_ptr_with_bytes() {
        let _guard = install_mock();
        let mut value = Value { handle: 0, tag: 0, flags: 0 };
        let code = unsafe {
            elephc_string_new(ptr::null_mut(), ptr::null(), 1, &mut value)
        };
        assert_eq!(code, status::INVALID_ARGUMENT);
    }

    /// Scalars have no table entry and retain/release are no-ops.
    #[test]
    fn scalar_retain_and_release_are_noops() {
        let _guard = install_mock();
        let value = Value {
            handle: 42,
            tag: tag::INT,
            flags: 0,
        };
        assert_eq!(unsafe { elephc_value_retain(ptr::null_mut(), &value) }, status::OK);
        assert_eq!(unsafe { elephc_value_release(ptr::null_mut(), &value) }, status::OK);
    }

    /// The tag accessor reads the stored public tag.
    #[test]
    fn value_type_reports_the_tag() {
        let _guard = install_mock();
        let value = Value { handle: 0, tag: tag::BOOL, flags: 0 };
        let mut out_tag = 99u32;
        let code = unsafe { elephc_value_type(ptr::null_mut(), &value, &mut out_tag) };
        assert_eq!(code, status::OK);
        assert_eq!(out_tag, tag::BOOL);
    }

    /// A hook table from another version is refused before any state is replaced.
    #[test]
    fn incompatible_hook_version_is_refused() {
        let _guard = install_mock();
        let mut hooks = RuntimeHooks {
            abi_version: RUNTIME_HOOKS_VERSION + 1,
            reserved: 0,
            box_null: mock_box_null as BoxNullFn,
            box_bool: mock_box_int as BoxIntFn,
            box_int: mock_box_int as BoxIntFn,
            box_float: mock_box_float as BoxFloatFn,
            box_string: mock_box_string as BoxStringFn,
            unbox: mock_unbox as UnboxFn,
            string_view: mock_string_view as StringViewFn,
            retain: mock_retain as RetainFn,
            release: mock_release as ReleaseFn,
        };
        let code = unsafe { elephc_host_abi_install_hooks(&mut hooks) };
        assert_eq!(code, status::UNSUPPORTED_TYPE);
    }

    /// Re-installing the same hook version keeps the live handle table.
    #[test]
    fn repeated_install_keeps_live_handles() {
        let _guard = install_mock();
        let input = b"keep";
        let mut value = Value { handle: 0, tag: 0, flags: 0 };
        assert_eq!(
            unsafe {
                elephc_string_new(
                    ptr::null_mut(),
                    input.as_ptr(),
                    input.len() as u64,
                    &mut value,
                )
            },
            status::OK
        );

        let hooks = mock_hooks();
        assert_eq!(
            unsafe { elephc_host_abi_install_hooks(&hooks) },
            status::OK,
            "a repeated install with the same version must not invalidate handles"
        );

        let mut ptr_out: *const u8 = ptr::null();
        let mut len_out = 0u64;
        assert_eq!(
            unsafe { elephc_string_view(ptr::null_mut(), &value, &mut ptr_out, &mut len_out) },
            status::OK
        );
        assert_eq!(len_out, input.len() as u64);
        assert_eq!(
            unsafe { elephc_value_release(ptr::null_mut(), &value) },
            status::OK
        );
    }
}
