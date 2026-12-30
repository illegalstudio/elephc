//! Purpose:
//! Binds the shared `pcntl_setpriority` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Optional process-id and selector arguments retain PHP's zero defaults.

builtin! {
    contract: "pcntl_setpriority",
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::SetPriority,
    ),
}
