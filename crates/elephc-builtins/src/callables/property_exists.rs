//! Purpose:
//! Registers PHP's `property_exists` metadata lookup as a typed builtin operation.
//!
//! Called from:
//! - The builtin registry through `crate::callables`.
//!
//! Key details:
//! - Static class metadata and eval-aware lookup remain backend implementation details.

builtin! {
    contract: "property_exists",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::PropertyExists,
    ),
}
