//! Purpose:
//! Places PHP's null check before array operations that do not go through one builtin call.
//!
//! Called from:
//! - `numeric_binary` (array `+`), `array_builtin_args` (inline `array_push()`),
//!   `indexed_array_literals` (`...$array`), `descriptor_invoke` (`call_user_func_array()`) and the
//!   internal-array-pointer builtins.
//!
//! Key details:
//! - A value typed `array<T>` can hold null at run time; see `codegen::lower_inst::null_containers`.
//! - The check is one instruction, not a branch, so loops keep their block structure. The backend
//!   drops it when it proves the operand live.
//! - Temporaries the abandoned operation would have released are listed on the instruction, and
//!   released only on the throwing path. The ordinary path pays nothing for them.

use super::*;

/// Throws `message` as a `TypeError` when the typed array or hash `array` holds null.
///
/// `in_flight` are the other operands of the operation: the owned temporaries among them are
/// released before the throw. Values that are not typed containers are left to their own checks.
pub(super) fn require_array(
    ctx: &mut LoweringContext<'_, '_>,
    array: LoweredValue,
    in_flight: &[LoweredValue],
    message: &str,
    span: Span,
) {
    emit_check(ctx, array, in_flight, message, false, span);
}

/// Throws PHP's `Error` when the source of a `...$array` literal item holds null.
///
/// PHP throws before it evaluates the next item. `in_flight` is the literal built so far.
pub(super) fn require_unpackable(
    ctx: &mut LoweringContext<'_, '_>,
    source: LoweredValue,
    in_flight: &[LoweredValue],
    span: Span,
) {
    let message = "Only arrays and Traversables can be unpacked, null given";
    emit_check(ctx, source, in_flight, message, true, span);
}

/// Emits the check unless `array` is known not to be a null container.
fn emit_check(
    ctx: &mut LoweringContext<'_, '_>,
    array: LoweredValue,
    in_flight: &[LoweredValue],
    message: &str,
    unpacking: bool,
    span: Span,
) {
    if !may_hold_null(ctx, array) {
        return;
    }
    let mut operands = vec![array.value];
    for value in in_flight {
        if !operands.contains(&value.value) && is_in_flight_owner(ctx, value.value) {
            operands.push(value.value);
        }
    }
    let message = ctx.intern_string(message);
    ctx.emit_void(
        Op::RuntimeCall,
        operands,
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::RequireArray { message, unpacking })),
        crate::ir::Effects::MAY_THROW | crate::ir::Effects::REFCOUNT_OP,
        Some(span),
    );
}

/// Returns whether `value` is a typed container that was not just allocated here.
fn may_hold_null(ctx: &LoweringContext<'_, '_>, value: LoweredValue) -> bool {
    matches!(
        ctx.builder.value_php_type(value.value).codegen_repr(),
        PhpType::Array(_) | PhpType::AssocArray { .. }
    ) && !matches!(
        ctx.builder.value_defining_op(value.value),
        Some(
            Op::ArrayNew | Op::HashNew | Op::ArrayUnion | Op::HashUnion | Op::ArrayHashUnion
                | Op::HashArrayUnion
        )
    )
}
