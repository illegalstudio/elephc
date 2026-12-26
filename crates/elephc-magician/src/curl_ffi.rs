//! Purpose:
//! Raw `elephc_curl_*` C ABI declarations plus safe Rust wrappers for the eval curl
//! builtins (`crate::interpreter::builtins::curl`). This module owns EVERY unresolved
//! reference to the bridge: nothing else in this crate declares `elephc_curl_*` directly.
//!
//! Called from:
//! - `crate::interpreter::builtins::curl`'s home files.
//! - `crate::stream_resources::types`'s `EvalStreamResources::drop`, to free any curl
//!   easy handles an eval context still owns when it is torn down.
//!
//! Key details:
//! - COMPILED ONLY BEHIND THE `curl` CARGO FEATURE (see `Cargo.toml`'s header), which is
//!   OFF by default. `crate::interpreter::builtins::curl`'s module doc has the full
//!   argument for why: these `extern "C"` declarations reference symbols this crate does
//!   not itself provide, exactly like `crates/elephc-curl`'s own declarations of raw
//!   libcurl symbols. `cargo build`/`cargo test -p elephc-magician` WITHOUT `--features
//!   curl` never compiles this file at all, so it costs nothing for every existing
//!   consumer of this crate.
//! - MIRRORS `crates/elephc-curl/src/abi.rs` EXACTLY: every signature here is copied from
//!   that file's `#[no_mangle] pub extern "C" fn` declarations, not reinvented. Consult
//!   that file (not libcurl's own docs) for what each entry point actually does.
//! - NO REIMPLEMENTED HTTP. Every wrapper below does nothing but marshal bytes across the
//!   FFI boundary and call the bridge; the transfer itself, TLS, and every `CURLOPT_*`
//!   semantic all live in `elephc-curl` and, transitively, the pinned libcurl it links.

// The `CurlHandle`/`CurlMultiHandle`/`CurlShareHandle` OPTION KIND CODES
// `elephc_curl_option_kind()` answers, copied verbatim from
// `crates/elephc-curl/src/options.rs`'s `KIND_*` constants (that module is `pub(crate)`
// inside `elephc-curl` and this crate has no path dependency on it — see this module's
// header — so the codes are forked data, exactly like the shared curl constant catalog).
pub(crate) const KIND_INVALID: i32 = 0;
pub(crate) const KIND_LONG: i32 = 1;
pub(crate) const KIND_STRING: i32 = 2;
pub(crate) const KIND_SLIST: i32 = 3;
pub(crate) const KIND_OFF_T: i32 = 4;
pub(crate) const KIND_PHP_LAYER: i32 = 5;
pub(crate) const KIND_UNSUPPORTED: i32 = 6;
pub(crate) const KIND_SHARE: i32 = 7;
pub(crate) const KIND_CALLBACK: i32 = 8;
/// The four PHP-STREAM options (`CURLOPT_FILE`, `CURLOPT_INFILE`/`CURLOPT_READDATA`,
/// `CURLOPT_WRITEHEADER`, `CURLOPT_STDERR`). The AOT build implements them in the curl
/// prelude by composing its callback slots; `eval()` carries the callback slots but no PHP
/// stream it could hand them, so these four still take the honest "not supported by this
/// build" warning plus `false`.
pub(crate) const KIND_STREAM: i32 = 9;

// `elephc_curl_easy_str_op`'s `op` codes, copied verbatim from
// `crates/elephc-curl/src/abi.rs`'s `ELEPHC_CURL_STR_OP_*` constants.
pub(crate) const STR_OP_ESCAPE: i32 = 1;
pub(crate) const STR_OP_UNESCAPE: i32 = 2;
pub(crate) const STR_OP_INFO_STRING: i32 = 3;
pub(crate) const STR_OP_INFO_SLIST: i32 = 4;
pub(crate) const STR_OP_INFO_ALL: i32 = 5;
pub(crate) const STR_OP_INFO_CERTINFO: i32 = 6;

// `elephc_curl_multi_setopt`'s three-way answer, copied verbatim from
// `crates/elephc-curl/src/multi.rs`'s `MULTI_SETOPT_*` constants: `1` applied, `0` a real
// PHP option this build cannot carry (or one libcurl refused) -> `false` plus a warning,
// `-1` not a cURL multi option at all -> php-src's own `ValueError`.
pub(crate) const MULTI_SETOPT_APPLIED: i32 = 1;
pub(crate) const MULTI_SETOPT_UNSUPPORTED: i32 = 0;
pub(crate) const MULTI_SETOPT_INVALID: i32 = -1;

// `elephc_curl_multi_info_read`'s `field` selectors, copied verbatim from
// `crates/elephc-curl/src/multi.rs`'s `INFO_FIELD_*` constants. `ADVANCE` pops one message
// off libcurl's queue (destructively) and parks it; the other four read the parked
// message's fields.
pub(crate) const INFO_FIELD_ADVANCE: i64 = 0;
pub(crate) const INFO_FIELD_MSG: i64 = 1;
pub(crate) const INFO_FIELD_RESULT: i64 = 2;
pub(crate) const INFO_FIELD_EASY_ID: i64 = 3;
pub(crate) const INFO_FIELD_QUEUED: i64 = 4;

// `elephc_curl_share_setopt`'s three-way answer, copied verbatim from
// `crates/elephc-curl/src/share.rs`'s `SHARE_SETOPT_*` constants. Unlike the multi side
// there is no "real option this build cannot carry" bucket — `REFUSED` is a value libcurl
// itself declined, which is a plain `false` and never a fabricated warning.
pub(crate) const SHARE_SETOPT_APPLIED: i32 = 1;
pub(crate) const SHARE_SETOPT_REFUSED: i32 = 0;
pub(crate) const SHARE_SETOPT_INVALID: i32 = -1;

