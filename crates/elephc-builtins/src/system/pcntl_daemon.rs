//! Purpose:
//! Binds Elephc's `pcntl_daemon` extension to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The shared contract hides this non-PHP convenience API under `--strict-php`.

builtin! {
    contract: "pcntl_daemon",
    semantics: crate::semantics::pcntl_semantics(elephc_ir::PcntlRuntime::Daemon),
}
