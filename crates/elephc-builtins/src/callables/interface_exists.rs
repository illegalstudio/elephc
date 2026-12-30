//! Purpose:
//! Home of the PHP `interface_exists` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The check hook validates that the first argument is a string literal and the
//!   optional autoload argument is a literal bool or int (AOT constraint).
//! - Arguments are pre-inferred by the registry common path before the hook runs.


builtin! {
    contract: "interface_exists",
    check: crate::callables::support::check_class_like_exists,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::InterfaceExists,
    ),
}
