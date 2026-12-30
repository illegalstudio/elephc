//! Purpose:
//! Binds the shared `pcntl_fork` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Parent, child, and failure return values are passed through unchanged.

builtin! {
    contract: "pcntl_fork",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::Fork),
}
