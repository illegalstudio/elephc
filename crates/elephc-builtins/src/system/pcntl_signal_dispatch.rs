//! Purpose:
//! Binds the shared `pcntl_signal_dispatch` contract to queued callback dispatch.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - Callback invocation runs outside the operating-system signal-handler context.

builtin! {
    contract: "pcntl_signal_dispatch",
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::SignalDispatch,
    ),
}
