//! Purpose:
//! Home of the PHP `number_format` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Accepts a required `num` float and optional `decimals`, `decimal_separator`,
//!   and `thousands_separator` params with PHP-compatible defaults.
//! - PHP's separators are `?string`: `null` selects the default one, also at run time.

use crate::builtins::argument_helpers::{self, BuiltinHelper};
use crate::builtins::semantics::{
    BuiltinLoweringContext, BuiltinLoweringError, BuiltinSemanticInput, LoweredBuiltinValue,
    NormalizedBuiltinCall,
};
use crate::ir::{Effects, RuntimeCallTarget, RuntimeFnId};
use crate::types::PhpType;

builtin! {
    contract: "number_format",
    semantics: crate::builtins::semantics::with_argument_lowering(
        argument_helpers::converting_semantics(RuntimeFnId::NumberFormat, lower, effects),
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveNullable,
    ),
}

/// Returns `number_format()`'s effects: pure on scalars, those of a conversion otherwise.
fn effects(input: &BuiltinSemanticInput<'_>) -> Effects {
    argument_helpers::effects(input, RuntimeFnId::NumberFormat, argument_helpers::is_plain_scalar)
}

/// Resolves separators that are not strings, then calls the runtime formatter.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let mut operands = call.operands.to_vec();
    let mut owned = Vec::new();
    for (index, default) in [(2, "."), (3, ",")] {
        let Some(&separator) = operands.get(index) else { continue; };
        let ty = ctx.value_php_type(separator).codegen_repr();
        if ty == PhpType::Str {
            continue;
        }
        let default = argument_helpers::const_str(ctx, default, call.span);
        if matches!(ty, PhpType::Void | PhpType::Never) {
            operands[index] = default;
            continue;
        }
        if !argument_helpers::available(ctx, BuiltinHelper::Separator) {
            operands[index] = argument_helpers::plain_string(ctx, separator, &mut owned, call.span);
            continue;
        }
        let name = if index == 2 { "decimal_separator" } else { "thousands_separator" };
        let position = argument_helpers::const_int(ctx, index as i64 + 1, call.span);
        let name = argument_helpers::const_str(ctx, name, call.span);
        let strict = argument_helpers::const_bool(ctx, crate::source::current_strict_types(), call.span);
        let text = argument_helpers::call(ctx, BuiltinHelper::Separator, &[separator],
            &[default, position, name, strict], PhpType::Str, call.span);
        owned.push(text.value);
        operands[index] = text.value;
    }
    Ok(ctx.emit_runtime_call_owning(RuntimeCallTarget::Function(RuntimeFnId::NumberFormat), operands,
        &owned, call.result_type.clone(), RuntimeFnId::NumberFormat.effects(), Some(call.span)))
}
