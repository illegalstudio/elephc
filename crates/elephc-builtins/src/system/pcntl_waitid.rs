//! Purpose:
//! Binds the shared `pcntl_waitid` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The optional signal-information and PHP 8.5 resource-usage outputs are
//!   write-only and may create new locals.

builtin! {
    contract: "pcntl_waitid",
    check: super::pcntl_wait_support::check_waitid,
    lazy_check: true,
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::WaitId),
        crate::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted,
    ),
}
