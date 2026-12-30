//! Purpose:
//! Home of the PHP `get_resource_type` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Pure-data builtin with no check hook; arity and arg inference are handled by the registry common path.
//! - The parameter is named `resource` (matching the PHP golden signature).


builtin! {
    contract: "get_resource_type",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::GetResourceType,
    ),
}
