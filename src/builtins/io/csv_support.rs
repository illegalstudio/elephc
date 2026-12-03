//! Purpose:
//! Shared semantic descriptor and EIR lowering hook for the CSV builtins `str_getcsv()`,
//! `fgetcsv()`, and `fputcsv()`.
//!
//! Called from:
//! - `crate::builtins::io::fgetcsv`, `crate::builtins::io::fputcsv`, and
//!   `crate::builtins::string::str_getcsv` home files.
//!
//! Key details:
//! - PHP 8.4+ raises `E_DEPRECATED` ("the $escape parameter must be provided as its default
//!   value will change") whenever `$escape` is omitted. The hook raises it at the call's
//!   source line before the runtime call; a named or positional `$escape` suppresses it.
//! - Everything else is the ordinary typed runtime call of the builtin's `RuntimeFnId`.
//! - php-src validates the separator and enclosure before raising the deprecation; here the
//!   deprecation comes first because validation happens inside the runtime helper.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinLowerFn, BuiltinLowering, BuiltinLoweringContext,
    BuiltinLoweringError, BuiltinSemantics, BuiltinTargetStrategy, LoweredBuiltinValue,
    NormalizedBuiltinCall,
};
use crate::ir::{CoreBuiltinOp, Immediate, Op, RuntimeCallTarget, RuntimeFnId};
use crate::types::PhpType;

/// Builds a CSV builtin descriptor: the runtime target's contract with an EIR hook that can
/// raise the `$escape` deprecation before the runtime call.
pub(crate) const fn csv_semantics(target: RuntimeFnId, lower: BuiltinLowerFn) -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(target);
    semantics.target_strategy = BuiltinTargetStrategy::EirGraph;
    semantics.lowering = BuiltinLowering::Eir(lower);
    semantics
}

/// Lowers one CSV builtin call: raises the `$escape` deprecation when the operand at
/// `escape_index` is absent, then emits the typed runtime call with the original operands.
pub(crate) fn lower_csv_call(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    target: RuntimeFnId,
    escape_index: usize,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    if call.operands.len() <= escape_index {
        emit_escape_deprecation(ctx, call)?;
    }
    Ok(ctx.emit_runtime_call(
        RuntimeCallTarget::Function(target),
        call.operands.to_vec(),
        call.result_type.clone(),
        target.effects(),
        Some(call.span),
    ))
}

/// Raises php-src's `<name>(): the $escape parameter must be provided ...` deprecation
/// through the shared engine-diagnostic path (error handlers and reporting apply).
fn emit_escape_deprecation(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<(), BuiltinLoweringError> {
    let message = format!(
        "{}(): the $escape parameter must be provided as its default value will change",
        call.name
    );
    let data = ctx.intern_string(&message);
    let message = ctx.emit_value(
        Op::ConstStr,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Str,
        Op::ConstStr.default_effects(),
        Some(call.span),
    );
    let operands = [message.value];
    let deprecation = NormalizedBuiltinCall {
        name: "__elephc_builtin_deprecated",
        operands: &operands,
        result_type: &PhpType::Bool,
        span: call.span,
    };
    crate::builtins::system::core_support::lower_core_builtin(
        ctx,
        &deprecation,
        CoreBuiltinOp::BuiltinDeprecated,
    )?;
    Ok(())
}
