//! Purpose:
//! Binds the internal immutable Number round decimal operation.
//!
//! Called from:
//! - The shared builtin registry and generated Number methods.
//!
//! Key details:
//! - The Number engine determines scale independently of bcscale().

builtin! {
    contract: "__elephc_bcnumber_round",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::BcNumberRound,
    ),
}
