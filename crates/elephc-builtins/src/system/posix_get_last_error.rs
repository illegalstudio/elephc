//! Purpose:
//! Binds the shared `posix_get_last_error` contract to its typed POSIX last-error EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - ext/posix keeps its own errno, separate from `pcntl_get_last_error()`, and success never clears it.

builtin! {
    contract: "posix_get_last_error",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::PosixGetLastError),
}
