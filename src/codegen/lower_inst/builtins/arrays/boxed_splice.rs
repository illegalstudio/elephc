//! Purpose:
//! Splices the hash payload of a boxed PHP array, whose string keys survive the call.
//!
//! Called from:
//! - `super::slice_splice` for the hash branch of a boxed `array_splice()` receiver.
//!
//! Key details:
//! - The kept head, the removed window and the kept tail are three slices of the source, so the
//!   slice helper owns PHP's offset and length rules and renumbers integer keys.
//! - The merged hash retains every kept value before the old payload is released.

use super::*;

/// Temporary slots of one splice, above whatever the caller has pushed.
const HEAD: usize = 0;
const REMOVED: usize = 8;
const TAIL: usize = 16;
const MERGED: usize = 24;
const REPLACEMENT: usize = 32;
const PAYLOAD: usize = 40;
const FRAME: usize = 48;

/// Runtime layout tags of the merge helper's payload/tag pairs.
const PACKED: i64 = 4;
const HASH: i64 = 5;

/// Splices the borrowed hash payload in `payload_reg` out of the unique cell `array`.
///
/// Leaves an owned hash of the removed entries in the integer result register.
pub(super) fn lower_boxed_hash_splice(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    payload_reg: &str,
    offset: ValueId,
    length: Option<ValueId>,
    replacement: &SpliceReplacement,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reserve_temporary_stack(ctx.emitter, FRAME);
    abi::emit_store_to_sp(ctx.emitter, payload_reg, PAYLOAD);

    // -- the head stops at the offset, which counts from the end when it is negative --
    resolve_int_operand_to_result(ctx, offset, "array_splice offset")?;
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_pop_reg(ctx.emitter, arg_reg(ctx, 2));
    abi::emit_load_int_immediate(ctx.emitter, arg_reg(ctx, 1), 0);
    abi::emit_load_int_immediate(ctx.emitter, arg_reg(ctx, 3), 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg_reg(ctx, 0), PAYLOAD);
    emit_renumbering_slice(ctx, HEAD);

    // -- the removed window follows array_slice()'s own rules --
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, PAYLOAD);
    abi::emit_push_reg(ctx.emitter, result);
    slice_splice::materialize_mixed_slice_args(ctx, offset, length, "array_splice")?;
    emit_renumbering_slice(ctx, REMOVED);

    // -- the tail starts after both, and runs to the end --
    emit_tail_offset(ctx);
    abi::emit_load_int_immediate(ctx.emitter, arg_reg(ctx, 2), 0);
    abi::emit_load_int_immediate(ctx.emitter, arg_reg(ctx, 3), 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg_reg(ctx, 0), PAYLOAD);
    emit_renumbering_slice(ctx, TAIL);

    if replacement.inserts_values() {
        emit_splice_replacement_pointer(ctx, replacement)?;
        if let SpliceReplacement::Scalar { scalar_ty, .. } = replacement {
            // The merge reads the element type from the header the synthesized shell leaves blank.
            crate::codegen::emit_array_value_type_stamp(ctx.emitter, result, scalar_ty);
        }
        abi::emit_store_to_sp(ctx.emitter, result, REPLACEMENT);
        emit_merge(ctx, (HEAD, HASH), (REPLACEMENT, PACKED));
        if replacement.owns_temporary_array() {
            abi::emit_load_temporary_stack_slot(ctx.emitter, result, REPLACEMENT);
            abi::emit_call_label(ctx.emitter, "__rt_heap_free");
        }
        emit_release_hash(ctx, HEAD);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, MERGED);
        abi::emit_store_to_sp(ctx.emitter, result, HEAD);
    }
    emit_merge(ctx, (HEAD, HASH), (TAIL, HASH));
    emit_release_hash(ctx, HEAD);
    emit_release_hash(ctx, TAIL);

    abi::emit_load_temporary_stack_slot(ctx.emitter, result, MERGED);
    abi::emit_push_reg(ctx.emitter, result);
    boxed_mutation::install_boxed_array_payload(ctx, array, HASH as u8)?;
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, REMOVED);
    abi::emit_release_temporary_stack(ctx.emitter, FRAME);
    Ok(())
}

/// Returns the integer argument register at `index` for the current target.
fn arg_reg(ctx: &FunctionContext<'_>, index: usize) -> &'static str {
    abi::int_arg_reg_name(ctx.emitter.target, index)
}

/// Slices the staged source, renumbering integer keys, and parks the owned result at `slot`.
fn emit_renumbering_slice(ctx: &mut FunctionContext<'_>, slot: usize) {
    abi::emit_load_int_immediate(ctx.emitter, arg_reg(ctx, 4), 0);
    abi::emit_call_label(ctx.emitter, "__rt_hash_slice");
    abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), slot);
}

/// Loads the number of entries before the tail into the slice helper's offset register.
fn emit_tail_offset(ctx: &mut FunctionContext<'_>) {
    let offset = arg_reg(ctx, 1);
    let removed = arg_reg(ctx, 2);
    abi::emit_load_temporary_stack_slot(ctx.emitter, offset, HEAD);
    abi::emit_load_temporary_stack_slot(ctx.emitter, removed, REMOVED);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr {offset}, [{offset}]"));      // count the entries kept before the window
            ctx.emitter.instruction(&format!("ldr {removed}, [{removed}]"));    // count the entries the window removed
            ctx.emitter.instruction(&format!("add {offset}, {offset}, {removed}")); // the tail starts after both
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {offset}, QWORD PTR [{offset}]")); // count the entries kept before the window
            ctx.emitter.instruction(&format!("add {offset}, QWORD PTR [{removed}]")); // the tail starts after the removed entries
        }
    }
}

/// Merges two parked payload/tag pairs and parks the owned hash at [`MERGED`].
fn emit_merge(ctx: &mut FunctionContext<'_>, first: (usize, i64), second: (usize, i64)) {
    for (index, (slot, tag)) in [first, second].into_iter().enumerate() {
        abi::emit_load_temporary_stack_slot(ctx.emitter, arg_reg(ctx, index * 2), slot);
        abi::emit_load_int_immediate(ctx.emitter, arg_reg(ctx, index * 2 + 1), tag);
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_merge_boxed");
    abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), MERGED);
}

/// Releases the owned hash parked at `slot`.
fn emit_release_hash(ctx: &mut FunctionContext<'_>, slot: usize) {
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), slot);
    abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
}
