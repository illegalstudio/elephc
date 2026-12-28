//! Purpose:
//! Lowers `array_splice()` for a PHP array stored in a boxed Mixed cell.
//!
//! Called from:
//! - `super::reduce_sets::lower_array_splice()` for `Mixed` and union receivers.
//!
//! Key details:
//! - The cell holds a packed list or a hash, and only its runtime tag says which. A list is
//!   spliced in place after conversion to Mixed slots; a hash is rebuilt by `__rt_hash_splice`.
//! - A value that is no array raises PHP's TypeError before the receiver is touched.
//! - Either path leaves the owned removed elements in the result register. Boxing that result
//!   reads the runtime heap kind, so both layouts share one normalization.

use super::*;

/// Lowers `array_splice()` for a list or a hash stored inside a boxed Mixed cell.
pub(super) fn lower_mixed_array_splice(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let offset = expect_operand(inst, 1)?;
    let length = inst.operands.get(2).copied();
    let replacement =
        SpliceReplacement::resolve(ctx, inst.operands.get(3).copied(), &PhpType::Mixed)?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable("array_splice")?;
    // A later argument can assign the receiver after its EIR load, which frees the loaded cell.
    receiver.reload_local_value(ctx, array)?;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(array, result)?;
    emit_mixed_array_argument_guard(ctx, "array_splice", "#1 ($array)", result)?;
    super::boxed_mutation::prepare_boxed_array_receiver(ctx, array, "array_splice")?;
    let hash_label = ctx.next_label("mixed_array_splice_hash");
    let done_label = ctx.next_label("mixed_array_splice_done");
    ctx.load_value_to_result(array)?;
    // -- choose the list or hash path from the payload tag --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the array layout tag of the unique cell
            ctx.emitter.instruction("cmp x9, #5");                              // is the payload an associative hash?
            ctx.emitter.instruction(&format!("b.eq {hash_label}"));             // a hash is rebuilt around the removed window
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp QWORD PTR [rax], 5");                  // is the payload an associative hash?
            ctx.emitter.instruction(&format!("je {hash_label}"));               // a hash is rebuilt around the removed window
        }
    }
    splice_boxed_list(ctx, array, offset, length, &replacement)?;
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&hash_label);
    splice_boxed_hash(ctx, array, offset, length, &replacement)?;
    ctx.emitter.label(&done_label);
    normalize_array_splice_result(ctx, &PhpType::Mixed, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Splices the list payload of the unique cell in the result register in place.
///
/// The payload is converted to Mixed slots first, because the replacement may hold any type.
fn splice_boxed_list(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    offset: ValueId,
    length: Option<ValueId>,
    replacement: &SpliceReplacement,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    // -- convert the list payload to Mixed slots --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [x0, #8]");                        // pass the indexed-array payload to the Mixed conversion helper
            ctx.emitter.instruction("ldr x1, [x0, #-8]");                       // load indexed-array metadata before Mixed-slot conversion
            ctx.emitter.instruction("ubfx x1, x1, #8, #7");                     // isolate the indexed-array value_type tag
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, QWORD PTR [rax + 8]");            // pass the indexed-array payload to the Mixed conversion helper
            ctx.emitter.instruction("mov rsi, QWORD PTR [rdi - 8]");            // load indexed-array metadata before Mixed-slot conversion
            ctx.emitter.instruction("shr rsi, 8");                              // move the runtime value_type tag into the low bits
            ctx.emitter.instruction("and rsi, 0x7f");                           // isolate the indexed-array value_type tag
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
    let cell = abi::secondary_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(array, cell)?;
    // -- publish the converted list in the unique cell --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("str x0, [{cell}, #8]"));          // publish the converted unique array back into the Mixed cell
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov QWORD PTR [{cell} + 8], rax")); // publish the converted unique array back into the Mixed cell
        }
    }
    abi::emit_push_reg(ctx.emitter, result);
    materialize_mixed_slice_args(ctx, offset, length, "array_splice")?;
    abi::emit_call_label(ctx.emitter, "__rt_array_splice_refcounted");
    emit_mixed_splice_replacement_insert(ctx, array, replacement)
}

/// Rebuilds the hash payload of the unique boxed cell around the removed window.
///
/// `__rt_hash_splice` borrows the old table and returns the removed and the rebuilt one. The
/// rebuilt table is installed in the cell, which releases the old one. The removed table ends
/// up in the result register.
fn splice_boxed_hash(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    offset: ValueId,
    length: Option<ValueId>,
    replacement: &SpliceReplacement,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    emit_owned_mixed_replacement(ctx, replacement)?;
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_value_to_result(array)?;
    // -- borrow the hash payload of the unique cell --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [x0, #8]");                        // borrow the hash owned by the unique cell
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]");            // borrow the hash owned by the unique cell
        }
    }
    abi::emit_push_reg(ctx.emitter, result);
    materialize_mixed_slice_args(ctx, offset, length, "array_splice")?;
    let replacement_reg = abi::int_arg_reg_name(ctx.emitter.target, 4);
    abi::emit_load_temporary_stack_slot(ctx.emitter, replacement_reg, 0);
    abi::emit_call_label(ctx.emitter, "__rt_hash_splice");
    // Temporary layout after both pushes: [0] = rebuilt hash, [16] = removed hash,
    // [32] = owned replacement array, or 0.
    let rebuilt_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    };
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_push_reg(ctx.emitter, rebuilt_reg);
    super::boxed_mutation::install_boxed_array_payload(ctx, array, 5)?;
    if replacement.inserts_values() {
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 32);
        abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
    abi::emit_release_temporary_stack(ctx.emitter, 48);
    Ok(())
}

/// Builds an owned `array<mixed>` of the replacement values in the result register, or zero.
///
/// The insert helpers of the list path fill an empty array, so both payload layouts box and
/// retain the replacement values in the same way.
fn emit_owned_mixed_replacement(
    ctx: &mut FunctionContext<'_>,
    replacement: &SpliceReplacement,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    if !replacement.inserts_values() {
        abi::emit_load_int_immediate(ctx.emitter, result, 0);
        return Ok(());
    }
    let (dst_reg, index_reg, replacement_reg) = splice_insert_arg_regs(ctx);
    emit_splice_replacement_pointer(ctx, replacement)?;
    abi::emit_push_reg(ctx.emitter, result);
    allocate_empty_mixed_array_result(ctx);
    abi::emit_reg_move(ctx.emitter, dst_reg, result);
    abi::emit_load_int_immediate(ctx.emitter, index_reg, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, replacement_reg, 0);
    emit_splice_boxing_tag(ctx, replacement);
    abi::emit_call_label(
        ctx.emitter,
        array_splice_insert_runtime_helper(replacement, &PhpType::Mixed),
    );
    if replacement.owns_temporary_array() {
        // The values were copied, so only the synthesized one-element shell is freed.
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
        abi::emit_call_label(ctx.emitter, "__rt_heap_free");
        abi::emit_pop_reg(ctx.emitter, result);
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}
