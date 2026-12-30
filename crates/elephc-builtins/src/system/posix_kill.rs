//! Purpose:
//! Binds the shared `posix_kill` contract to its typed signal-delivery EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - An out-of-range process id raises PHP's `ValueError`; the signal is truncated to a C int as in PHP.

builtin! {
    contract: "posix_kill",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::PosixKill),
}
