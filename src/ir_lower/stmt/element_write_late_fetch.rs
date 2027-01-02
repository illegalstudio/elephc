//! Purpose:
//! Lowers a local element write (`$a[k] = v`) whose receiver is fetched AFTER its operands.
//!
//! Called from:
//! - `crate::ir_lower::stmt::array_write_core::lower_array_assign_selected()`, when
//!   `element_write_order::element_write_operands_may_write_receiver()` holds.
//!
//! Key details:
//! - The key and the value are lowered in PHP's order and every heap operand is rooted in an
//!   unwind-visible slot as soon as it is lowered: a later operand may free the array an earlier
//!   one borrows from (`$m[$m["k"]] = ($m = [...])`), or throw while an earlier one holds an
//!   owned temporary. The slots are retired, in reverse, after the write.
//! - The receiver is then loaded for writing and the writer is chosen from the type the local
//!   holds NOW: a string rewrites a string offset, null autovivifies an empty array, the other
//!   scalars raise the catchable `Cannot use a scalar value as an array`, a boxed cell uses the
//!   boxed setter, and a typed container takes the ordinary typed writer.

use super::array_write_core::{finish_array_local_set, lower_boxed_array_set_values};
use super::array_write_storage::load_array_local_for_write;
use super::*;

/// Lowers `$array[index] = value` fetching `$array` after `index` and `value` have run.
pub(super) fn lower_array_assign_late_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) {
    let (index_value, value_value, slots) = lower_pinned_write_key_and_value(ctx, index, value, span);
    let mut array_value = load_array_local_for_write(ctx, array, span);
    match ctx.builder.value_php_type(array_value.value).codegen_repr() {
        PhpType::Str => {
            super::nested_scalar_writes::lower_string_write_to_local(
                ctx, array, array_value, index_value, value_value, span,
            );
        }
        PhpType::Int | PhpType::Float | PhpType::Resource(_) => {
            crate::ir_lower::stmt::control_exit::lower_throw_access_error(
                ctx, "Cannot use a scalar value as an array", span,
            );
        }
        PhpType::Void => {
            let empty = lower_expr(ctx, &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span));
            let empty_ty = ctx.builder.value_php_type(empty.value);
            ctx.store_local(array, empty, empty_ty, Some(span));
            array_value = load_array_local_for_write(ctx, array, span);
            finish_array_local_set(
                ctx, array, array_value, index, value, index_value, value_value, Vec::new(), span,
                key_already_diagnosed, None, true,
            );
        }
        _ if array_set_op(array_value.ir_type) == Op::RuntimeCall => {
            lower_boxed_array_set_values(
                ctx, array_value, index_value, value_value, span, key_already_diagnosed,
            );
        }
        _ => {
            finish_array_local_set(
                ctx, array, array_value, index, value, index_value, value_value, Vec::new(), span,
                key_already_diagnosed, None, true,
            );
        }
    }
    // The write may have ended the block with a throw (a coerced key, a boxed writer guard):
    // the published slots then stay for the unwinder, and a retire after a terminator is invalid.
    if !ctx.builder.insertion_block_is_terminated() {
        for slot in slots.into_iter().rev() {
            crate::ir_lower::expr::retire_owned_call_operand(ctx, slot, span);
        }
    }
}

/// Lowers the key and the value of an element write in PHP's order, rooting each heap operand
/// in an unwind-visible slot as soon as it is lowered.
///
/// A bare variable key is read after the value, like `lower_write_key_and_value`. The caller
/// retires the returned slots after the write.
fn lower_pinned_write_key_and_value(
    ctx: &mut LoweringContext<'_, '_>,
    index: &Expr,
    value: &Expr,
    span: Span,
) -> (LoweredValue, LoweredValue, Vec<LocalSlotId>) {
    let mut slots = Vec::new();
    let mut pin = |ctx: &mut LoweringContext<'_, '_>, lowered: LoweredValue| {
        let (pinned, slot) = crate::ir_lower::expr::root_call_operand(ctx, lowered, span);
        slots.extend(slot);
        pinned
    };
    if matches!(index.kind, ExprKind::Variable(_)) {
        let value_value = lower_stored_element(ctx, value);
        let value_value = pin(ctx, value_value);
        let index_value = lower_expr(ctx, index);
        (pin(ctx, index_value), value_value, slots)
    } else {
        let index_value = lower_expr(ctx, index);
        let index_value = pin(ctx, index_value);
        let value_value = lower_stored_element(ctx, value);
        (index_value, pin(ctx, value_value), slots)
    }
}