// `elephc_curl_mime_part_field`'s `kind` codes, copied verbatim from
// `crates/elephc-curl/src/mime.rs`'s `FIELD_*` constants (spelled out as literals in
// `crate::curl_prelude::__elephc_curl_build_multipart` too).
pub(crate) const MIME_FIELD_NAME: i32 = 0;
pub(crate) const MIME_FIELD_DATA: i32 = 1;
pub(crate) const MIME_FIELD_FILEDATA: i32 = 2;
pub(crate) const MIME_FIELD_TYPE: i32 = 3;
pub(crate) const MIME_FIELD_FILENAME: i32 = 4;

// `elephc_curl_easy_set_callback`'s `slot` indices, copied verbatim from
// `crates/elephc-curl/src/callbacks.rs`'s `SLOT_*` constants. NOT `CURLOPT_*` numbers —
// the option-number-to-slot mapping lives on the PHP/eval side, exactly as
// `crate::curl_prelude::curl_setopt`'s `$kind === 8` branch spells it out.
pub(crate) const SLOT_WRITE: i32 = 0;
pub(crate) const SLOT_HEADER: i32 = 1;
pub(crate) const SLOT_READ: i32 = 2;
pub(crate) const SLOT_PROGRESS: i32 = 3;
pub(crate) const SLOT_DEBUG: i32 = 4;
pub(crate) const SLOT_XFERINFO: i32 = 5;
pub(crate) const SLOT_PREREQ: i32 = 6;
pub(crate) const SLOT_COUNT: usize = 7;

/// `crates/elephc-curl/src/callbacks.rs`'s `CallSpec::result_kind`: the PHP return value
/// is read as an integer.
pub(crate) const RESULT_INT: i64 = 0;
/// `crates/elephc-curl/src/callbacks.rs`'s `CallSpec::result_kind`: the PHP return value
/// is read as a string and copied into `CallSpec::out_buf`, capped at `out_cap`.
pub(crate) const RESULT_STRING: i64 = 1;
/// The read trampoline's combined result kind: the PHP callable may return a string (upload
/// bytes) or an int (libcurl's own read answer, published as the adapter result with
/// `out_len = -1`).
pub(crate) const RESULT_STRING_OR_INT: i64 = 2;

/// Runtime value tags the callback argument marshalling uses, copied verbatim from
/// `crates/elephc-curl/src/callbacks.rs`'s own `TAG_*` constants (which in turn mirror
/// `__rt_mixed_from_value`'s tag numbering). These are the ONLY three the bridge's six
/// trampolines ever produce.
pub(crate) const CALL_TAG_INT: i64 = elephc_memoir::ValueTag::INT.abi_i64();
pub(crate) const CALL_TAG_STRING: i64 = elephc_memoir::ValueTag::STRING.abi_i64();
pub(crate) const CALL_TAG_NULL: i64 = elephc_memoir::ValueTag::NULL.abi_i64();

/// One PHP argument in the `(tag, lo, hi)` triple shape the bridge's trampolines build.
/// LAYOUT IS LOAD-BEARING and copied verbatim from `crates/elephc-curl/src/callbacks.rs`'s
/// `CallArg`: the bridge builds an array of these and the adapter walks it with a 24-byte
/// stride. `CALL_TAG_STRING` puts the byte pointer in `lo` and the byte length in `hi`, and
/// those bytes are a TRANSIENT libcurl buffer — the adapter must copy them out before it
/// returns.
#[repr(C)]
pub(crate) struct CallArg {
    pub(crate) tag: i64,
    pub(crate) lo: i64,
    pub(crate) hi: i64,
}

/// The call description the bridge's trampolines hand to the installed adapter. FIELD
/// OFFSETS ARE LOAD-BEARING and copied verbatim from `crates/elephc-curl/src/callbacks.rs`'s
/// `CallSpec` — the AOT adapter reads them as raw displacements, so this eval adapter must
/// agree with the bridge's own layout exactly.
///
/// `argv` describes the arguments AFTER `$ch`; the adapter itself supplies `$ch` as
/// argument 0 (in AOT because only generated code can box an object, and here because only
/// the interpreter knows the eval table key behind the handle).
#[repr(C)]
pub(crate) struct CallSpec {
    pub(crate) argc: i64,
    pub(crate) argv: *const CallArg,
    pub(crate) result_kind: i64,
    pub(crate) out_buf: *mut u8,
    pub(crate) out_cap: i64,
    /// Written by the adapter: bytes copied into `out_buf` for [`RESULT_STRING`].
    pub(crate) out_len: i64,
    /// Written by the adapter: `0` on a normal return, `-1` when the PHP callable threw.
    pub(crate) status: i64,
}

