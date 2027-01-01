//! Purpose:
//! Unit tests for the live-handle registry guarding every C-ABI entry that receives a context,
//! CData, call-builder, callback-call, or CType handle, and for the allocation bounds.
//!
//! Called from:
//! - `cargo test -p elephc-ffi` through the crate's test harness.
//!
//! Key details:
//! - Forged handles are arbitrary integers an attacker can plant in a PHP object (for example a
//!   crafted `unserialize()` payload); stale handles were released; misaligned handles are a
//!   live address plus one. None may be dereferenced, and each must record an FFI exception.
//! - The oversized-allocation tests assert the bound itself (a null result and a recorded
//!   exception), never wall-clock time or real memory pressure.

use std::ffi::CString;
use std::ptr::null;

use crate::abi::*;
use crate::context::{self, ERROR_EXCEPTION};

/// Integers that are never live handles: zero-adjacent, misaligned, and wild addresses.
const FORGED: [usize; 5] = [1, 0x1337, 4919, 0xdead_beef, usize::MAX];

/// Opens a context whose only declaration resolves in every process (`abs` from libc).
fn live_context() -> usize {
    let code = CString::new("int abs(int x);").unwrap();
    let handle = elephc_ffi_cdef(code.as_ptr(), null());
    assert_ne!(handle, 0, "cdef failed: {}", context::error_message());
    handle
}

/// Allocates one owned `int` CData in `context` and returns its handle.
fn live_cdata(context: usize) -> usize {
    let name = CString::new("int").unwrap();
    let handle = elephc_ffi_new(context, name.as_ptr(), true);
    assert_ne!(handle, 0, "new failed: {}", context::error_message());
    handle
}

/// Asserts the last recorded diagnostic is an FFI exception and clears it.
fn assert_exception_recorded() {
    assert_eq!(context::error_kind(), ERROR_EXCEPTION);
    elephc_ffi_clear_error();
}

/// A forged context handle is refused by every entry that takes one, never dereferenced.
#[test]
fn forged_context_handles_are_refused() {
    let int = CString::new("int").unwrap();
    for forged in FORGED {
        elephc_ffi_clear_error();
        assert_eq!(elephc_ffi_new(forged, int.as_ptr(), true), 0);
        assert_exception_recorded();
        assert!(context::context(forged).is_none());
        assert_exception_recorded();
        assert_eq!(elephc_ffi_type(forged, int.as_ptr()), 0);
        assert_exception_recorded();
        assert_eq!(elephc_ffi_call_begin(forged, int.as_ptr()), 0);
        elephc_ffi_clear_error();
        assert!(!elephc_ffi_constant_found(forged, int.as_ptr()));
        elephc_ffi_clear_error();
        assert_eq!(elephc_ffi_global_int(forged, int.as_ptr()), 0);
        elephc_ffi_clear_error();
    }
}

/// A live CData handle is not accepted as a context handle, and vice versa.
#[test]
fn handles_of_the_wrong_kind_are_refused() {
    let context = live_context();
    let data = live_cdata(context);
    assert!(context::context(data).is_none());
    assert_exception_recorded();
    assert!(context::cdata(context).is_none());
    assert_exception_recorded();
    elephc_ffi_release_cdata(context);
    assert!(context::context(context).is_some(), "context was freed as CData");
    elephc_ffi_release_cdata(data);
}

/// A forged CData handle is refused by the shared accessors and by the ABI entries.
#[test]
fn forged_cdata_handles_are_refused() {
    for forged in FORGED {
        elephc_ffi_clear_error();
        assert!(context::cdata(forged).is_none());
        assert_exception_recorded();
        assert!(context::cdata_mut(forged).is_none());
        assert_exception_recorded();
        assert_eq!(elephc_ffi_sizeof_cdata(forged), 0);
        elephc_ffi_clear_error();
        assert!(!elephc_ffi_free(forged));
        assert_exception_recorded();
        assert_eq!(elephc_ffi_cdata_clone(forged), 0);
        elephc_ffi_clear_error();
        assert_eq!(elephc_ffi_addr(forged), 0);
        elephc_ffi_clear_error();
        assert!(!elephc_ffi_memcpy(forged, forged, 1));
        elephc_ffi_clear_error();
        assert_eq!(elephc_ffi_array_length(forged), 0);
        elephc_ffi_clear_error();
        // Releasing a forged handle must neither free nor crash.
        elephc_ffi_release_cdata(forged);
    }
}

