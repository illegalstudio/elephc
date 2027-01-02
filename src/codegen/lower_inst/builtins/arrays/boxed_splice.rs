//! Purpose:
//! Splices boxed PHP arrays whose run-time storage is a hash.
//!
//! Called from:
//! - `super::reduce_sets::lower_mixed_array_splice()`, which keeps the packed storage.
//!
//! Key details:
//! - The cell is already unique and published. The kept table holds every surviving value
//!   before the old one is released, so no destructor runs for a value that stays.

use super::*;

/// Lowers `array_splice()` of a hash payload and stores its result, or jumps to `packed` with
/// nothing on the temporary stack when the cell holds a packed array.
pub(super) fn lower_boxed_hash_splice(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    replacement: &SpliceReplacement,
    packed: &str,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let offset = expect_operand(inst, 1)?;
    let length = inst.operands.get(2).copied();
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the boxed payload tag
            ctx.emitter.instruction("cmp x9, #5");                              // is the payload a hash?
            ctx.emitter.instruction(&format!("b.ne {packed}"));                 // packed arrays are spliced in place
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp QWORD PTR [rax], 5");                  // is the payload a hash?
            ctx.emitter.instruction(&format!("jne {packed}"));                  // packed arrays are spliced in place
        }
    }
    emit_splice_replacement_pointer(ctx, replacement)?;
    if let SpliceReplacement::Scalar { scalar_ty, .. } = replacement {
        crate::codegen::emit_array_value_type_stamp(ctx.emitter, result, scalar_ty);
    }
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_value_to_result(array)?;
    let payload = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, payload, result, 8);
    abi::emit_push_reg(ctx.emitter, payload);
    slice_splice::materialize_mixed_slice_args(ctx, offset, length, "array_splice")?;
    abi::emit_load_temporary_stack_slot(
        ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 4), 0,
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash_splice");
    let kept = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    };
    // Temporary layout: [0] = kept table, [16] = removed table, [32] = replacement array.
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_push_reg(ctx.emitter, kept);
    boxed_mutation::install_boxed_array_payload(ctx, array, 5)?;
    if replacement.owns_temporary_array() {
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 32);
        abi::emit_call_label(ctx.emitter, "__rt_heap_free");
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
    abi::emit_release_temporary_stack(ctx.emitter, 48);
    let removed = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    emit_box_current_owned_value_as_mixed(ctx.emitter, &removed);
    if inst.result_php_type.codegen_repr() != PhpType::Mixed {
        // A list result takes the values; only integer keys can be lost with one.
        abi::emit_push_reg(ctx.emitter, result);
        values::emit_loaded_boxed_array_values(ctx, "array_splice(): Argument #1 ($array) must be of type array")?;
        let list = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_reg_move(ctx.emitter, list, result);
        abi::emit_pop_reg(ctx.emitter, result);
        abi::emit_push_reg(ctx.emitter, list);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        abi::emit_pop_reg(ctx.emitter, result);
    }
    store_if_result(ctx, inst)
}