unsafe extern "C" {
    /// Classifies a curl option by the native setter ABI that can carry its value.
    fn elephc_curl_option_kind(opt: i64) -> i32;
    /// Allocates and registers an easy handle with write capture and error state; returns zero on failure.
    fn elephc_curl_easy_init() -> i64;
    /// Sets the URL from NUL-free bytes; returns zero for invalid handles, bytes, or native failure.
    fn elephc_curl_easy_set_url(id: i64, ptr: *const u8, len: usize) -> i32;
    /// Sets a supported long or off_t option; returns zero when the option or handle is invalid.
    fn elephc_curl_easy_setopt_long(id: i64, opt: i32, value: i64) -> i32;
    /// Sets a supported string option, using binary-safe storage for POSTFIELDS.
    fn elephc_curl_easy_setopt_str(id: i64, opt: i32, ptr: *const u8, len: usize) -> i32;
    /// Sets a list option from NUL-terminated items, with an empty blob representing an empty list.
    fn elephc_curl_easy_setopt_slist(id: i64, opt: i32, ptr: *const u8, len: usize) -> i32;
    /// Runs the transfer after clearing capture and error state; returns zero for native transfer failure.
    fn elephc_curl_easy_perform(id: i64) -> i32;
    /// Returns the most recent transfer CURLcode, or zero when no transfer error is stored.
    fn elephc_curl_easy_errno(id: i64) -> i32;
    /// Copies the transfer error message and publishes its required length through out_len.
    fn elephc_curl_easy_error(id: i64, out: *mut u8, out_cap: usize, out_len: *mut usize) -> i32;
    /// Writes a long info field to out; rejects invalid handles or a mismatched info type.
    fn elephc_curl_easy_getinfo_long(id: i64, info: i32, out: *mut i64) -> i32;
    /// Writes a double info field to out; rejects invalid handles or a mismatched info type.
    fn elephc_curl_easy_getinfo_double(id: i64, info: i32, out: *mut f64) -> i32;
    /// Runs a string-producing operation and stores its result in the handle scratch buffer.
    fn elephc_curl_easy_str_op(
        id: i64,
        op: i32,
        ptr: *const u8,
        len: usize,
        number: i64,
    ) -> i32;
    /// Returns borrowed scratch bytes valid until the next bridge call that touches the handle.
    fn elephc_curl_easy_take_scratch(id: i64, ptr: *mut *mut u8, len: *mut usize) -> i32;
    /// Returns borrowed response bytes valid until the next bridge call that touches the handle.
    fn elephc_curl_easy_take_body(id: i64, ptr: *mut *mut u8, len: *mut usize) -> i32;
    /// Resets native options and PHP-layer state to their defaults.
    fn elephc_curl_easy_reset(id: i64) -> i32;
    /// Applies a pause bitmask and returns the raw CURLcode.
    fn elephc_curl_easy_pause(id: i64, bitmask: i32) -> i32;
    /// Runs connection upkeep and returns the raw CURLcode.
    fn elephc_curl_easy_upkeep(id: i64) -> i32;
    /// Duplicates an easy handle and its bridge state; returns zero on failure.
    fn elephc_curl_easy_duphandle(id: i64) -> i64;
    /// Copies the native CURLcode message and reports the required output length.
    fn elephc_curl_strerror(code: i32, out: *mut u8, out_cap: usize, out_len: *mut usize) -> i32;
    /// Removes an easy handle and releases its native resources; ignores unknown handles.
    fn elephc_curl_easy_free(id: i64);
    /// Writes the native version and feature inventory as JSON with its required output length.
    fn elephc_curl_global_info(out_json: *mut u8, cap: usize, len: *mut usize) -> i32;
    /// Allocates a multi handle; returns zero on native allocation failure.
    fn elephc_curl_multi_init() -> i64;
    /// Attaches an easy handle to a multi handle and returns the raw CURLMcode.
    fn elephc_curl_multi_add(multi_id: i64, easy_id: i64) -> i32;
    /// Detaches an easy handle from a multi handle and returns the raw CURLMcode.
    fn elephc_curl_multi_remove(multi_id: i64, easy_id: i64) -> i32;
    fn elephc_curl_multi_detach(multi_id: i64, easy_id: i64, report_error: i64) -> i32;
    /// Drives attached transfers and returns the running count in the high word and CURLMcode in the low word.
    fn elephc_curl_multi_perform(multi_id: i64) -> i64;
    /// Waits for ready transfer descriptors up to timeout_ms; returns minus one for native failure.
    fn elephc_curl_multi_select(multi_id: i64, timeout_ms: i64) -> i32;
    /// Reads a selected field from the multi handle completion queue.
    fn elephc_curl_multi_info_read(multi_id: i64, field: i64) -> i64;
    /// Applies a supported integer multi option and returns the bridge option-status code.
    fn elephc_curl_multi_setopt(multi_id: i64, opt: i64, value: i64) -> i32;
    /// Returns the most recent multi-operation CURLMcode.
    fn elephc_curl_multi_errno(multi_id: i64) -> i32;
    /// Copies the native CURLMcode message and reports the required output length.
    fn elephc_curl_multi_strerror(code: i32, out: *mut u8, out_cap: usize, out_len: *mut usize)
        -> i32;
    /// Detaches remaining easy handles and releases the multi handle.
    fn elephc_curl_multi_free(multi_id: i64);
    /// Allocates a share handle; returns zero on native allocation failure.
    fn elephc_curl_share_init() -> i64;
    /// Finds or creates a process-lifetime share for the encoded lock-data list; returns zero on failure.
    fn elephc_curl_share_persistent_init(ptr: *const u8, len: usize) -> i64;
    /// Applies a supported integer share option and returns the bridge option-status code.
    fn elephc_curl_share_setopt(share_id: i64, opt: i64, value: i64) -> i32;
    /// Returns the most recent share-operation CURLSHcode.
    fn elephc_curl_share_errno(share_id: i64) -> i32;
    /// Copies the native CURLSHcode message and reports the required output length.
    fn elephc_curl_share_strerror(code: i32, out: *mut u8, out_cap: usize, out_len: *mut usize)
        -> i32;
    /// Associates an easy handle with a share handle; returns zero on invalid handles or native refusal.
    fn elephc_curl_easy_set_share(easy_id: i64, share_id: i64) -> i32;
    /// Releases a share when no easy handles retain it; persistent shares remain process-owned.
    fn elephc_curl_share_free(share_id: i64);
    /// Starts a pending MIME builder while retaining any already attached request body.
    fn elephc_curl_mime_new(id: i64) -> i32;
    /// Appends an empty part to the pending MIME builder.
    fn elephc_curl_mime_add_part(id: i64) -> i32;
    /// Sets a pending MIME field, allowing binary bytes only for the data field.
    fn elephc_curl_mime_part_field(id: i64, kind: i32, ptr: *const u8, len: usize) -> i32;
    /// Attaches the pending MIME builder as the request POST body.
    fn elephc_curl_mime_post(id: i64) -> i32;
    /// Discards the pending MIME builder without attaching it.
    fn elephc_curl_mime_abort(id: i64) -> i32;
    /// Installs or clears a native callback slot with the supplied descriptor and adapter.
    fn elephc_curl_easy_set_callback(
        id: i64,
        slot: i32,
        descriptor: *mut std::ffi::c_void,
        self_obj: *mut std::ffi::c_void,
        adapter: *const std::ffi::c_void,
    ) -> i32;
    /// Reports and clears the bridge flag recording a PHP callback exception.
    fn elephc_curl_take_callback_threw() -> i32;
}

