//! Purpose:
//! Binds the `pcntl_errno` alias to the typed last-PCNTL-error EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - This alias deliberately shares runtime state and lowering with `pcntl_get_last_error`.

builtin! {
    contract: "pcntl_errno",
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::GetLastError,
    ),
}
