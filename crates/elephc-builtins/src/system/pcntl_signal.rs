//! Purpose:
//! Binds the shared `pcntl_signal` contract to callable-aware PCNTL EIR lowering.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Integer dispositions and AOT callable descriptors share one target-neutral handler table.
//! - Native installation failures are unsuppressible fatals, matching PHP PCNTL.

builtin! {
    contract: "pcntl_signal",
    check: super::pcntl_signal_support::check_signal,
    lazy_check: true,
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::Signal),
        crate::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted,
    ),
}