/// Copies bytes out of a "probe for length, then fill" ABI entry point (the
/// `elephc_curl_easy_error`/`elephc_curl_strerror`/`elephc_curl_global_info` shape):
/// every one of them reports the required length through `out_len` even on the `0`-cap
/// probe call, exactly like `elephc-curl`'s own `publish_bytes` documents.
fn read_sized(
    mut call: impl FnMut(*mut u8, usize, *mut usize) -> i32,
) -> Vec<u8> {
    elephc_memoir::runtime_bytes::copy_sized_output(|pointer, capacity, written| {
        call(pointer, capacity, written) != 0
    })
}

/// Classifies a `curl_setopt()` option number. See `KIND_*` above.
pub(crate) fn option_kind(opt: i64) -> i32 {
    unsafe { elephc_curl_option_kind(opt) }
}

/// Allocates a fresh easy handle. `None` on libcurl allocation failure.
pub(crate) fn easy_init() -> Option<i64> {
    let id = unsafe { elephc_curl_easy_init() };
    (id != 0).then_some(id)
}

/// Sets `CURLOPT_URL` from raw bytes.
pub(crate) fn easy_set_url(id: i64, url: &[u8]) -> bool {
    unsafe { elephc_curl_easy_set_url(id, url.as_ptr(), url.len()) != 0 }
}

/// Sets a `long`-valued option.
pub(crate) fn easy_setopt_long(id: i64, opt: i32, value: i64) -> bool {
    unsafe { elephc_curl_easy_setopt_long(id, opt, value) != 0 }
}

/// Sets a string-valued option from raw (possibly NUL-containing) bytes.
pub(crate) fn easy_setopt_str(id: i64, opt: i32, value: &[u8]) -> bool {
    unsafe { elephc_curl_easy_setopt_str(id, opt, value.as_ptr(), value.len()) != 0 }
}

/// Sets a `struct curl_slist *` option from a NUL-FRAMED item blob (see
/// `elephc-curl`'s own doc: each item's bytes followed by one `0` byte).
pub(crate) fn easy_setopt_slist(id: i64, opt: i32, blob: &[u8]) -> bool {
    unsafe { elephc_curl_easy_setopt_slist(id, opt, blob.as_ptr(), blob.len()) != 0 }
}

/// Runs the configured transfer to completion.
pub(crate) fn easy_perform(id: i64) -> bool {
    unsafe { elephc_curl_easy_perform(id) != 0 }
}

/// Returns the most recent transfer's raw `CURLcode` (`0` = `CURLE_OK`).
pub(crate) fn easy_errno(id: i64) -> i32 {
    unsafe { elephc_curl_easy_errno(id) }
}

/// Returns the most recent transfer's error message (empty when there was none).
pub(crate) fn easy_error(id: i64) -> Vec<u8> {
    read_sized(|ptr, cap, len| unsafe { elephc_curl_easy_error(id, ptr, cap, len) })
}

/// Reads a `long`-typed `curl_easy_getinfo` field.
pub(crate) fn easy_getinfo_long(id: i64, info: i32) -> Option<i64> {
    let mut out: i64 = 0;
    (unsafe { elephc_curl_easy_getinfo_long(id, info, &mut out) } != 0).then_some(out)
}

/// Reads a `double`-typed `curl_easy_getinfo` field.
pub(crate) fn easy_getinfo_double(id: i64, info: i32) -> Option<f64> {
    let mut out: f64 = 0.0;
    (unsafe { elephc_curl_easy_getinfo_double(id, info, &mut out) } != 0).then_some(out)
}

/// Runs one string-producing scratch operation (`STR_OP_*`) and copies its result out
/// immediately, honouring the "borrowed until overwritten" convention
/// `elephc_curl_easy_take_scratch` documents.
pub(crate) fn easy_str_op(id: i64, op: i32, argument: &[u8], number: i64) -> Option<Vec<u8>> {
    let produced =
        unsafe { elephc_curl_easy_str_op(id, op, argument.as_ptr(), argument.len(), number) };
    if produced == 0 {
        return None;
    }
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len: usize = 0;
    if unsafe { elephc_curl_easy_take_scratch(id, &mut ptr, &mut len) } == 0 {
        return None;
    }
    if len == 0 || ptr.is_null() {
        return Some(Vec::new());
    }
    unsafe { elephc_memoir::runtime_bytes::copy_borrowed(ptr, len) }
}

/// Returns the RETURNTRANSFER-captured body, copied out immediately (the same
/// "borrowed until overwritten" convention `easy_str_op` uses).
pub(crate) fn easy_take_body(id: i64) -> Option<Vec<u8>> {
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len: usize = 0;
    if unsafe { elephc_curl_easy_take_body(id, &mut ptr, &mut len) } == 0 {
        return None;
    }
    if len == 0 || ptr.is_null() {
        return Some(Vec::new());
    }
    unsafe { elephc_memoir::runtime_bytes::copy_borrowed(ptr, len) }
}

/// Resets every libcurl option on the handle to its default.
pub(crate) fn easy_reset(id: i64) -> bool {
    unsafe { elephc_curl_easy_reset(id) != 0 }
}

