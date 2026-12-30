//! Purpose:
//! Home of the PHP `ob_get_level` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Pure-data builtin: return type (`Int`, the nesting depth, 0 = no buffering)
//!   is fully determined by the declaration.


builtin! {
    contract: "ob_get_level",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ObGetLevel,
    ),
}
