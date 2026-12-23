//! Purpose:
//! Projects a variadic argument into a borrowed trace value without taking ownership.
//!
//! Called from:
//! - The compiler's variadic trace formatter.
//!
//! Key details:
//! - The caller supplies a three-word scratch cell and the stack offset of the scalar tag.

use crate::{abi, Arch, Emitter, gc_candidates::op};
use crate::reference_cells::invoker_marker::{
    INVOKER_ARG_REF_CELL_TAG, INVOKER_ARG_TAGGED_SCALAR_SOURCE,
};

/// Leaves the borrowed box of the current entry's PHP value in the integer result register.
///
/// Follows reference cells, so the box printed is the aliased value and never a marker.
pub fn emit_resolve_value(e: &mut impl Emitter, cell: usize, scalar_tag: usize) {
    let result = abi::int_result_reg(e);
    let (tag, storage) = match e.arch() {
        Arch::AArch64 => ("x9", "x10"),
        Arch::X86_64 => ("r10", "r11"),
    };
    // -- inline scalar slots share header type 0: the declared type tells them apart --
    e.emit_load_temporary_stack_slot(tag, cell);
    abi::emit_branch_if_zero_wide(e, tag, "__rt_bt_variadic_scalar");
    e.emit_load_temporary_stack_slot(storage, cell + 8);
    super::scalar_storage::emit_normalize_pointer_word_tag(e, tag, storage, result, "__rt_bt_variadic_tagged");
    e.emit_store_to_sp(tag, cell);
    // -- a hash entry in a reference set points at a cell that owns a boxed value --
    op(e, &format!("cmp x9, #{INVOKER_ARG_REF_CELL_TAG}"), &format!("cmp r10, {INVOKER_ARG_REF_CELL_TAG}"), "is this entry a PHP reference?");
    op(e, "b.eq __rt_bt_variadic_boxed_cell", "je __rt_bt_variadic_boxed_cell", "print the value the reference aliases");
    abi::emit_jump(e, "__rt_bt_variadic_cell_ready");

    e.label("__rt_bt_variadic_scalar");
    e.emit_load_temporary_stack_slot(tag, scalar_tag);
    e.emit_store_to_sp(tag, cell);
    e.label("__rt_bt_variadic_cell_ready");
    e.emit_temporary_stack_address(result, cell);

    // -- peel boxes until a concrete value or a caller-reference marker appears --
    e.label("__rt_bt_variadic_peel");
    abi::emit_branch_if_int_result_zero(e, "__rt_bt_variadic_resolved");
    abi::emit_load_from_address(e, tag, result, 0);
    abi::emit_load_from_address(e, storage, result, 8);
    op(e, "cmp x9, #7", "cmp r10, 7", "a nested box hands over to its child");
    op(e, "b.ne __rt_bt_variadic_marker", "jne __rt_bt_variadic_marker", "examine a concrete tag");
    abi::emit_reg_move(e, result, storage);
    abi::emit_jump(e, "__rt_bt_variadic_peel");
    e.label("__rt_bt_variadic_marker");
    op(e, &format!("cmp x9, #{INVOKER_ARG_REF_CELL_TAG}"), &format!("cmp r10, {INVOKER_ARG_REF_CELL_TAG}"), "by-reference variadics store markers for the caller's variables");
    op(e, "b.ne __rt_bt_variadic_resolved", "jne __rt_bt_variadic_resolved", "print an ordinary value from its own box");
    abi::emit_load_from_address(e, tag, result, 16);
    e.emit_store_to_sp(storage, cell + 8);

    // -- the marker's source layout selects how the caller's storage is read --
    op(e, "cmp x9, #7", "cmp r10, 7", "does the caller's storage hold a box?");
    op(e, "b.eq __rt_bt_variadic_boxed_cell", "je __rt_bt_variadic_boxed_cell", "print the boxed value");
    op(e, &format!("cmp x9, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}"), &format!("cmp r10, {INVOKER_ARG_TAGGED_SCALAR_SOURCE}"), "is it an inline nullable integer?");
    op(e, "b.eq __rt_bt_variadic_nullable", "je __rt_bt_variadic_nullable", "its own tag follows the payload");
    e.emit_store_to_sp(tag, cell);
    abi::emit_branch_if_zero_wide(e, tag, "__rt_bt_variadic_untyped");
    e.label("__rt_bt_variadic_typed");
    e.emit_load_temporary_stack_slot(storage, cell + 8);
    abi::emit_load_from_address(e, tag, storage, 0);
    e.emit_store_to_sp(tag, cell + 8);
    e.emit_load_temporary_stack_slot(tag, cell);
    // Only a string owns a second word; other layouts leave the unused one to the formatter.
    op(e, "cmp x9, #1", "cmp r10, 1", "is the aliased value a string?");
    op(e, "b.ne __rt_bt_variadic_cell_final", "jne __rt_bt_variadic_cell_final", "single-word payloads are complete");
    abi::emit_load_from_address(e, storage, storage, 8);
    e.emit_store_to_sp(storage, cell + 16);
    abi::emit_jump(e, "__rt_bt_variadic_cell_final");

    // -- boxing a hash reference drops its layout: the managed cell itself still records it --
    e.label("__rt_bt_variadic_untyped");
    abi::emit_reg_move(e, result, storage);
    abi::emit_call_label(e, "__rt_reference_cell_owner");
    abi::emit_branch_if_int_result_zero(e, "__rt_bt_variadic_typed");
    op(e, "ldrb w9, [x0, #-7]", "movzx r10d, BYTE PTR [rax - 7]", "read the payload descriptor above the heap kind");
    op(e, "and w9, w9, #0x7f", "and r10d, 0x7f", "discard the collector bit");
    op(e, "cmp w9, #7", "cmp r10d, 7", "does the managed cell own a box?");
    op(e, "b.ne __rt_bt_variadic_typed", "jne __rt_bt_variadic_typed", "read the inline integer instead");
    e.label("__rt_bt_variadic_boxed_cell");
    e.emit_load_temporary_stack_slot(storage, cell + 8);
    abi::emit_load_from_address(e, result, storage, 0);
    abi::emit_jump(e, "__rt_bt_variadic_peel");

    e.label("__rt_bt_variadic_nullable");
    abi::emit_load_from_address(e, tag, storage, 8);
    e.emit_store_to_sp(tag, cell);
    abi::emit_load_from_address(e, tag, storage, 0);
    e.emit_store_to_sp(tag, cell + 8);
    e.label("__rt_bt_variadic_cell_final");
    e.emit_temporary_stack_address(result, cell);
    e.label("__rt_bt_variadic_resolved");
}
