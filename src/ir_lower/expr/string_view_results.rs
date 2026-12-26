//! Purpose:
//! Separates builtin string results that point into an operand from the operand's lifetime.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls` right after a registry builtin call is emitted.
//!
//! Key details:
//! - `trim`, `substr`, `basename` and the other targets of
//!   `RuntimeFnId::string_result_may_view_operand` answer with a pointer into their subject. An
//!   owned subject can neither be freed while the view is read nor be found through it later.
//! - The view is copied before ordinary argument cleanup retires the operands. Deferring that
//!   release to the view's consumer is not an option: a second view, an inlined call or a store
//!   hides which block the bytes belong to.
//! - Views of storage that outlives the call (locals, properties, literals) are not copied.

use super::*;
use crate::builtins::registry::BuiltinDef;
use crate::builtins::semantics::BuiltinLowering;
use crate::ir::RuntimeCallTarget;

/// Makes a builtin result independent of the owned operands it may point into.
///
/// Returns the value later consumers must use, and whether it is known not to alias any operand,
/// in which case the caller releases every owned operand right after the call. Results of other
/// builtins, and views whose operands all belong to someone else, pass through unchanged.
pub(super) fn detach_from_owned_operands(
    ctx: &mut LoweringContext<'_, '_>,
    def: &BuiltinDef,
    result: LoweredValue,
    operands: &[ValueId],
    span: Span,
) -> (LoweredValue, bool) {
    let returns_view = match def.spec.semantics.lowering {
        BuiltinLowering::Runtime(
            RuntimeCallTarget::Function(target)
            | RuntimeCallTarget::ProfiledFunction { target, .. },
        ) => target.string_result_may_view_operand(),
        _ => false,
    };
    if !returns_view {
        return (result, false);
    }
    if ctx.builder.value_php_type(result.value).codegen_repr() != PhpType::Str {
        // `pathinfo()` persists every component it stores in an array or a boxed result.
        return (result, true);
    }
    if !operands.iter().any(|operand| operand_is_retired_after_call(ctx, *operand)) {
        return (result, false);
    }
    let detached = ctx.emit_owned_value(
        Op::StrPersist,
        vec![result.value],
        None,
        PhpType::Str,
        Op::StrPersist.default_effects(),
        Some(span),
    );
    (detached, true)
}

/// Returns whether a string operand is storage this call has to release.
///
/// Concat scratch, byte offsets and views returned by another builtin are excluded: their
/// ordinary release does nothing, so copying the result would not free anything.
fn operand_is_retired_after_call(ctx: &LoweringContext<'_, '_>, operand: ValueId) -> bool {
    if ctx.builder.value_php_type(operand).codegen_repr() != PhpType::Str {
        return false;
    }
    if value_is_call_argument_evaluation_pin(ctx, operand)
        || ctx.borrowed_string_call_operands.contains(&operand)
    {
        return true;
    }
    let releases_nothing = ctx
        .builder
        .value_defining_instruction(operand)
        .is_some_and(crate::ir::Instruction::string_release_is_noop);
    let value = LoweredValue { value: operand, ir_type: ctx.builder.value_type(operand) };
    !releases_nothing
        && (ctx.value_is_owning_temporary(value)
            // `char*` extern returns are copied into an owned string.
            || ctx.builder.value_defining_op(operand) == Some(Op::ExternCall))
}
