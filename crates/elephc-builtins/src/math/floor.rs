//! Purpose:
//! Home of the PHP `floor` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `floor` is a pure-data builtin whose return type
//!   (`Float`) is fully determined by its declaration. The registry common path
//!   infers the argument and enforces arity before falling back to `returns`.


builtin! {
    contract: "floor",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Floor,
    ),
}