/// A released CData handle is stale: every accessor refuses it, and a second release is inert.
#[test]
fn stale_cdata_handles_are_refused() {
    let context = live_context();
    let data = live_cdata(context);
    assert!(context::cdata(data).is_some());
    elephc_ffi_release_cdata(data);
    assert!(context::cdata(data).is_none());
    assert_exception_recorded();
    assert_eq!(elephc_ffi_sizeof_cdata(data), 0);
    elephc_ffi_clear_error();
    elephc_ffi_release_cdata(data);
}

/// A live address plus one is misaligned for every box type and is never live.
#[test]
fn misaligned_handles_are_refused() {
    let context = live_context();
    let data = live_cdata(context);
    for live in [context, data] {
        assert!(context::cdata(live | 1).is_none());
        assert_exception_recorded();
        assert!(context::context(live | 1).is_none());
        assert_exception_recorded();
    }
    elephc_ffi_release_cdata(data);
}

/// Call-builder handles are validated by every argument/result entry and by release.
#[test]
fn forged_and_stale_call_handles_are_refused() {
    let context = live_context();
    let abs = CString::new("abs").unwrap();
    for forged in FORGED {
        elephc_ffi_clear_error();
        assert!(!elephc_ffi_call_arg_int(forged, 0, 1));
        assert_exception_recorded();
        assert!(!elephc_ffi_call_arg_null(forged, 0));
        elephc_ffi_clear_error();
        assert_eq!(elephc_ffi_call_result_int(forged), 0);
        elephc_ffi_clear_error();
        elephc_ffi_call_release(forged);
    }
    let call = elephc_ffi_call_begin(context, abs.as_ptr());
    assert_ne!(call, 0, "call_begin failed: {}", context::error_message());
    assert!(elephc_ffi_call_arg_int(call, 0, -3));
    elephc_ffi_call_release(call);
    // Stale: released once, so it is neither usable nor freeable a second time.
    assert!(!elephc_ffi_call_arg_int(call, 0, 1));
    assert_exception_recorded();
    elephc_ffi_call_release(call);
}

/// In-flight callback handles are validated before the callback accessors read them.
#[test]
fn forged_callback_call_handles_are_refused() {
    for forged in FORGED {
        elephc_ffi_clear_error();
        assert_eq!(crate::callback::elephc_ffi_callback_arg_count(forged), 0);
        assert_exception_recorded();
        assert_eq!(crate::callback::elephc_ffi_callback_name_len(forged), 0);
        assert_exception_recorded();
    }
}

/// A forged CType handle is bounds-checked against the type arena before any lookup.
#[test]
fn forged_type_handles_are_refused() {
    for forged in [0x1337usize, 4919, 0xdead_beef, usize::MAX] {
        elephc_ffi_clear_error();
        assert_eq!(elephc_ffi_type_size(forged), 0);
        assert_exception_recorded();
        assert_eq!(elephc_ffi_type_kind(forged), 0);
        assert_exception_recorded();
        assert_eq!(elephc_ffi_sizeof_type(forged), 0);
        assert_exception_recorded();
    }
}

/// An allocation the allocator cannot satisfy is refused (null) with no fixed cap in front of
/// it, and the ABI reports an FFI exception.
#[test]
fn oversized_cdata_allocation_is_refused() {
    elephc_memory_contract::fake::reset();
    assert_eq!(context::alloc_aligned(usize::MAX, 8), 0);
    assert_eq!(context::alloc_aligned(isize::MAX as usize, 64), 0);
    let context = live_context();
    let huge = CString::new("char[9223372036854775807]").unwrap();
    elephc_ffi_clear_error();
    assert_eq!(elephc_ffi_new(context, huge.as_ptr(), true), 0);
    assert_exception_recorded();
    // Small and aligned requests still succeed and come back zeroed.
    let small = context::alloc_aligned(64, 8);
    assert_ne!(small, 0);
    assert!(unsafe { std::slice::from_raw_parts(small as *const u8, 64) }
        .iter()
        .all(|byte| *byte == 0));
    unsafe { crate::charge::free_storage(small as *mut libc::c_void) };
    assert_eq!(elephc_memory_contract::fake::live(), 0);
}

