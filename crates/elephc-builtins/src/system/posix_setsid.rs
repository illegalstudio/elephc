//! Purpose:
//! Binds the shared `posix_setsid` contract to its typed session-creation EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The bridge returns the new session identifier or the native `-1` failure sentinel.

builtin! {
    contract: "posix_setsid",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::SetSession),
}
