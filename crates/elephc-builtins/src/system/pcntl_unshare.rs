//! Purpose:
//! Binds the Linux `pcntl_unshare` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Namespace changes remain process-global and are conservatively effectful.

builtin! {
    contract: "pcntl_unshare",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::Unshare),
}
