//! Purpose:
//! Separates boxed PHP array receivers before edge mutations and key-ordering operations.
//!
//! Called from:
//! - Boxed array mutation and sorting backend paths.
//!
//! Key details:
//! - The outer cell is separated and published before its packed/hash payload is mutated.
//! - Pop/shift return an independently owned Mixed value; key sorts preserve key/value ownership.

use crate::codegen_support::try_handlers::EXCEPTION_GUARD_OWNER_OFFSET;
use super::*;

/// Separates the caller's boxed cell, publishes it, then removes the selected edge value.
pub(super) fn lower_boxed_array_take(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    shift: bool,
) -> Result<()> {
    require_array_pop_result_type(&inst.result_php_type.codegen_repr())?;
    let name = if shift { "array_shift" } else { "array_pop" };
    prepare_boxed_array_receiver(ctx, array, name)?;
    ctx.load_value_to_reg(array, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), i64::from(shift));
    abi::emit_call_label(ctx.emitter, "__rt_array_take_boxed");
    store_if_result(ctx, inst)
}

/// Rejects a null or in-band null-container receiver with PHP's TypeError.
///
/// A miss-read (`$opts = $conf[$key]`) stores the in-band null-container sentinel into a variable
/// the checker still types as the array shape, so a raw hash helper would dereference the sentinel
/// header. PHP raises `TypeError` for a `null` receiver; match it instead of faulting.
pub(super) fn require_non_null_hash_receiver(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    name: &str,
) -> Result<()> {
    ctx.load_value_to_result(array)?;
    let null_label = ctx.next_label("hash_receiver_null");
    let valid_label = ctx.next_label("hash_receiver_valid");
    crate::codegen_support::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        abi::secondary_scratch_reg(ctx.emitter),
        &null_label,
    );
    abi::emit_jump(ctx.emitter, &valid_label);
    ctx.emitter.label(&null_label);
    crate::codegen::lower_inst::exceptions::emit_type_error(
        ctx,
        &format!("{name}(): Argument #1 ($array) must be of type array, null given"),
    );
    ctx.emitter.label(&valid_label);
    Ok(())
}

