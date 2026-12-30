//! Purpose:
//! Home of the PHP `md5` builtin: single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Arity (1–2 args) is validated by the registry's `check_arity` before the hook fires.


builtin! {
    contract: "md5",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Md5,
    ),
}
