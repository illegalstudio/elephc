//! Purpose:
//! Binds the shared `pcntl_wait` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The child status is written back through the required first by-reference parameter.

builtin! {
    contract: "pcntl_wait",
    check: super::pcntl_wait_support::check_wait,
    lazy_check: true,
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::Wait),
        crate::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted,
    ),
}
