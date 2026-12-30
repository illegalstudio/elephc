//! Purpose:
//! Binds the shared `posix_strerror` contract to its typed POSIX error-message EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Lowering copies libc-owned message bytes into fresh PHP string storage.

builtin! {
    contract: "posix_strerror",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::PosixStrError),
}
