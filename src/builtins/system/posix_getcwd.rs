//! Purpose:
//! Binds PHP `posix_getcwd` to the typed POSIX current-directory operation.
//!
//! Called from:
//! - The builtin registry during checking and EIR lowering.
//!
//! Key details:
//! - The shared contract owns the `string|false` result; the PCNTL bridge records
//!   ext/posix errno only when the directory lookup fails.

builtin! {
    contract: "posix_getcwd",
    semantics: crate::builtins::semantics::pcntl_semantics(crate::ir::PcntlRuntime::PosixGetCwd),
}