/// Applies a `CURLPAUSE_*` bitmask, returning libcurl's raw `CURLcode`.
pub(crate) fn easy_pause(id: i64, bitmask: i32) -> i32 {
    unsafe { elephc_curl_easy_pause(id, bitmask) }
}

/// Runs `curl_easy_upkeep`.
pub(crate) fn easy_upkeep(id: i64) -> bool {
    unsafe { elephc_curl_easy_upkeep(id) != 0 }
}

/// Duplicates the handle. `None` on an unknown id or libcurl allocation failure.
pub(crate) fn easy_duphandle(id: i64) -> Option<i64> {
    let copy = unsafe { elephc_curl_easy_duphandle(id) };
    (copy != 0).then_some(copy)
}

/// Returns libcurl's own message for a `CURLcode` (empty for a code libcurl does not
/// recognize).
pub(crate) fn strerror(code: i32) -> Vec<u8> {
    read_sized(|ptr, cap, len| unsafe { elephc_curl_strerror(code, ptr, cap, len) })
}

/// Removes the handle from the bridge's table and runs `curl_easy_cleanup` on it.
/// A no-op for an unknown/already-freed id.
pub(crate) fn easy_free(id: i64) {
    unsafe { elephc_curl_easy_free(id) }
}

/// Returns the `curl_version()` JSON blob (empty when the bridge could not produce it).
pub(crate) fn global_info_json() -> Vec<u8> {
    read_sized(|ptr, cap, len| unsafe { elephc_curl_global_info(ptr, cap, len) })
}

/// Allocates a fresh multi handle. `None` on libcurl allocation failure.
pub(crate) fn multi_init() -> Option<i64> {
    let id = unsafe { elephc_curl_multi_init() };
    (id != 0).then_some(id)
}

/// Attaches an easy handle to a multi handle, returning libcurl's raw `CURLMcode`
/// (`0` = `CURLM_OK`) — exactly `curl_multi_add_handle()`'s own return value.
pub(crate) fn multi_add(multi: i64, easy: i64) -> i64 {
    i64::from(unsafe { elephc_curl_multi_add(multi, easy) })
}

/// Detaches an easy handle from a multi handle, returning libcurl's raw `CURLMcode`.
pub(crate) fn multi_remove(multi: i64, easy: i64) -> i64 {
    i64::from(unsafe { elephc_curl_multi_remove(multi, easy) })
}

/// Detaches an easy handle during close while preserving the previous multi error.
pub(crate) fn multi_detach_for_close(multi: i64, easy: i64) -> i64 {
    i64::from(unsafe { elephc_curl_multi_detach(multi, easy, 0) })
}

/// Drives every attached transfer as far as it can go without blocking, answering
/// `(still_running, CURLMcode)`.
///
/// The bridge packs BOTH of `curl_multi_exec()`'s outputs into one `i64` — the count in
/// the high 32 bits and the code in the low 32 — and the low half is SIGN-EXTENDED here,
/// exactly as `crate::curl_prelude::curl_multi_exec` does it in PHP: a `CURLMcode` can be
/// negative (`CURLM_CALL_MULTI_PERFORM` is `-1`) and the packing carries it as an unsigned
/// 32-bit field, so without this `-1` would surface as `4294967295`.
pub(crate) fn multi_perform(multi: i64) -> (i64, i64) {
    let packed = unsafe { elephc_curl_multi_perform(multi) };
    let running = (packed >> 32) & 0xFFFF_FFFF;
    let mut code = packed & 0xFFFF_FFFF;
    if code >= 0x8000_0000 {
        code -= 0x1_0000_0000;
    }
    (running, code)
}

/// Waits up to `timeout_ms` for an attached transfer to become ready, answering the number
/// of ready descriptors or `-1` on a libcurl error — `curl_multi_select()`'s contract.
pub(crate) fn multi_select(multi: i64, timeout_ms: i64) -> i64 {
    i64::from(unsafe { elephc_curl_multi_select(multi, timeout_ms) })
}

/// Reads the multi handle's completion queue one field at a time (see the `INFO_FIELD_*`
/// constants above).
pub(crate) fn multi_info_read(multi: i64, field: i64) -> i64 {
    unsafe { elephc_curl_multi_info_read(multi, field) }
}

/// Applies an integer-valued `CURLMOPT_*` option, answering one of the `MULTI_SETOPT_*`
/// codes above.
pub(crate) fn multi_setopt(multi: i64, opt: i64, value: i64) -> i32 {
    unsafe { elephc_curl_multi_setopt(multi, opt, value) }
}

/// Returns the `CURLMcode` from the most recent multi operation (`curl_multi_errno()`).
pub(crate) fn multi_errno(multi: i64) -> i64 {
    i64::from(unsafe { elephc_curl_multi_errno(multi) })
}

/// Returns libcurl's own message for a `CURLMcode` — a DIFFERENT numbering space from
/// `CURLcode`, hence a different entry point from `strerror` above.
pub(crate) fn multi_strerror(code: i32) -> Vec<u8> {
    read_sized(|ptr, cap, len| unsafe { elephc_curl_multi_strerror(code, ptr, cap, len) })
}

/// Detaches every still-attached easy handle and runs `curl_multi_cleanup`. A no-op for an
/// unknown/already-freed id.
pub(crate) fn multi_free(multi: i64) {
    unsafe { elephc_curl_multi_free(multi) }
}

/// Allocates a fresh share handle. `None` on libcurl allocation failure.
pub(crate) fn share_init() -> Option<i64> {
    let id = unsafe { elephc_curl_share_init() };
    (id != 0).then_some(id)
}

