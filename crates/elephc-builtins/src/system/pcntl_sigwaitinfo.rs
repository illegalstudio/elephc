//! Purpose:
//! Binds the Linux `pcntl_sigwaitinfo` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Success returns a boxed signal number and writes a heterogeneous siginfo array.

builtin! {
    contract: "pcntl_sigwaitinfo",
    check: super::pcntl_signal_support::check_sigwaitinfo,
    lazy_check: true,
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::SignalWaitInfo),
        crate::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted,
    ),
}
