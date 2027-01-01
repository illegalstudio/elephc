//! Purpose:
//! Binds the shared `posix_getegid` contract to its typed effective-group-id EIR operation.
//!
//! Called from:
//! - `crate::builtins::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The bridge widens libc's `gid_t` to a PHP integer.

builtin! {
    contract: "posix_getegid",
    semantics: crate::builtins::semantics::pcntl_semantics(crate::ir::PcntlRuntime::PosixGetEgid),
}