/// Finds (or creates) the PROCESS-LIFETIME share behind PHP 8.5's
/// `curl_share_init_persistent()`, keyed by the comma-separated decimal `CURL_LOCK_DATA_*`
/// list in `csv` — the same encoding `crate::curl_prelude::curl_share_init_persistent`
/// builds. `None` on libcurl allocation failure or a malformed list.
pub(crate) fn share_persistent_init(csv: &[u8]) -> Option<i64> {
    let id = unsafe { elephc_curl_share_persistent_init(csv.as_ptr(), csv.len()) };
    (id != 0).then_some(id)
}

/// Applies an integer-valued `CURLSHOPT_*` option, answering one of the `SHARE_SETOPT_*`
/// codes above.
pub(crate) fn share_setopt(share: i64, opt: i64, value: i64) -> i32 {
    unsafe { elephc_curl_share_setopt(share, opt, value) }
}

/// Returns the `CURLSHcode` from the most recent share operation (`curl_share_errno()`).
pub(crate) fn share_errno(share: i64) -> i64 {
    i64::from(unsafe { elephc_curl_share_errno(share) })
}

/// Returns libcurl's own message for a `CURLSHcode` — again its own numbering space.
pub(crate) fn share_strerror(code: i32) -> Vec<u8> {
    read_sized(|ptr, cap, len| unsafe { elephc_curl_share_strerror(code, ptr, cap, len) })
}

/// Points an easy handle's `CURLOPT_SHARE` at a share handle. `false` for an unknown id on
/// either side or a libcurl refusal.
pub(crate) fn easy_set_share(easy: i64, share: i64) -> bool {
    unsafe { elephc_curl_easy_set_share(easy, share) != 0 }
}

/// Requests that a share handle be released. DEFERRED inside the bridge while easy handles
/// are still attached, and a documented no-op for a persistent share — see
/// `crates/elephc-curl/src/share.rs`'s module doc.
pub(crate) fn share_free(share: i64) {
    unsafe { elephc_curl_share_free(share) }
}

/// Starts a fresh `curl_mime` builder on the handle (`CURLOPT_POSTFIELDS`'s array form),
/// discarding any earlier PENDING builder and leaving whatever is already ATTACHED alone.
pub(crate) fn mime_new(id: i64) -> bool {
    unsafe { elephc_curl_mime_new(id) != 0 }
}

/// Appends a fresh, empty part to the pending builder.
pub(crate) fn mime_add_part(id: i64) -> bool {
    unsafe { elephc_curl_mime_add_part(id) != 0 }
}

/// Sets one `MIME_FIELD_*` field on the current pending part. `MIME_FIELD_DATA` is
/// binary-safe; every other kind must be NUL-free (the bridge rejects an embedded NUL).
pub(crate) fn mime_part_field(id: i64, kind: i32, value: &[u8]) -> bool {
    unsafe { elephc_curl_mime_part_field(id, kind, value.as_ptr(), value.len()) != 0 }
}

/// Attaches the pending builder via `CURLOPT_MIMEPOST`.
pub(crate) fn mime_post(id: i64) -> bool {
    unsafe { elephc_curl_mime_post(id) != 0 }
}

/// Discards the pending builder without attaching it, for a walk that failed partway. Never
/// a failure — this is a cleanup call, not a status query.
pub(crate) fn mime_abort(id: i64) {
    unsafe {
        elephc_curl_mime_abort(id);
    }
}

/// Installs (`descriptor` non-null) or clears (`descriptor` null) one callback slot.
///
/// # Safety
/// `descriptor`/`self_obj` are opaque to the bridge, which only ever hands them back to
/// `adapter` — the eval side passes small integers rather than pointers, so neither can
/// dangle. `adapter` must be an `extern "C" fn(*mut c_void, *mut c_void, *mut CallSpec)
/// -> i64` honouring `CallSpec`'s layout contract above; see
/// `crate::interpreter::builtins::curl::callbacks`.
pub(crate) unsafe fn easy_set_callback(
    id: i64,
    slot: i32,
    descriptor: *mut std::ffi::c_void,
    self_obj: *mut std::ffi::c_void,
    adapter: *const std::ffi::c_void,
) -> bool {
    unsafe { elephc_curl_easy_set_callback(id, slot, descriptor, self_obj, adapter) != 0 }
}

/// Reports (and clears) whether a PHP callback threw during the transfer that just ended —
/// the bridge's own gate, the SAME one `__rt_curl_rethrow_pending` consumes in the AOT
/// build.
pub(crate) fn take_callback_threw() -> bool {
    unsafe { elephc_curl_take_callback_threw() != 0 }
}

#[cfg(test)]
pub(crate) use test_stubs::record_handle_releases;

