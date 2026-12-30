//! Purpose:
//! Binds the shared `pcntl_signal_get_handler` contract to PCNTL handler-table lookup.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Lookup returns an owned copy of the original PHP handler shape, not its invocation descriptor.

builtin! {
    contract: "pcntl_signal_get_handler",
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::SignalGetHandler,
    ),
}
