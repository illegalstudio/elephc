//! Purpose:
//! Binds the Linux `pcntl_setns` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Omitted or null process identifiers select the current process in the bridge.

builtin! {
    contract: "pcntl_setns",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::SetNs),
}
