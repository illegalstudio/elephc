//! Purpose:
//! Declares the internal callable-normalization builtin used by native callback bridges.
//! It converts every PHP callable form into an owned runtime callable descriptor.
//!
//! Called from:
//! - The generated PDO prelude before SQLite stores a callback descriptor pointer.
//!
//! Key details:
//! - The returned `Callable` owns or retains its descriptor until ordinary PHP cleanup releases it.
//! - `internal: true` keeps this compiler primitive out of PHP-visible builtin catalogs.

use crate::spec::BuiltinCheckCtx;
use crate::semantics::{
    internal_eir_semantics, BuiltinLoweringContext, BuiltinResultOwnership,
    LoweredBuiltinValue, NormalizedBuiltinCall,
};
use elephc_core::errors::CompileError;
use elephc_ir::{Effects, Op};
use elephc_core::value_model::PhpType;

builtin! {
    contract: "__elephc_normalize_callable",
    check: check,
    semantics: internal_eir_semantics(
        lower,
        Effects::READS_HEAP.union(Effects::ALLOC_HEAP).union(Effects::REFCOUNT_OP),
        BuiltinResultOwnership::Fresh,
    ),
}

/// Infers the source expression and exposes the owned callable result type.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    Ok(PhpType::Callable)
}

/// Lowers callable normalization to the dedicated owned-descriptor EIR primitive.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, crate::semantics::BuiltinLoweringError> {
    Ok(ctx.emit_value(
        Op::NormalizeCallable,
        vec![call.operand(0)?],
        None,
        call.result_type.clone(),
        Op::NormalizeCallable.default_effects(),
        Some(call.span),
    ))
}
