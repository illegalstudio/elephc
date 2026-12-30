//! Purpose:
//! Home of the internal `__elephc_curl_easy_getinfo_long` builtin: reads a `long`-typed
//! `CURLINFO_*` field from an easy handle's most recent transfer.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//! - The elephc-PHP body of `curl_getinfo()` in `elephc_preludes::curl_prelude`.
//!
//! Key details:
//! - See `__elephc_curl_easy_init` for why the curl builtins are internal.
//! - COVERS BOTH `CURLINFO_LONG` AND `CURLINFO_OFF_T`. The `$info` operand is forwarded to the
//!   bridge unchanged, which itself refuses (returns `false`) anything outside those two
//!   type ranges (`crates/elephc-curl/src/easy.rs`'s `getinfo_long`), so
//!   calling this with a non-`long`/`off_t` `CURLINFO_*` number is safe but useless. The PRELUDE
//!   dispatches to this builtin for every `CURLINFO_*` in either type mask
//!   (`elephc_preludes::curl_prelude::curl_getinfo`'s `$mask === 2097152 || $mask === 6291456` branch),
//!   not just `CURLINFO_HTTP_CODE`.
//! - Returns `int|false`: the fetched value on success, or `false` for an unknown handle, a
//!   non-`long` info type, or a libcurl `getinfo` failure. Declared `Mixed` rather than
//!   `int|false` because the checker does not narrow a `T|false` union after a `=== false`
//!   guard (`elephc_preludes::curl_prelude`'s divergence note); the prelude validates the result at
//!   runtime instead.

builtin! {
    contract: "__elephc_curl_easy_getinfo_long",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::CurlEasyGetinfoLong,
    ),
}
