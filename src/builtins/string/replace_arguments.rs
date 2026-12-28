//! Purpose:
//! Shares the EIR lowering of `str_replace()` and `str_ireplace()`: arguments that may hold an
//! object are converted by a helper, plain ones go straight to the runtime.
//!
//! Called from:
//! - `crate::builtins::string::{str_replace, str_ireplace}`.
//!
//! Key details:
//! - The helper converts the arguments in parameter order, so `__toString()` side effects and
//!   PHP's `TypeError` for other objects come in PHP's order.
//! - An array argument keeps its previous string conversion: array forms are not supported.

use crate::builtins::argument_helpers::{self, BuiltinHelper};
use crate::builtins::semantics::{
    BuiltinLoweringContext, BuiltinLoweringError, BuiltinSemanticInput, LoweredBuiltinValue,
    NormalizedBuiltinCall,
};
use crate::ir::{Effects, RuntimeCallTarget, RuntimeFnId, ValueId};
use crate::types::PhpType;

/// Returns the replacement's effects: pure on scalars, those of a conversion otherwise.
pub(super) fn effects(input: &BuiltinSemanticInput<'_>) -> Effects {
    argument_helpers::effects(input, RuntimeFnId::StrReplace, argument_helpers::is_plain_scalar)
}

/// Selects the converting helper when an argument is an object or a runtime-typed value.
pub(super) fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let (target, helper) = if call.name == "str_replace" {
        (RuntimeFnId::StrReplace, BuiltinHelper::StrReplace)
    } else {
        (RuntimeFnId::StrIreplace, BuiltinHelper::StrIreplace)
    };
    let strict = crate::source::current_strict_types();
    let runtime = RuntimeCallTarget::Function(target);
    let is_string = |ctx: &dyn BuiltinLoweringContext, operand: &ValueId|
        ctx.value_php_type(*operand).codegen_repr() == PhpType::Str;
    if call.operands.iter().all(|operand| is_string(ctx, operand)) {
        return Ok(ctx.emit_runtime_call(runtime, call.operands.to_vec(), call.result_type.clone(),
            target.effects(), Some(call.span)));
    }
    // Weak mode converts the other scalars silently; whatever else needs its run-time type.
    let silent = !strict && call.operands.iter()
        .all(|operand| argument_helpers::is_plain_scalar(&ctx.value_php_type(*operand)));
    if silent || !argument_helpers::available(ctx, helper) {
        let mut owned = Vec::new();
        let operands = call.operands.iter()
            .map(|operand| argument_helpers::plain_string(ctx, *operand, &mut owned, call.span)).collect();
        return Ok(ctx.emit_runtime_call_owning(runtime, operands, &owned, call.result_type.clone(),
            target.effects(), Some(call.span)));
    }
    let strict = argument_helpers::const_bool(ctx, strict, call.span);
    Ok(argument_helpers::call(ctx, helper, call.operands, &[strict], PhpType::Str, call.span))
}
