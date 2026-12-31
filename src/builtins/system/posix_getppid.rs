//! Purpose:
//! Binds `posix_getppid` to its typed POSIX runtime operation.
//!
//! Called from:
//! - The declarative AOT builtin registry.
//!
//! Key details:
//! - Returns the parent process id of the current process.

builtin! {
    contract: "posix_getppid",
    semantics: crate::builtins::semantics::pcntl_semantics(crate::ir::PcntlRuntime::PosixGetPpid),
}