/// Removes the insertion-order tail from a concrete associative array.
pub(super) fn lower_assoc_array_pop(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
) -> Result<()> {
    require_array_pop_result_type(&inst.result_php_type.codegen_repr())?;
    require_non_null_hash_receiver(ctx, array, "array_pop")?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable("array_pop")?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    super::sort_dispatch::ensure_unique_hash_sort_source(ctx, array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    ctx.load_value_to_reg(array, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_pop_boxed");
    store_if_result(ctx, inst)
}

/// Removes the insertion-order head from a concrete associative array and returns the removed value.
///
/// `array_shift` renumbers the surviving integer keys from zero, so the table is rebuilt rather
/// than mutated in place: `__rt_hash_shift_boxed` returns the rebuilt table in the result register
/// and the removed value through a stack out-slot. The rebuilt table is published as the receiver
/// and the replaced table released, mirroring the hash-reindexing sorts.
pub(super) fn lower_assoc_array_shift(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
) -> Result<()> {
    super::shift::require_array_shift_result_type(&inst.result_php_type.codegen_repr())?;
    require_non_null_hash_receiver(ctx, array, "array_shift")?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable("array_shift")?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    super::sort_dispatch::ensure_unique_hash_sort_source(ctx, array)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    // Reserve the removed-value out-slot, then park the table being replaced so it can be released
    // once the rebuilt table has been published. The most recent push sits at stack offset 0, so
    // the parked table is at 0 and the out-slot at 16.
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    abi::emit_push_reg(ctx.emitter, result_reg);
    ctx.load_value_to_reg(array, result_reg)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg0, 0);
    abi::emit_temporary_stack_address(ctx.emitter, arg1, 16);
    abi::emit_call_label(ctx.emitter, "__rt_hash_shift_boxed");
    ctx.store_result_value(array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
    abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 16);
    store_if_result(ctx, inst)?;
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    Ok(())
}

/// Validates a boxed array and publishes a unique cell before any payload mutation.
pub(super) fn prepare_boxed_array_receiver(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    name: &str,
) -> Result<()> {
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable(name)?;
    // Refuse a non-array before any owner is taken, so the throw has nothing to give back.
    require_boxed_array_cell(ctx, array, name)?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    ctx.load_value_to_reg(array, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_call_label(ctx.emitter, "__rt_array_cell_ensure_unique");
    ctx.store_result_value(array)?;
    receiver.store_back_after_consuming_split(ctx, array)
}

/// Throws a `TypeError` unless the boxed cell holds an indexed array or a hash.
fn require_boxed_array_cell(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    name: &str,
) -> Result<()> {
    let invalid = ctx.next_label("array_mutation_invalid");
    let valid = ctx.next_label("array_mutation_cell");
    ctx.load_value_to_result(array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {invalid}"));             // a null pointer is not a boxed array
            ctx.emitter.instruction("ldr x9, [x0]");                            // read the cell's runtime tag
            ctx.emitter.instruction("sub x9, x9, #4");                          // array and hash tags become zero and one
            ctx.emitter.instruction("cmp x9, #1");                              // only those two layouts can be mutated
            ctx.emitter.instruction(&format!("b.ls {valid}"));                  // continue with a validated cell
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // a null pointer is not a boxed array
            ctx.emitter.instruction(&format!("jz {invalid}"));                  // reject it before reading a tag
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // read the cell's runtime tag
            ctx.emitter.instruction("sub r10, 4");                              // array and hash tags become zero and one
            ctx.emitter.instruction("cmp r10, 1");                              // only those two layouts can be mutated
            ctx.emitter.instruction(&format!("jbe {valid}"));                   // continue with a validated cell
        }
    }
    ctx.emitter.label(&invalid);
    crate::codegen::lower_inst::exceptions::emit_type_error(
        ctx, &format!("{name}(): Argument #1 ($array) must be of type array"),
    );
    ctx.emitter.label(&valid);
    Ok(())
}

/// Loads the hash payload installed in a prepared boxed array cell into the result register.
///
/// The cell stays owned by its receiver; the returned table is a borrow for the next helper.
fn load_boxed_hash_payload(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    ctx.load_value_to_result(array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [x0, #8]");                        // borrow the hash installed by the promotion
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]");            // borrow the hash installed by the promotion
        }
    }
    Ok(())
}

/// Transfers the owned payload at the stack top into a unique cell, then retires its old payload.
/// The new container must already retain every old value needed after publication.
pub(super) fn install_boxed_array_payload(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    tag: u8,
) -> Result<()> {
    debug_assert!(matches!(tag, 4 | 5));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("ldr x0, [x9, #8]");                        // take the unique cell's previous payload owner
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", 0);
            ctx.emitter.instruction("str x10, [x9, #8]");                       // transfer the new container into the published cell
            abi::emit_load_int_immediate(ctx.emitter, "x10", i64::from(tag));
            ctx.emitter.instruction("str x10, [x9]");                           // install the layout tag before retiring old storage
            ctx.emitter.instruction("str xzr, [x9, #16]");                      // array payloads have no high word
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "r10")?;
            ctx.emitter.instruction("mov rax, QWORD PTR [r10 + 8]");            // take the unique cell's previous payload owner
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r11", 0);
            ctx.emitter.instruction("mov QWORD PTR [r10 + 8], r11");            // transfer the new container into the published cell
            ctx.emitter.instruction(&format!("mov QWORD PTR [r10], {tag}"));    // publish the new packed or associative layout
            ctx.emitter.instruction("mov QWORD PTR [r10 + 16], 0");             // array payloads have no high word
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    Ok(())
}