/// CData storage stays charged for its lifetime and gives the bytes back when freed; a request
/// the host refuses never allocates, and no fixed ceiling exists below the host's limit.
#[test]
fn cdata_storage_is_charged_until_it_is_freed() {
    elephc_memory_contract::fake::reset();
    elephc_memory_contract::fake::set_limit(1 << 20);
    let kept = context::alloc_aligned(4096, 8);
    assert_ne!(kept, 0);
    assert_eq!(elephc_memory_contract::fake::live(), 4096);
    // Refused by the host: nothing is allocated or recorded.
    assert_eq!(context::alloc_aligned(1 << 21, 8), 0);
    assert_eq!(elephc_memory_contract::fake::refused(), 1);
    assert_eq!(elephc_memory_contract::fake::live(), 4096);
    // An over-aligned request takes the posix_memalign path under the same charge.
    let aligned = context::alloc_aligned(64, 64);
    assert_ne!(aligned, 0);
    assert_eq!(aligned % 64, 0);
    assert_eq!(elephc_memory_contract::fake::live(), 4096 + 64);
    unsafe { crate::charge::free_storage(kept as *mut libc::c_void) };
    unsafe { crate::charge::free_storage(aligned as *mut libc::c_void) };
    assert_eq!(elephc_memory_contract::fake::live(), 0);
    // A host limit far above the old 4 GiB cap now decides: the request reaches the allocator.
    elephc_memory_contract::fake::reset();
    elephc_memory_contract::fake::set_limit(u64::MAX);
    assert_eq!(context::alloc_aligned(isize::MAX as usize, 8), 0);
    assert_eq!(elephc_memory_contract::fake::live(), 0);
}

/// A loop that creates and frees CData never accumulates charge, so it cannot trip the limit.
#[test]
fn cdata_create_free_loop_does_not_accumulate_charge() {
    elephc_memory_contract::fake::reset();
    elephc_memory_contract::fake::set_limit(1 << 16);
    let context = live_context();
    let name = CString::new("char[4096]").unwrap();
    for _ in 0..64 {
        let handle = elephc_ffi_new(context, name.as_ptr(), true);
        assert_ne!(handle, 0, "new failed: {}", context::error_message());
        elephc_ffi_release_cdata(handle);
    }
    assert_eq!(elephc_memory_contract::fake::live(), 0);
    assert_eq!(elephc_memory_contract::fake::refused(), 0);
    elephc_memory_contract::fake::reset();
}

/// The result buffer for `FFI::string($ptr, $n)` is allocated fallibly.
#[test]
fn oversized_string_read_fails_with_an_exception() {
    elephc_ffi_clear_error();
    assert!(crate::memory::try_zeroed(usize::MAX).is_none());
    assert_exception_recorded();
    assert!(crate::memory::try_zeroed(isize::MAX as usize).is_none());
    assert_exception_recorded();
    assert_eq!(crate::memory::try_zeroed(4).unwrap(), vec![0u8; 4]);

    let context = live_context();
    let name = CString::new("char*").unwrap();
    let pointer = elephc_ffi_new(context, name.as_ptr(), true);
    assert_ne!(pointer, 0, "new failed: {}", context::error_message());
    let buffer = [7u8; 8];
    let data = context::cdata(pointer).unwrap();
    unsafe { std::ptr::write_unaligned(data.addr as *mut usize, buffer.as_ptr() as usize) };
    assert!(crate::memory::cdata_string(pointer, Some(isize::MAX as usize)).is_none());
    assert_exception_recorded();
    assert_eq!(crate::memory::cdata_string(pointer, Some(4)).unwrap(), vec![7u8; 4]);
    elephc_ffi_release_cdata(pointer);
}
