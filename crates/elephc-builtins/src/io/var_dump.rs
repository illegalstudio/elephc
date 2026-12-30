//! Purpose:
//! Home of the PHP `var_dump` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `var_dump` is a pure-data builtin whose return type
//!   (`Void`) is fully determined by its declaration. The registry common path
//!   infers every argument and enforces arity before falling back to `returns`.
//! - `var_dump` is variadic (`var_dump($value, ...$values)`): each argument is
//!   dumped independently in source order, matching PHP.


builtin! {
    contract: "var_dump",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::VarDump,
    ),
}
