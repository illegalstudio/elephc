//! Purpose:
//! Binds the shared `pcntl_wifcontinued` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The operation decodes the native child-status representation for the target.

builtin! {
    contract: "pcntl_wifcontinued",
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::WIfContinued,
    ),
}
