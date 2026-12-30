//! Purpose:
//! Home of the PHP `asin` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `asin` is a pure-data builtin whose return type
//!   (`Float`) is fully determined by its declaration. The registry common path
//!   infers the argument and enforces arity before falling back to `returns`.


builtin! {
    contract: "asin",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Asin,
    ),
}
