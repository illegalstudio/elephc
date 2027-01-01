//! Purpose:
//! Binds `posix_getpgid` to its typed POSIX runtime operation.
//!
//! Called from:
//! - The declarative AOT builtin registry.
//!
//! Key details:
//! - Returns the process group id of the selected process.

builtin! {
    contract: "posix_getpgid",
    semantics: crate::builtins::semantics::pcntl_semantics(crate::ir::PcntlRuntime::PosixGetPgid),
}
