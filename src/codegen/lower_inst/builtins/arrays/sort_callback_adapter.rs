//! Purpose:
//! Emits the adapter between a user sort comparator's answer and the integer the sort runtime
//! reads, for comparators that can answer a boolean.
//!
//! Called from:
//! - The `usort()`, `uasort()` and `uksort()` lowering in the sibling `sort_dispatch` module.
//!
//! Key details:
//! - `false` is reported through `_rt_usort_bool_false`, so the sort asks again with the
//!   operands swapped, as PHP does; `$a > $b` answers it for "less" and for "equal".
//! - A boolean answer raises PHP's deprecation unless the sort already did, and never on the
//!   swapped call. As in PHP, a sort run inside the comparator resets that memory.
//! - The adapter passes every argument register through to the comparator untouched.

use super::super::super::runtime_class_messages::emit_static_diagnostic;
use super::sort_dispatch::emit_owned_mixed_result_cast_to_int;
use super::*;

/// Runtime value tag of a boxed boolean.
const BOOL_TAG: i64 = 3;

/// Emits an adapter around `inner_label`, which returns a `bool` when `boxed` is false and an
/// owned `mixed` cell otherwise, and returns the adapter's label.
pub(super) fn emit_sort_callback_adapter(
    ctx: &mut FunctionContext<'_>,
    inner_label: &str,
    name: &str,
    boxed: bool,
) -> String {
    let wrapper_label = ctx.next_label("sort_callback_answer");
    let done_label = ctx.next_label("sort_callback_after_answer");
    let boolean_label = ctx.next_label("sort_callback_answer_boolean");
    let report_label = ctx.next_label("sort_callback_answer_reported");
    let return_label = ctx.next_label("sort_callback_answer_return");
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&wrapper_label);
    abi::emit_frame_prologue(ctx.emitter, 48);
    // -- note now whether this is the swapped call: nested sorts run inside the comparator --
    let scratch = abi::temp_int_reg(ctx.emitter.target);
    abi::emit_load_symbol_to_reg(ctx.emitter, scratch, "_rt_usort_swapped_call", 0);
    abi::store_at_offset(ctx.emitter, scratch, 32);
    abi::emit_store_zero_to_symbol(ctx.emitter, "_rt_usort_swapped_call", 0);
    abi::emit_call_label(ctx.emitter, inner_label);
    let result = abi::int_result_reg(ctx.emitter);
    if boxed {
        // -- an integer-like answer is cast, a boxed boolean is unwrapped --
        let integer_label = ctx.next_label("sort_callback_answer_integer");
        abi::store_at_offset(ctx.emitter, result, 8);
        abi::emit_load_from_address(ctx.emitter, scratch, result, 0);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {scratch}, #{BOOL_TAG}"));    // did the comparator answer a boolean?
                ctx.emitter.instruction(&format!("b.ne {integer_label}"));      // cast any other answer to int
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {scratch}, {BOOL_TAG}")); // did the comparator answer a boolean?
                ctx.emitter.instruction(&format!("jne {integer_label}"));       // cast any other answer to int
            }
        }
        abi::emit_load_from_address(ctx.emitter, scratch, result, 8);
        abi::store_at_offset(ctx.emitter, scratch, 16);
        abi::load_at_offset(ctx.emitter, result, 8);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        abi::emit_jump(ctx.emitter, &boolean_label);
        ctx.emitter.label(&integer_label);
        abi::load_at_offset(ctx.emitter, result, 8);
        emit_owned_mixed_result_cast_to_int(ctx);
        abi::emit_jump(ctx.emitter, &return_label);
    } else {
        abi::store_at_offset(ctx.emitter, result, 16);
    }
    ctx.emitter.label(&boolean_label);
    // PHP reports the deprecation on the first call of a comparison only.
    abi::load_at_offset(ctx.emitter, result, 32);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &report_label);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, "_rt_usort_bool_warned", 0);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &report_label);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, "_rt_usort_bool_warned", 0);
    // -- PHP locates the deprecation at the sort call, not inside the comparator --
    let line = ctx.current_source_location().map(|(_, line)| line);
    if let Some(line) = line {
        abi::emit_load_symbol_to_reg(ctx.emitter, result, "_php_diagnostic_line", 0);
        abi::store_at_offset(ctx.emitter, result, 24);
        abi::emit_load_int_immediate(ctx.emitter, result, i64::from(line));
        abi::emit_store_reg_to_symbol(ctx.emitter, result, "_php_diagnostic_line", 0);
    }
    emit_static_diagnostic(
        ctx,
        &format!(
            "Deprecated: {name}(): Returning bool from comparison function is deprecated, \
             return an integer less than, equal to, or greater than zero\n"
        ),
        true,
    );
    if line.is_some() {
        abi::load_at_offset(ctx.emitter, result, 24);
        abi::emit_store_reg_to_symbol(ctx.emitter, result, "_php_diagnostic_line", 0);
    }
    ctx.emitter.label(&report_label);
    abi::load_at_offset(ctx.emitter, result, 16);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &return_label);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, "_rt_usort_bool_false", 0);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    ctx.emitter.label(&return_label);
    abi::emit_frame_restore(ctx.emitter, 48);
    abi::emit_return(ctx.emitter);
    ctx.emitter.label(&done_label);
    wrapper_label
}
