//! Purpose:
//! Adapts a user comparator to the integer order the `usort()`, `uasort()` and `uksort()`
//! runtimes expect, including PHP's rule for comparators that return `bool`.
//!
//! Called from:
//! - `super::sort_dispatch` for every statically bound or descriptor-backed comparator.
//!
//! Key details:
//! - PHP deprecates a `bool` comparator once per sort call. A `false` answer cannot tell "less"
//!   from "equal", so PHP asks again with the operands swapped and negates that answer.
//! - The adapter owns that retry: it saves the compared pair and the capture environment in its
//!   own frame, so no register has to survive the comparator on any target. The runtimes keep
//!   calling one comparator per comparison and stay unaware of the rule.
//! - A comparator typed `int` needs no adapter. A `bool` one always takes the rule, and a boxed
//!   result takes it when its runtime tag is `bool`.
//! - The operands are borrowed for the whole comparison, so passing them twice is safe. A boxed
//!   result is released before the diagnostic, whose user handler may throw.

use super::*;
use crate::codegen_support::runtime_value_tag;

/// Runtime word recording whether the running sort already raised the deprecation.
pub(crate) const BOOL_COMPARATOR_REPORTED: &str = "_user_sort_bool_reported";

/// Frame of the adapter: up to five argument words, the result word, and the frame footer.
const FRAME: usize = 64;
/// Frame offset of the comparator's result.
const RESULT: usize = 48;

/// Starts one sort call: the next `bool` answer raises the deprecation again.
///
/// PHP clears the flag in every `usort()`-family call and never restores it, so a nested sort
/// lets the outer one report twice.
pub(super) fn emit_reset_bool_comparator_report(ctx: &mut FunctionContext<'_>) {
    abi::emit_store_zero_to_symbol(ctx.emitter, BOOL_COMPARATOR_REPORTED, 0);
}

/// Returns a comparator label whose result is an integer order.
///
/// `name` is the PHP function named by the deprecation, `visible_arg_types` the compared pair's
/// representation, which decides how many argument words the adapter forwards.
pub(super) fn comparator_label_returning_order(
    ctx: &mut FunctionContext<'_>,
    label: &str,
    return_ty: &PhpType,
    name: &str,
    visible_arg_types: &[PhpType],
) -> Result<String> {
    match return_ty.codegen_repr() {
        PhpType::Int => Ok(label.to_string()),
        PhpType::Bool => {
            Ok(emit_order_adapter(ctx, label, name, visible_arg_types, false))
        }
        PhpType::Mixed | PhpType::Union(_) => {
            Ok(emit_order_adapter(ctx, label, name, visible_arg_types, true))
        }
        other => Err(CodegenIrError::unsupported(format!(
            "user sort callback return PHP type {:?}",
            other
        ))),
    }
}