/// LINK-SATISFYING STAND-INS for `cargo test -p elephc-magician --features curl`, NOT a
/// curl fake. `EvalDirectHook::call`/`EvalValuesHook::call` are single functions
/// containing ONE match over every registered builtin name (see
/// `crate::interpreter::builtins::curl`'s module doc for the full argument), so as soon
/// as `--features curl` compiles this crate's dispatch table in, it is unconditionally
/// "live" for the whole test binary — Rust cannot dead-strip individual match arms — and
/// every `elephc_curl_*` symbol above needs SOME definition to link, regardless of which
/// specific `#[test]` runs. Real `elephc-curl` is deliberately never linked into this
/// crate's own test binary (that would need real pinned libcurl/OpenSSL/zlib present on
/// every machine that runs `cargo test`, which is exactly what
/// `crates/elephc-curl/src/tests.rs`'s own `elephc_curl_native` gate exists to avoid).
/// These provide the bare minimum so the LINKER is satisfied; they do not implement any
/// libcurl semantic. Tests that need real curl behavior belong in the AOT
/// `tests/codegen/curl/` suite instead, gated by `skip_without_curl_native`.
#[cfg(test)]
mod test_stubs {
    thread_local! {
        static HANDLE_RELEASES: std::cell::RefCell<Option<Vec<(&'static str, i64)>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Observes the native-release order of a test that uses the stubbed bridge.
    pub(crate) fn record_handle_releases(run: impl FnOnce()) -> Vec<(&'static str, i64)> {
        HANDLE_RELEASES.with(|releases| {
            assert!(releases.replace(Some(Vec::new())).is_none());
            run();
            releases.take().expect("active curl release capture")
        })
    }

    /// Records a bridge cleanup only while the current test is capturing releases.
    fn record_release(kind: &'static str, id: i64) {
        HANDLE_RELEASES.with(|releases| {
            if let Some(releases) = releases.borrow_mut().as_mut() {
                releases.push((kind, id));
            }
        });
    }

    /// Classifies the handful of options `crates/elephc-magician/src/stream_resources/
    /// tests` (the `CURLOPT_PRIVATE` retain/release regression) actually exercises,
    /// matching `crates/elephc-curl/src/options.rs`'s real table for exactly those
    /// entries; every other option answers `KIND_INVALID` (`0`), same as a genuinely
    /// unrecognized option — this stub does not attempt to reproduce the full table.
    #[no_mangle]
    extern "C" fn elephc_curl_option_kind(opt: i64) -> i32 {
        match opt {
            10002 => 2,  // CURLOPT_URL -> KIND_STRING
            10103 => 5,  // CURLOPT_PRIVATE -> KIND_PHP_LAYER
            19913 => 5,  // CURLOPT_RETURNTRANSFER -> KIND_PHP_LAYER
            _ => 0,      // KIND_INVALID
        }
    }
    /// Returns a fixed non-zero easy-handle id so eval tests can install handle state.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_init() -> i64 {
        // A fixed non-zero fake id: `curl_ffi::easy_init()` treats `0` as libcurl
        // allocation failure, and `curl_init()` (`crate::interpreter::builtins::curl::
        // curl_init`) hard-faults on that — tests need `curl_init()` to succeed so they
        // can reach `curl_setopt()`/`curl_getinfo()`'s own logic. Every eval `curl_init()`
        // call in a test gets its own independent `EvalStreamResources` table entry
        // regardless of this shared raw id, so reusing one value across handles is safe.
        42
    }
    /// Accepts URL assignment without invoking native libcurl in Magician unit tests.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_set_url(_id: i64, _ptr: *const u8, _len: usize) -> i32 {
        0
    }
    /// Accepts integer easy options without invoking native libcurl in unit tests.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_setopt_long(_id: i64, _opt: i32, _value: i64) -> i32 {
        0
    }
    /// Accepts string easy options without retaining the supplied test buffer.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_setopt_str(
        _id: i64,
        _opt: i32,
        _ptr: *const u8,
        _len: usize,
    ) -> i32 {
        0
    }
    /// Accepts serialized list options without retaining the supplied test buffer.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_setopt_slist(
        _id: i64,
        _opt: i32,
        _ptr: *const u8,
        _len: usize,
    ) -> i32 {
        0
    }
    /// Reports a successful no-op easy transfer for Magician unit tests.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_perform(_id: i64) -> i32 {
        0
    }
    /// Reports no easy-handle error for the native-free test stub.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_errno(_id: i64) -> i32 {
        0
    }
    /// Returns an empty easy-handle error message through the length out-parameter.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_error(
        _id: i64,
        _out: *mut u8,
        _out_cap: usize,
        out_len: *mut usize,
    ) -> i32 {
        if !out_len.is_null() {
            unsafe {
                *out_len = 0;
            }
        }
        0
    }
    /// Accepts integer info queries without writing a native result in unit tests.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_getinfo_long(_id: i64, _info: i32, _out: *mut i64) -> i32 {
        0
    }
    /// Accepts floating-point info queries without writing a native result in unit tests.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_getinfo_double(_id: i64, _info: i32, _out: *mut f64) -> i32 {
        0
    }
    /// Reports success for native-free escape, unescape, and info-string operations.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_str_op(
        _id: i64,
        _op: i32,
        _ptr: *const u8,
        _len: usize,
        _number: i64,
    ) -> i32 {
        0
    }
    /// Reports an empty scratch result through the bridge's take-buffer ABI.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_take_scratch(
        _id: i64,
        _ptr: *mut *mut u8,
        len: *mut usize,
    ) -> i32 {
        if !len.is_null() {
            unsafe {
                *len = 0;
            }
        }
        0
    }
    /// Reports an empty response body through the bridge's take-buffer ABI.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_take_body(
        _id: i64,
        _ptr: *mut *mut u8,
        len: *mut usize,
    ) -> i32 {
        if !len.is_null() {
            unsafe {
                *len = 0;
            }
        }
        0
    }
    /// Accepts easy-handle reset without native state in unit tests.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_reset(_id: i64) -> i32 {
        0
    }
    /// Returns the sentinel pause result expected by eval dispatch tests.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_pause(_id: i64, _bitmask: i32) -> i32 {
        43
    }
    /// Reports successful upkeep for the native-free easy-handle stub.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_upkeep(_id: i64) -> i32 {
        0
    }
    /// Reports duplication failure because unit tests do not clone native handles.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_duphandle(_id: i64) -> i64 {
        0
    }
    /// Returns an empty diagnostic for arbitrary cURL error codes in unit tests.
    #[no_mangle]
    extern "C" fn elephc_curl_strerror(
        _code: i32,
        _out: *mut u8,
        _out_cap: usize,
        out_len: *mut usize,
    ) -> i32 {
        if !out_len.is_null() {
            unsafe {
                *out_len = 0;
            }
        }
        0
    }
    /// Accepts easy-handle destruction without owning native state.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_free(id: i64) {
        record_release("easy", id);
    }
    /// Returns an empty global-info payload through the bridge's JSON buffer ABI.
    #[no_mangle]
    extern "C" fn elephc_curl_global_info(_out_json: *mut u8, _cap: usize, len: *mut usize) -> i32 {
        if !len.is_null() {
            unsafe {
                *len = 0;
            }
        }
        0
    }
    /// A fixed non-zero fake id, for the same reason `elephc_curl_easy_init` returns one:
    /// `curl_multi_init()` hard-throws on `0`, and the eval-side table gives every call its
    /// own independent entry regardless of the shared raw id.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_init() -> i64 {
        7
    }
    /// Accepts adding an easy handle to the fixed test multi handle.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_add(_multi_id: i64, _easy_id: i64) -> i32 {
        0
    }
    /// Accepts removing an easy handle from the fixed test multi handle.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_remove(_multi_id: i64, _easy_id: i64) -> i32 {
        0
    }
    /// Accepts closing an attachment without setting the test multi's last error.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_detach(_multi_id: i64, _easy_id: i64, _report_error: i64) -> i32 {
        0
    }
    /// Reports a successful multi perform with no running transfers.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_perform(_multi_id: i64) -> i64 {
        0
    }
    /// Reports an immediate successful select for the native-free multi stub.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_select(_multi_id: i64, _timeout_ms: i64) -> i32 {
        0
    }
    /// Reports no queued completion message for any requested multi-info field.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_info_read(_multi_id: i64, _field: i64) -> i64 {
        0
    }
    /// Classifies exactly the way `crates/elephc-curl/src/multi.rs`'s real
    /// `multi_option_kind` does for the handful of numbers the magician unit tests reach:
    /// the six `long` options apply, `CURLMOPT_PUSHFUNCTION` (20014) is a real-but-
    /// uncarryable option, everything else is not a multi option at all.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_setopt(_multi_id: i64, opt: i64, _value: i64) -> i32 {
        match opt {
            3 | 6 | 7 | 8 | 13 | 16 | 30_009 | 30_010 => 1,
            20_014 => 0,
            _ => -1,
        }
    }
    /// Reports no multi-handle error for the native-free test stub.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_errno(_multi_id: i64) -> i32 {
        0
    }
    /// Returns an empty multi error message through the length out-parameter.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_strerror(
        _code: i32,
        _out: *mut u8,
        _out_cap: usize,
        out_len: *mut usize,
    ) -> i32 {
        if !out_len.is_null() {
            unsafe {
                *out_len = 0;
            }
        }
        0
    }
    /// Accepts multi-handle destruction without owning native state.
    #[no_mangle]
    extern "C" fn elephc_curl_multi_free(multi_id: i64) {
        record_release("multi", multi_id);
    }
    /// Returns a fixed non-zero share-handle id for eval resource tests.
    #[no_mangle]
    extern "C" fn elephc_curl_share_init() -> i64 {
        11
    }
    /// Returns a distinct fixed id for persistent share-handle tests.
    #[no_mangle]
    extern "C" fn elephc_curl_share_persistent_init(_ptr: *const u8, _len: usize) -> i64 {
        13
    }
    /// `CURLSHOPT_SHARE` (1) and `CURLSHOPT_UNSHARE` (2) apply; every other number is
    /// php-src's own `ValueError`, matching `crates/elephc-curl/src/share.rs`'s
    /// `share_option_kind` for exactly those entries.
    #[no_mangle]
    extern "C" fn elephc_curl_share_setopt(_share_id: i64, opt: i64, _value: i64) -> i32 {
        match opt {
            1 | 2 => 1,
            _ => -1,
        }
    }
    /// Reports no share-handle error for the native-free test stub.
    #[no_mangle]
    extern "C" fn elephc_curl_share_errno(_share_id: i64) -> i32 {
        0
    }
    /// Returns an empty share error message through the length out-parameter.
    #[no_mangle]
    extern "C" fn elephc_curl_share_strerror(
        _code: i32,
        _out: *mut u8,
        _out_cap: usize,
        out_len: *mut usize,
    ) -> i32 {
        if !out_len.is_null() {
            unsafe {
                *out_len = 0;
            }
        }
        0
    }
    /// Reports successful attachment of a test share handle to an easy handle.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_set_share(_easy_id: i64, _share_id: i64) -> i32 {
        1
    }
    /// Accepts share-handle destruction without owning native state.
    #[no_mangle]
    extern "C" fn elephc_curl_share_free(share_id: i64) {
        record_release("share", share_id);
    }
    /// Reports successful creation of native-free MIME state for an easy handle.
    #[no_mangle]
    extern "C" fn elephc_curl_mime_new(_id: i64) -> i32 {
        0
    }
    /// Reports successful addition of a part to native-free MIME state.
    #[no_mangle]
    extern "C" fn elephc_curl_mime_add_part(_id: i64) -> i32 {
        0
    }
    /// Accepts a MIME part field without retaining the supplied test buffer.
    #[no_mangle]
    extern "C" fn elephc_curl_mime_part_field(
        _id: i64,
        _kind: i32,
        _ptr: *const u8,
        _len: usize,
    ) -> i32 {
        0
    }
    /// Reports successful attachment of native-free MIME state to the easy handle.
    #[no_mangle]
    extern "C" fn elephc_curl_mime_post(_id: i64) -> i32 {
        0
    }
    /// Reports that native-free MIME state was present and aborted.
    #[no_mangle]
    extern "C" fn elephc_curl_mime_abort(_id: i64) -> i32 {
        1
    }
    /// Accepts callback installation without retaining interpreter pointers in tests.
    #[no_mangle]
    extern "C" fn elephc_curl_easy_set_callback(
        _id: i64,
        _slot: i32,
        _descriptor: *mut std::ffi::c_void,
        _self_obj: *mut std::ffi::c_void,
        _adapter: *const std::ffi::c_void,
    ) -> i32 {
        1
    }
    /// Reports that no native callback raised an eval exception.
    #[no_mangle]
    extern "C" fn elephc_curl_take_callback_threw() -> i32 {
        0
    }
}
