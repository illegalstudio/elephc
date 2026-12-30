//! Purpose:
//! Binds the Linux `pcntl_getcpu` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Availability is restricted by the semantic descriptor to supported Linux targets.

builtin! {
    contract: "pcntl_getcpu",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::GetCpu),
}