/// Emits the adapter around `inner`, whose result is a raw bool or, when `boxed`, a Mixed cell.
fn emit_order_adapter(
    ctx: &mut FunctionContext<'_>,
    inner: &str,
    name: &str,
    visible_arg_types: &[PhpType],
    boxed: bool,
) -> String {
    let adapter = ctx.next_label("user_sort_order_adapter");
    let is_bool = ctx.next_label("user_sort_order_is_bool");
    let reported = ctx.next_label("user_sort_order_reported");
    let finish = ctx.next_label("user_sort_order_finish");
    let after = ctx.next_label("user_sort_order_after");
    let words = callback_arg_abi_slots(visible_arg_types) / 2;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_jump(ctx.emitter, &after);
    ctx.emitter.label(&adapter);
    abi::emit_frame_prologue(ctx.emitter, FRAME);
    for index in 0..=2 * words {
        let register = abi::int_arg_reg_name(ctx.emitter.target, index);
        abi::store_at_offset(ctx.emitter, register, argument_slot(index));
    }
    abi::emit_call_label(ctx.emitter, inner);
    if boxed {
        abi::store_at_offset(ctx.emitter, result, RESULT);
        emit_result_tag(ctx);
        let bool_tag = runtime_value_tag(&PhpType::Bool);
        ctx.emitter.instruction(&format!("cmp {result}, {}{bool_tag}", immediate_prefix(ctx))); // did the comparator answer with a bool?
        abi::emit_branch_if_equal_wide(ctx.emitter, &is_bool);
        emit_boxed_result_to_int(ctx);
        abi::emit_jump(ctx.emitter, &finish);
        ctx.emitter.label(&is_bool);
        emit_boxed_result_to_int(ctx);
    }
    abi::store_at_offset(ctx.emitter, result, RESULT);

    // -- report the first bool answer of this sort call --
    abi::emit_load_symbol_to_reg(ctx.emitter, result, BOOL_COMPARATOR_REPORTED, 0);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &reported);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, BOOL_COMPARATOR_REPORTED, 0);
    crate::codegen::lower_inst::runtime_class_messages::emit_static_diagnostic(
        ctx,
        &format!(
            "Deprecated: {name}(): Returning bool from comparison function is deprecated, \
             return an integer less than, equal to, or greater than zero\n"
        ),
        true,
    );
    // An error handler that sorts clears the word; this sort has still reported.
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, BOOL_COMPARATOR_REPORTED, 0);
    ctx.emitter.label(&reported);
    abi::load_at_offset(ctx.emitter, result, RESULT);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &finish);

    // -- false: compare the swapped pair and negate the sign of its answer --
    for index in 0..=2 * words {
        let source = if index == 2 * words { index } else { (index + words) % (2 * words) };
        let register = abi::int_arg_reg_name(ctx.emitter.target, index);
        abi::load_at_offset(ctx.emitter, register, argument_slot(source));
    }
    abi::emit_call_label(ctx.emitter, inner);
    if boxed {
        abi::store_at_offset(ctx.emitter, result, RESULT);
        emit_boxed_result_to_int(ctx);
    }
    emit_negated_sign(ctx);
    ctx.emitter.label(&finish);
    abi::emit_frame_restore(ctx.emitter, FRAME);
    abi::emit_return(ctx.emitter);
    ctx.emitter.label(&after);
    adapter
}

/// Returns the frame offset of one saved argument word.
fn argument_slot(index: usize) -> usize {
    8 * (index + 1)
}

/// Returns the target's spelling of an immediate operand's prefix.
fn immediate_prefix(ctx: &FunctionContext<'_>) -> &'static str {
    match ctx.emitter.target.arch {
        Arch::AArch64 => "#",
        Arch::X86_64 => "",
    }
}

/// Replaces the Mixed cell in the result register by its runtime tag; the cell stays saved.
fn emit_result_tag(ctx: &mut FunctionContext<'_>) {
    // `__rt_mixed_unbox` takes the cell in the result register and answers the tag there.
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
}

/// Casts the saved Mixed result to an integer and releases the cell.
fn emit_boxed_result_to_int(ctx: &mut FunctionContext<'_>) {
    let result = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, result, RESULT);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
    abi::emit_push_reg(ctx.emitter, result);
    abi::load_at_offset(ctx.emitter, result, RESULT);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, result);
}

/// Turns the integer result into `-1`, `0` or `1` with the opposite sign.
///
/// Negating the raw value instead would overflow for `PHP_INT_MIN`.
fn emit_negated_sign(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // inspect the swapped comparison's sign
            ctx.emitter.instruction("cset x0, lt");                             // a negative swapped answer means the left operand is greater
            ctx.emitter.instruction("cinv x0, x0, gt");                         // a positive swapped answer means the left operand is smaller
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xor ecx, ecx");                            // clear the first sign flag's full register
            ctx.emitter.instruction("xor edx, edx");                            // clear the second sign flag's full register
            ctx.emitter.instruction("test rax, rax");                           // inspect the swapped comparison's sign
            ctx.emitter.instruction("sets cl");                                 // a negative swapped answer means the left operand is greater
            ctx.emitter.instruction("setg dl");                                 // a positive swapped answer means the left operand is smaller
            ctx.emitter.instruction("sub rcx, rdx");                            // combine both flags into -1, 0 or 1
            ctx.emitter.instruction("mov rax, rcx");                            // return the negated sign as the comparison's order
        }
    }
}
