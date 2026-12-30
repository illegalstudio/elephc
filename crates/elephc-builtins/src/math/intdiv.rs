//! Purpose:
//! Home of the PHP `intdiv` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `intdiv` is a pure-data builtin whose return type
//!   (`Int`) is fully determined by its declaration.


builtin! {
    contract: "intdiv",
    semantics: crate::semantics::eir_runtime_semantics(
        elephc_ir::RuntimeFnId::Intdiv,
        lower,
    ),
}


eir_runtime_lowering!(lower, elephc_ir::RuntimeFnId::Intdiv);
