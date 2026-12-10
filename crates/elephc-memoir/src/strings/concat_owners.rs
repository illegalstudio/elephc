//! Purpose:
//! Retires a transient scratch-or-heap string after its bytes have been copied into the next result.
//!
//! Called from:
//! - Compiler diagnostic and error-message builders that concatenate three or more fragments.
//!
//! Key details:
//! - The incoming string pair must be an unaliased transient producer result, such as a concat
//!   or integer rendering, never an independently owned PHP string.
//! - Scratch-backed results are ignored by `__rt_heap_free`; heap-backed concat temporaries are
//!   retired after the replacement pair is protected on the native temporary stack.

use crate::Emitter;

/// Replaces the current transient string result and retires its previous storage.
///
/// `concatenate` emits the next `__rt_concat` call. Until it returns, the previous pointer and
/// length are available in temporary stack slots 0 and 8. Any additional operand must be borrowed
/// or static. Use [`emit_append_temporary_fragment`] when the callback would create another
/// transient owner.
pub fn emit_replace_temporary_result<E: Emitter>(
    emitter: &mut E,
    concatenate: impl FnOnce(&mut E),
) {
    let (pointer, length) = emitter.string_result_regs();
    emitter.emit_push_reg_pair(pointer, length);
    concatenate(emitter);
    emitter.emit_push_reg_pair(pointer, length);
    let previous = emitter.int_result_reg();
    emitter.emit_load_temporary_stack_slot(previous, 16);
    emitter.emit_call_label("__rt_heap_free");
    emitter.emit_pop_reg_pair(pointer, length);
    emitter.emit_release_temporary_stack(16);
}

/// Appends a newly produced transient fragment and retires both consumed inputs.
///
/// The current string result and the result of `produce_fragment` must both be unaliased
/// transient strings. The helper protects the concatenated replacement before releasing either
/// input, so scratch pointers are ignored and heap-backed formatter results are reclaimed.
pub fn emit_append_temporary_fragment<E: Emitter>(
    emitter: &mut E,
    right_pointer: &str,
    right_length: &str,
    produce_fragment: impl FnOnce(&mut E),
) {
    let (pointer, length) = emitter.string_result_regs();
    emitter.emit_push_reg_pair(pointer, length);
    produce_fragment(emitter);
    emitter.emit_push_reg_pair(pointer, length);
    emitter.emit_load_temporary_stack_slot(right_pointer, 0);
    emitter.emit_load_temporary_stack_slot(right_length, 8);
    emitter.emit_load_temporary_stack_slot(pointer, 16);
    emitter.emit_load_temporary_stack_slot(length, 24);
    emitter.emit_call_label("__rt_concat");
    emitter.emit_push_reg_pair(pointer, length);
    let retired = emitter.int_result_reg();
    emitter.emit_load_temporary_stack_slot(retired, 32);
    emitter.emit_call_label("__rt_heap_free");
    emitter.emit_load_temporary_stack_slot(retired, 16);
    emitter.emit_call_label("__rt_heap_free");
    emitter.emit_pop_reg_pair(pointer, length);
    emitter.emit_release_temporary_stack(32);
}

/// Appends a static fragment while consuming the preceding transient concat result.
pub fn emit_append_static(
    emitter: &mut impl Emitter,
    symbol: &str,
    length: usize,
    right_pointer: &str,
    right_length: &str,
) {
    emit_replace_temporary_result(emitter, |emitter| {
        emitter.emit_symbol_address(right_pointer, symbol);
        emitter.emit_load_int_immediate(right_length, length as i64);
        emitter.emit_call_label("__rt_concat");
    });
}

/// Prepends a static fragment while consuming the preceding transient concat result.
pub fn emit_prepend_static(
    emitter: &mut impl Emitter,
    symbol: &str,
    length: usize,
    right_pointer: &str,
    right_length: &str,
) {
    emit_replace_temporary_result(emitter, |emitter| {
        let (pointer, result_length) = emitter.string_result_regs();
        emitter.emit_reg_move(right_pointer, pointer);
        emitter.emit_reg_move(right_length, result_length);
        emitter.emit_symbol_address(pointer, symbol);
        emitter.emit_load_int_immediate(result_length, length as i64);
        emitter.emit_call_label("__rt_concat");
    });
}
