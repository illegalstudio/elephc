//! Purpose:
//! Home of the PHP `crypt` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_crypt` asks the crypto bridge's `elephc_crypto_crypt`, which implements php-src's
//!   own DES, extended DES, MD5, bcrypt and SHA-256/512 hashes rather than the platform's
//!   `crypt()`, so every target answers as PHP does.
//! - Both strings end at their first NUL byte, as in PHP; a salt no hash accepts answers `*0`,
//!   or `*1` when the salt starts with `*0`.

builtin! {
    contract: "crypt",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Crypt),
}
