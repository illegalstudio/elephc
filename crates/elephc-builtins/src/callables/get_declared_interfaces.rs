//! Purpose:
//! Home of the PHP `get_declared_interfaces` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Check hook returns `Array<Str>` unconditionally (zero-arg builtin).


builtin! {
    contract: "get_declared_interfaces",
    check: crate::callables::support::check_declared_names,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::GetDeclaredInterfaces,
    ),
}
