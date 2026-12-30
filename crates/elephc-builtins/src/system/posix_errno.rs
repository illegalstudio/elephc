//! Purpose:
//! Binds the shared `posix_errno` contract to its typed POSIX last-error EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - This alias reads the same ext/posix last-error state as `posix_get_last_error()`.

builtin! {
    contract: "posix_errno",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::PosixGetLastError),
}
