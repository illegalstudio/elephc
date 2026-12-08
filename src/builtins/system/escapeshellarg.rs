//! Purpose:
//! Home of the PHP `escapeshellarg` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_escapeshellarg` is php-src's POSIX escaper: it wraps the argument in single
//!   quotes and turns each `'` into `'\''`. Bytes are classified with libc `mblen()` under
//!   the active `LC_CTYPE`, which a compiled program starts as PHP's `C.UTF-8`.
//! - The backend raises PHP's `ValueError`s: a NUL byte in `$arg`, and a source or
//!   result past the `sysconf(_SC_ARG_MAX)` limit.

builtin! {
    contract: "escapeshellarg",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::EscapeShellArg,
    ),
}
