//! Purpose:
//! Home of the PHP `escapeshellcmd` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_escapeshellcmd` is php-src's POSIX escaper: it backslashes shell
//!   metacharacters and quotes left without a partner. Bytes are classified with libc
//!   `mblen()` under the active `LC_CTYPE`, which a compiled program starts as PHP's
//!   `C.UTF-8`.
//! - The backend raises PHP's `ValueError`s: a NUL byte in `$command`, and a source or
//!   result past the `sysconf(_SC_ARG_MAX)` limit.

builtin! {
    contract: "escapeshellcmd",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::EscapeShellCmd,
    ),
}
