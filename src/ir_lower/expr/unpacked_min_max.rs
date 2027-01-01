//! Purpose:
//! Lowers the `min()` / `max()` calls whose argument shape is only known at run time: a lone
//! argument that may not be an array, and an unpacked list of any length.
//!
//! Called from:
//! - `crate::ir_lower::expr::array_builtin_args` for the lone argument.
//! - `crate::ir_lower::expr::variadic_builtin_spread` for unpacked lists.
//!
//! Key details:
//! - The run-time work is done by the helpers of `crate::ir_lower::builtin_helpers`. An unpacked
//!   list holding one value is the lone-argument form, as in PHP.
//! - PHP's arity and unknown-name errors come from the shared run-time argument binder.

use super::*;
use crate::builtins::argument_helpers::BuiltinHelper;
use crate::ir::Immediate;

/// Calls a helper that returns an owned value.
fn call_helper(
    ctx: &mut LoweringContext<'_, '_>, helper: BuiltinHelper, operands: Vec<crate::ir::ValueId>,
    result: PhpType, span: Span,
) -> LoweredValue {
    let callee = ctx.intern_function_name(&helper.symbol());
    ctx.emit_owned_value(Op::Call, operands, Some(Immediate::Data(callee)), result,
        Op::Call.default_effects(), Some(span))
}

/// Returns the values of a lone runtime-typed argument, or throws PHP's `TypeError`.
///
/// The caller has rooted `source` already; a temporary it owns is released here.
pub(super) fn lower_lone_argument(
    ctx: &mut LoweringContext<'_, '_>, name: &str, source: LoweredValue, span: Span,
) -> LoweredValue {
    let data = ctx.intern_string(name);
    let function = ctx.emit_value(Op::ConstStr, Vec::new(), Some(Immediate::Data(data)), PhpType::Str,
        Op::ConstStr.default_effects(), Some(span));
    let values = call_helper(ctx, BuiltinHelper::SoleArrayValues, vec![source.value, function.value],
        PhpType::Array(Box::new(PhpType::Mixed)), span);
    release_coerced_source_if_owned(ctx, source, Some(span));
    values
}

/// Binds an unpacked argument list, then selects its smallest or largest value.
pub(super) fn lower_spread(
    ctx: &mut LoweringContext<'_, '_>, name: &str, sig: &FunctionSig, args: &[Expr], expr: &Expr,
) -> Option<LoweredValue> {
    let helper = if name == "max" { BuiltinHelper::MaxOfList } else { BuiltinHelper::MinOfList };
    begin_call_argument_evaluation(ctx);
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    let operands = dynamic_spreads::lower_variadic_builtin_args(ctx, sig, args, name);
    ctx.call_site_span = previous_call_site;
    let Some(mut operands) = operands else {
        finish_call_argument_evaluation(ctx, &mut []);
        return None;
    };
    let intermediates = finish_call_argument_evaluation(ctx, &mut operands);
    let pins = pin_in_flight_owners(ctx, &operands, expr.span);
    let result = call_helper(ctx, helper, operands.clone(), PhpType::Mixed, expr.span);
    unpin_in_flight_owners(ctx, pins, expr.span);
    for operand in operands {
        let operand = lowered_value_from_id(ctx, operand);
        release_binary_operand_temporary(ctx, operand, expr.span);
    }
    retire_call_argument_intermediates(ctx, &intermediates);
    Some(result)
}
