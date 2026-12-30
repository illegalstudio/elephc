//! Purpose:
//! Binds the shared `pcntl_alarm` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The bridge call preserves the platform alarm API's unsigned return bits.

builtin! {
    contract: "pcntl_alarm",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::Alarm),
}
