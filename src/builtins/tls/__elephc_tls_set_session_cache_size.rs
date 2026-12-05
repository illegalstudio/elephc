//! Purpose:
//! Home of the internal `__elephc_tls_set_session_cache_size` builtin: it sets the server ssl.session_cache_size
//! in the libssl server-context cache.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//! - The PHP 8.6 stream-context prelude after it validates the option.
//!
//! Key details:
//! - The descriptor is owned by the PHP-rooted wrapped callable; this builtin only
//!   borrows the pointer for the duration of a handshake.
//! - It intentionally declares no bridge requirement: the pipeline selects the
//!   libssl TLS bridge from the `psk_client_cb` source literal, so a program that
//!   never names the option keeps the rustls bridge and pays no OpenSSL cost.

builtin! {
    contract: "__elephc_tls_set_session_cache_size",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::TlsSetServerSessionCacheSize,
    ),
}
