//! Purpose:
//! Binds the shared `pcntl_sigprocmask` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The optional old-mask output is write-only and may create a new local.

builtin! {
    contract: "pcntl_sigprocmask",
    check: super::pcntl_signal_support::check_sigprocmask,
    lazy_check: true,
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::SignalMask),
        crate::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted,
    ),
}
