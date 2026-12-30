//! Purpose:
//! Declares the internal late-static PDO factory class classifier.
//!
//! Called from:
//! - `PDO::connect()` in the generated PHP 8.4+ PDO prelude.
//!
//! Key details:
//! - The result distinguishes base PDO, each driver hierarchy, and generic PDO subclasses.
//! - `internal: true` keeps this compiler primitive out of PHP-visible builtin catalogs.

use crate::semantics::{
    internal_eir_semantics, BuiltinLoweringContext, BuiltinResultOwnership,
    LoweredBuiltinValue, NormalizedBuiltinCall,
};
use elephc_ir::{Effects, Op};

builtin! {
    contract: "__elephc_pdo_called_class_status",
    semantics: internal_eir_semantics(lower, Effects::PURE, BuiltinResultOwnership::NonHeap),
}

/// Lowers the late-static PDO classifier to the dedicated AOT metadata EIR primitive.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, crate::semantics::BuiltinLoweringError> {
    Ok(ctx.emit_value(
        Op::DynamicPdoCalledClassStatus,
        vec![call.operand(0)?],
        None,
        call.result_type.clone(),
        Op::DynamicPdoCalledClassStatus.default_effects(),
        Some(call.span),
    ))
}
