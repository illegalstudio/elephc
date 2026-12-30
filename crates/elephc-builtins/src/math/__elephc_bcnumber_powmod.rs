//! Purpose:
//! Binds the internal immutable Number powmod decimal operation.
//!
//! Called from:
//! - The shared builtin registry and generated Number methods.
//!
//! Key details:
//! - The Number engine determines scale independently of bcscale().

builtin! {
    contract: "__elephc_bcnumber_powmod",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::BcNumberPowmod,
    ),
}
