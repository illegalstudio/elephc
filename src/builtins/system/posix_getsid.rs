//! Purpose:
//! Binds `posix_getsid` to its typed POSIX runtime operation.
//!
//! Called from:
//! - The declarative AOT builtin registry.
//!
//! Key details:
//! - Returns the session id of the selected process.

builtin! {
    contract: "posix_getsid",
    semantics: crate::builtins::semantics::pcntl_semantics(crate::ir::PcntlRuntime::PosixGetSid),
}