/// Reindexes and separates a boxed array before the shared scalar comparator mutates it.
///
/// An indexed payload takes the established value-extraction path. A hash payload keeps its
/// entries instead: the cell is promoted to a unique hash, the chain is relinked by value
/// (which compares through tag-11 cells without moving them), and the result is renumbered
/// `0..n-1` into a fresh dense hash before it replaces the cell payload. Extracting values
/// from a hash would dereference and detach every reference cell.
pub(super) fn lower_boxed_array_sort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    name: &str,
    flags: Option<ValueId>,
) -> Result<()> {
    prepare_boxed_array_receiver(ctx, array, name)?;
    // A comparison can overwrite the variable: keep the cell alive until it is written below.
    super::sort_hold::emit_hold_sort_source(ctx, array)?;
    let hash_path = ctx.next_label("boxed_sort_hash");
    let indexed_path = ctx.next_label("boxed_sort_indexed");
    let done = ctx.next_label("boxed_sort_done");
    ctx.load_value_to_result(array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the boxed array payload tag
            ctx.emitter.instruction("cmp x9, #5");                              // is the payload an associative hash?
            ctx.emitter.instruction(&format!("b.eq {hash_path}"));              // hashes keep their entries and cells
            ctx.emitter.instruction("cmp x9, #4");                              // is the payload an indexed array?
            ctx.emitter.instruction(&format!("b.eq {indexed_path}"));           // indexed arrays keep the value extraction path
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r9, QWORD PTR [rax]");                 // load the boxed array payload tag
            ctx.emitter.instruction("cmp r9, 5");                               // is the payload an associative hash?
            ctx.emitter.instruction(&format!("je {hash_path}"));                // hashes keep their entries and cells
            ctx.emitter.instruction("cmp r9, 4");                               // is the payload an indexed array?
            ctx.emitter.instruction(&format!("je {indexed_path}"));             // indexed arrays keep the value extraction path
        }
    }
    crate::codegen::lower_inst::exceptions::emit_type_error(
        ctx,
        &format!("{name}(): Argument #1 ($array) must be of type array"),
    );

    ctx.emitter.label(&hash_path);
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, arg0)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cell_promote_to_hash");
    require_valid_array_result(ctx, name);
    let helper = match name {
        "sort" => "__rt_hash_asort",
        "rsort" => "__rt_hash_arsort",
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{other} boxed hash sort"
            )))
        }
    };
    // The promotion installs a unique hash in the cell; reload it because the link sorter
    // answers a boolean and the dense rebuild replaces the table with a fresh allocation.
    load_boxed_hash_payload(ctx, array)?;
    // Held too, so a write through the variable splits this table instead of growing it.
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    super::sort_hold::emit_hold_result(ctx, &hash_ty);
    // -- a flagged sort relinks the hash through its comparator --
    if let Some(flags) = flags {
        load_boxed_hash_payload(ctx, array)?;
        if ctx.emitter.target.arch == Arch::X86_64 {
            ctx.emitter.instruction("mov rdi, rax");                            // the flagged sorter reads its table from the first argument register
        }
        super::sort_flags::emit_flagged_hash_call(ctx, name == "rsort", flags)?;
    } else {
        load_boxed_hash_payload(ctx, array)?;
        if ctx.emitter.target.arch == Arch::X86_64 {
            ctx.emitter.instruction("mov rdi, rax");                            // the value-sort guard reads its table from the first argument register
        }
        abi::emit_call_label(ctx.emitter, "__rt_hash_sort_require_orderable");
        load_boxed_hash_payload(ctx, array)?;
        if ctx.emitter.target.arch == Arch::X86_64 {
            ctx.emitter.instruction("mov rdi, rax");                            // the link sorter reads its table from the first argument register
        }
        abi::emit_call_label(ctx.emitter, helper);
    }
    // Renumbered in the table itself, which stays the cell's payload unless a comparison
    // replaced it.
    super::sort_hold::emit_load_held(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_hash_reindex_dense_in_place");
    super::sort_hold::emit_release_sort_source(ctx);
    abi::emit_jump(ctx.emitter, &done);

    ctx.emitter.label(&indexed_path);
    ctx.load_value_to_result(array)?;
    super::values::emit_loaded_boxed_array_values(
        ctx, &format!("{name}(): Argument #1 ($array) must be of type array"),
    )?;
    let result = abi::int_result_reg(ctx.emitter);
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    // Normalization can retain an already dense Mixed array. Consume that
    // independent owner in COW before sorting, leaving value aliases intact.
    abi::emit_reg_move(ctx.emitter, arg0, result);
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    abi::emit_push_reg(ctx.emitter, result);
    install_boxed_array_payload(ctx, array, 4)?;
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 0);
    super::sort_hold::emit_hold_result(ctx, &PhpType::Array(Box::new(PhpType::Mixed)));
    if let Some(flags) = flags {
        super::sort_hold::emit_load_held(ctx);
        super::sort_flags::emit_flagged_list_sort(ctx, name == "rsort", flags)?;
    } else {
        abi::emit_load_temporary_stack_slot(ctx.emitter, arg0, EXCEPTION_GUARD_OWNER_OFFSET);
        super::sort_dispatch::emit_mixed_slot_sort(ctx, name)?;
    }
    super::sort_hold::emit_release_sort_source(ctx);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.label(&done);
    super::sort_hold::emit_release_sort_source(ctx);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    store_if_result(ctx, inst)
}

