//! Purpose:
//! Groups the `__rt_curl_*` runtime helpers backing PHP's `ext/curl` easy handle. Each
//! one calls the `elephc_curl` C ABI through a fail-closed function-pointer slot, so the
//! SHARED, CACHED runtime object never names an `elephc_curl_*` symbol and a curl-free
//! program neither references the bridge nor needs `libcurl.a`.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()`.
//! - `__rt_curl_easy_free` additionally from `__rt_mixed_free_deep`'s resource-kind
//!   ladder (kind 6), which is what makes a `CurlHandle` object's teardown release the
//!   native handle.
//!
//! Key details:
//! - WHY INDIRECT SLOTS AND NOT DIRECT CALLS. These helpers live in the runtime object,
//!   which is built once per (target, heap size, feature set) and reused across programs.
//!   A direct `bl elephc_curl_easy_init` there would make EVERY compiled program carry an
//!   undefined libcurl symbol. The slots (`_elephc_curl_*_fn`, `.comm`-declared in
//!   `runtime::data::fixed`, zero by default) are published by the curl lowerings, which
//!   only ever appear in a program that actually uses curl. Same pattern, and same
//!   reasoning, as `_elephc_crypto_*_fn` (`runtime::strings::hash_context`).
//! - EVERY HELPER FAILS CLOSED on a null slot: it returns curl's own "nothing happened"
//!   answer (`false` / `0` / `""`) rather than branching into an unlinked symbol. A null
//!   slot means the bridge is not linked, which cannot happen on a path that reached a
//!   curl builtin, so these arms are defensive only.
//! - HANDLE IDENTITY: the ABI addresses easy handles by a small positive `i64` id from
//!   the bridge's own table, never by pointer. Id `0` is the bridge's "allocation failed"
//!   answer, so it is also the one id `__rt_curl_easy_init` turns into PHP `false`.

pub mod callbacks;
pub mod easy_body;
pub mod easy_error;
pub mod easy_free;
pub mod easy_getinfo;
pub mod easy_init;
pub mod easy_scalar;
pub mod multi;
pub mod share;
pub mod slots;
pub mod str_op;
pub mod version;
pub mod warn_option;

pub use callbacks::{emit_curl_invoke_callback, emit_curl_rethrow_pending};
pub use easy_body::emit_curl_easy_body;
pub use easy_error::{emit_curl_easy_error, emit_curl_strerror};
pub use easy_free::emit_curl_easy_free;
pub use easy_getinfo::{emit_curl_easy_getinfo_double, emit_curl_easy_getinfo_long};
pub use easy_init::{emit_curl_easy_copy, emit_curl_easy_from_id, emit_curl_easy_init};
pub use easy_scalar::emit_curl_easy_scalar_helpers;
pub use str_op::emit_curl_easy_str_op;
pub use version::emit_curl_version;
pub use warn_option::{
    emit_curl_multi_warn_unsupported_option, emit_curl_warn_unsupported_option,
};

/// Emits every `__rt_curl_*` helper for the target.
pub fn emit_curl(emitter: &mut elephc_abi::emit::Emitter) {
    emit_curl_easy_init(emitter);
    emit_curl_easy_copy(emitter);
    emit_curl_easy_from_id(emitter);
    emit_curl_easy_scalar_helpers(emitter);
    emit_curl_easy_body(emitter);
    emit_curl_easy_error(emitter);
    emit_curl_strerror(emitter);
    emit_curl_easy_getinfo_long(emitter);
    emit_curl_easy_getinfo_double(emitter);
    emit_curl_easy_str_op(emitter);
    emit_curl_version(emitter);
    emit_curl_easy_free(emitter);
    emit_curl_invoke_callback(emitter);
    emit_curl_rethrow_pending(emitter);
    emit_curl_warn_unsupported_option(emitter);
    emit_curl_multi_warn_unsupported_option(emitter);
    multi::emit_curl_multi(emitter);
    share::emit_curl_share(emitter);
}


