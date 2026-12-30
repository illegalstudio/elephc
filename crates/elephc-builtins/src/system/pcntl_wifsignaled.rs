//! Purpose:
//! Binds the shared `pcntl_wifsignaled` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The operation decodes the native child-status representation for the target.

builtin! {
    contract: "pcntl_wifsignaled",
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::WIfSignaled,
    ),
}