/// Promotes the published unique cell to hash storage and relinks keys without moving values.
pub(super) fn lower_boxed_array_key_sort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    name: &str,
    order: KeySortOrder,
    flags: super::HashSortFlags,
) -> Result<()> {
    prepare_boxed_array_receiver(ctx, array, name)?;
    let arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, arg)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cell_promote_to_hash");
    require_valid_array_result(ctx, name);
    // Promotion installs a unique hash in the cell. The sorter only relinks
    // entries, so the borrowed payload must not be split or released again.
    abi::emit_reg_move(ctx.emitter, arg, abi::int_result_reg(ctx.emitter));
    // The key-sort entry stubs fold PHP's `$flags` word from the second argument register
    // into their mode (issue #699); an omitted argument is `SORT_REGULAR`. The flags value
    // lives in a callee-saved register or a stack slot, so loading it cannot disturb the
    // receiver just placed in the first argument register.
    let flags_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    match flags {
        super::HashSortFlags::None | super::HashSortFlags::Regular => {
            abi::emit_load_int_immediate(ctx.emitter, flags_arg_reg, 0);
        }
        super::HashSortFlags::Value(flags) => {
            ctx.load_value_to_reg(flags, flags_arg_reg)?;
        }
        super::HashSortFlags::Compare { .. } => {
            return Err(CodegenIrError::unsupported(format!("{name} with a value comparator")));
        }
    }
    let helper = match order {
        KeySortOrder::Ascending => "__rt_hash_ksort",
        KeySortOrder::Descending => "__rt_hash_krsort",
    };
    abi::emit_call_label(ctx.emitter, helper);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    store_if_result(ctx, inst)
}

/// Throws before consuming an invalid cell or payload returned by an array runtime helper.
fn require_valid_array_result(ctx: &mut FunctionContext<'_>, name: &str) {
    let valid = ctx.next_label("array_mutation_valid");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbnz x0, {valid}"));              // reject non-array cells before publishing any receiver change
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // valid empty arrays still have a nonzero boxed cell
            ctx.emitter.instruction(&format!("jnz {valid}"));                   // publish only a validated array cell
        }
    }
    crate::codegen::lower_inst::exceptions::emit_type_error(
        ctx, &format!("{name}(): Argument #1 ($array) must be of type array"),
    );
    ctx.emitter.label(&valid);
}
