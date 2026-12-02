//! Purpose:
//! Array set-operation helpers and callback-aware sorting.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays`.
//!
//! Key details:
//! - Preserves callback ABI, target parity, array storage, and ownership contracts.

use super::*;
use crate::codegen::lower_inst::receiver_place::ReceiverPlace;

/// Calls a value set-operation helper after validating compatible indexed-array layouts.
pub(super) fn lower_indexed_array_set_op(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    scalar_helper: &str,
    refcounted_helper: &str,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 2)?;
    let first = expect_operand(inst, 0)?;
    let second = expect_operand(inst, 1)?;
    let first_elem_ty = set_op_indexed_array_element_type(ctx.value_php_type(first)?, name)?;
    let second_elem_ty = set_op_indexed_array_element_type(ctx.value_php_type(second)?, name)?;
    require_set_op_compatible_element_types(name, &first_elem_ty, &second_elem_ty)?;
    require_set_op_result_type(name, &first_elem_ty, &inst.result_php_type.codegen_repr())?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(first, "x0")?;
            ctx.load_value_to_reg(second, "x1")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(first, "rdi")?;
            ctx.load_value_to_reg(second, "rsi")?;
        }
    }
    let helper = if first_elem_ty.is_refcounted() {
        refcounted_helper
    } else {
        scalar_helper
    };
    abi::emit_call_label(ctx.emitter, helper);
    crate::codegen::emit_array_value_type_stamp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        &first_elem_ty,
    );
    store_if_result(ctx, inst)
}

/// Calls a key set-operation helper after validating associative-array hash operands.
pub(super) fn lower_assoc_array_key_set_op(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    helper: &str,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 2)?;
    let first = expect_operand(inst, 0)?;
    let second = expect_operand(inst, 1)?;
    if [first, second].into_iter().any(|operand| {
        ctx.value_php_type(operand).is_ok_and(|ty| {
            matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        })
    }) || matches!(
        inst.result_php_type.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return lower_gradual_two_hash_arg_builtin(ctx, inst, name, helper, None);
    }
    let first_ty = assoc_array_key_set_operand_type(ctx.value_php_type(first)?, name, "first")?;
    let _second_ty = assoc_array_key_set_operand_type(ctx.value_php_type(second)?, name, "second")?;
    require_assoc_array_key_set_result_type(name, &first_ty, &inst.result_php_type.codegen_repr())?;
    lower_two_hash_arg_builtin(ctx, inst, name, helper, None, true)
}

/// Sorts a hash receiver by value and republishes it re-keyed `0..n-1`, the way `sort()` does.
///
/// `sort()` and `rsort()` DISCARD keys: PHP renumbers the result from zero, which is what makes
/// `sort(array_unique($xs))` — a hash, since `array_unique` preserves the original keys — an
/// everyday idiom. The backend used to refuse the whole call (`sort for PHP type AssocArray`),
/// so that idiom did not compile at all.
///
/// Renumbering a hash in place is not available: an entry's position is `hash(key) % capacity`
/// under linear probing, so rewriting a key without moving its entry would make it unfindable.
/// The receiver is therefore rebuilt from three steps that already exist and already agree on
/// ownership — take the values into a fresh list, sort the list, turn the list back into a hash
/// keyed `0..n-1` — rather than a new sorter that would have to redo bucket placement itself.
///
/// The receiver keeps its `AssocArray` type across the call. A hash whose keys are exactly
/// `0..n-1` in iteration order holds what PHP's own result holds, so nothing downstream has to
/// know that a sort happened.
pub(super) fn lower_hash_reindexing_sort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    int_helper: &str,
    str_helper: &str,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let array = expect_operand(inst, 0)?;
    let PhpType::AssocArray { value, .. } = ctx.value_php_type(array)?.codegen_repr() else {
        return Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            name,
            ctx.value_php_type(array)?
        )));
    };
    let value_ty = value.codegen_repr();
    // A Mixed-valued hash is where reference cells hide. Sorting the extracted values would
    // dereference and detach them, so relink the hash chain by value and renumber its keys
    // instead: `__rt_hash_asort` already dereferences tag-11 entries for comparison and moves
    // no payload, and the dense rebuild preserves each entry's runtime tag.
    if value_ty == PhpType::Mixed {
        return lower_hash_link_reindex_sort(ctx, inst, name);
    }
    let helper = match value_ty {
        PhpType::Str => Some(str_helper),
        PhpType::Int => Some(int_helper),
        // A key-preserving sort of floats leaves a hash. `sort`/`rsort` still renumber,
        // and the extracted list uses the same float-slot sorter as a packed float array.
        PhpType::Float => None,
        ref other => {
            return Err(CodegenIrError::unsupported(format!(
                "{} for hash values of PHP type {:?}",
                name, other
            )))
        }
    };

    super::boxed_mutation::require_non_null_hash_receiver(ctx, array, name)?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable(name)?;
    // Same opening as the key-preserving hash sorts: drop the slot's ownership and split a shared
    // table so a copy taken before the call keeps its order. Unlike those sorts, the split table
    // is NOT published: it is only the source the values are copied out of, and the receiver is
    // published exactly once, with the rebuilt table below. Publishing it here as well left a
    // Mixed-widened local holding a retaining box for the split table that the second publish
    // never retired — the box, the table and its entries leaked once per `sort()`.
    receiver.prepare_consuming_storeback(ctx, array)?;
    ensure_unique_hash_sort_source(ctx, array)?;

    let result_reg = abi::int_result_reg(ctx.emitter);
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);

    // Park the table being replaced; it is released once its values have been copied out.
    ctx.load_value_to_result(array)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    super::values::emit_loaded_assoc_array_values(ctx, &value_ty)?;

    // Sort the fresh list in place. The sorters answer nothing useful and clobber the argument
    // registers, so the list pointer is parked rather than read back afterwards.
    abi::emit_push_reg(ctx.emitter, result_reg);
    match helper {
        Some(helper) => {
            abi::emit_reg_move(ctx.emitter, arg0, result_reg);
            abi::emit_call_label(ctx.emitter, helper);
        }
        None => {
            // `emit_float_slot_sort` reads its array from the first argument register, so move it
            // there first (a no-op on AArch64, where that is also the result register).
            abi::emit_reg_move(ctx.emitter, arg0, result_reg);
            emit_float_slot_sort(ctx, name)?;
        }
    }

    // Rebuild a hash keyed 0..n-1 out of the sorted list. `__rt_array_slice_to_hash` reads
    // (array, offset, length, length_present), and a zero flag means "to the end", so the length
    // argument is ignored. The list is re-read from the stack because the sort call clobbered it.
    abi::emit_pop_reg(ctx.emitter, arg0);
    abi::emit_push_reg(ctx.emitter, arg0);
    for index in 1..=3 {
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, index),
            0,
        );
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_slice_to_hash");

    // Publish the rebuilt table as the receiver's value, then release the two intermediates in
    // the order they were stacked: the sorted list, then the table its values came from.
    ctx.store_result_value(array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    // Both release helpers read their pointer from the RESULT register, not the first argument
    // register — `x0` on ARM64, `rax` on x86_64. Passing it in `arg0` happened to work on ARM64,
    // where the two are the same register, and released a garbage pointer on x86_64.
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_decref_hash");

    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        1,
    );
    store_if_result(ctx, inst)
}

/// Replaces the hash receiver `array` with a packed list of its values, in insertion order.
///
/// A runtime-promoted `array<T>` holds only integer keys, and the builtins that renumber integer
/// keys (`array_splice`, `usort`) see exactly its values, so the packed lowering can then run on
/// the receiver unchanged.
pub(crate) fn emit_hash_receiver_to_packed_list(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value_ty: &PhpType,
    name: &str,
) -> Result<()> {
    super::boxed_mutation::require_non_null_hash_receiver(ctx, array, name)?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable(name)?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    ensure_unique_hash_sort_source(ctx, array)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(array)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    super::values::emit_loaded_assoc_array_values(ctx, value_ty)?;
    ctx.store_result_value(array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
    Ok(())
}

/// Makes the operand `array` (a runtime-promoted hash) read as a packed list of its values.
///
/// The original pointer and the temporary list stay on the stack until
/// [`emit_restore_promoted_operand`] puts the original back and releases the list, so the
/// operand's own owner is never disturbed. The builtin lowered in between stores its result before
/// the restore runs.
pub(crate) fn emit_promoted_operand_as_temp_list(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(array)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    super::values::emit_loaded_assoc_array_values(ctx, value_ty)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    ctx.store_result_value(array)
}

/// Undoes [`emit_promoted_operand_as_temp_list`]: releases the temporary list and restores the
/// operand's original hash pointer.
pub(crate) fn emit_restore_promoted_operand(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, result_reg);
    ctx.store_result_value(array)
}

/// Sorts a Mixed-valued hash by relinking its chain and then renumbers the keys from zero.
///
/// `__rt_hash_asort`/`__rt_hash_arsort` order the insertion-order links in place: the entry
/// payloads, including tag-11 managed reference cells, never move and are never dereferenced
/// into the result. `__rt_hash_reindex_dense` then builds the dense `0..n-1` hash PHP returns
/// from `sort()`/`rsort()` by moving each entry under its new integer key; the emptied source
/// shell is released through the receiver's ordinary store-back, so ownership stays balanced.
fn lower_hash_link_reindex_sort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    let helper = match name {
        "sort" => "__rt_hash_asort",
        "rsort" => "__rt_hash_arsort",
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{other} reindexing sort over a hash"
            )))
        }
    };
    lower_hash_relink_reindex(ctx, inst, name, Some(helper))
}

/// Relinks a Mixed-valued hash in place, rebuilds it under dense keys, and releases the shell.
///
/// `relink_helper` is `Some(__rt_hash_asort/arsort)` for a sort, or `None` for the shuffle
/// helper (which also needs the random function pointers published). The table being replaced
/// is parked before the rebuild because the dense helper moves its entries and leaves an
/// emptied shell this call owns; publishing with a retiring store would drop it twice.
fn lower_hash_relink_reindex(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    relink_helper: Option<&str>,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    super::boxed_mutation::require_non_null_hash_receiver(ctx, array, name)?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable(name)?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    ensure_unique_hash_sort_source(ctx, array)?;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(array)?;
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_value_to_reg(array, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    match relink_helper {
        Some(helper) => {
            // The value sorter compares every live entry; refuse containers before the
            // merge mutates the chain, exactly like the packed Mixed sorter does.
            abi::emit_call_label(ctx.emitter, "__rt_hash_sort_require_scalars");
            ctx.load_value_to_reg(array, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
            abi::emit_call_label(ctx.emitter, helper);
        }
        None => {
            crate::codegen::random::publish_elephc_random_function_pointers(ctx.emitter);
            abi::emit_call_label(ctx.emitter, "__rt_hash_shuffle_links");
        }
    }
    // The dense rebuild reads its table from the integer result register on both targets;
    // the first-argument register is only the same register on AArch64.
    ctx.load_value_to_result(array)?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_reindex_dense");
    ctx.store_result_value(array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    store_if_result(ctx, inst)
}

/// Calls a mutating indexed-array sort helper after copy-on-write splitting.
pub(super) fn lower_indexed_array_sort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    int_helper: &str,
    str_helper: Option<&str>,
) -> Result<()> {
    let max_args = if matches!(name, "natsort" | "natcasesort") {
        1
    } else {
        2
    };
    ensure_arg_count_between(inst, name, 1, max_args)?;
    let array = expect_operand(inst, 0)?;
    if matches!(name, "sort" | "rsort")
        && ctx.value_php_type(array)?.codegen_repr() == PhpType::Mixed
    {
        return super::boxed_mutation::lower_boxed_array_sort(ctx, inst, array, name);
    }
    let elem_ty =
        indexed_sort_element_type(ctx.value_php_type(array)?, name, str_helper.is_some())?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable(name)?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    ensure_unique_sort_source(ctx, array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
        }
    }
    if elem_ty == PhpType::Float {
        // A float slot holds the value, not a pointer to it, so neither the integer helper
        // (which would compare the bit patterns) nor the string one can order it. The float
        // sorter follows PHP's comparison schedule and uses the shared scalar ordering.
        emit_float_slot_sort(ctx, name)?;
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            1,
        );
        return store_if_result(ctx, inst);
    }
    if elem_ty == PhpType::Mixed {
        // A boxed cell has no ordering of its own, so this is the slot permuter
        // driven by PHP's ordering table, the same one `<` and `<=>` use. The
        // array is already in the first argument register; the stable sorter
        // keeps float values arriving through declared array receivers coherent
        // with the homogeneous float path above.
        emit_mixed_slot_sort(ctx, name)?;
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            1,
        );
        return store_if_result(ctx, inst);
    }
    let helper = if elem_ty == PhpType::Str {
        str_helper.expect("string sort helper is required after validation")
    } else {
        int_helper
    };
    abi::emit_call_label(ctx.emitter, helper);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        1,
    );
    store_if_result(ctx, inst)
}

/// Calls the mutating shuffle helper for indexed arrays whose payload slots are pointer-sized.
pub(super) fn lower_indexed_array_shuffle(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "shuffle", 1)?;
    let array = expect_operand(inst, 0)?;
    if matches!(
        ctx.value_php_type(array)?.codegen_repr(),
        PhpType::AssocArray { .. }
    ) {
        return lower_hash_shuffle(ctx, inst, array);
    }
    eight_byte_indexed_array_element_type(ctx.value_php_type(array)?, "shuffle")?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable("shuffle")?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    ensure_unique_sort_source(ctx, array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
        }
    }
    crate::codegen::random::publish_elephc_random_function_pointers(ctx.emitter);
    abi::emit_call_label(ctx.emitter, "__rt_shuffle");
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        1,
    );
    store_if_result(ctx, inst)
}

/// Shuffles a hash-backed array by permuting its insertion-order chain and renumbering keys.
///
/// `__rt_hash_shuffle_links` moves only the `prev`/`next` links, so every entry payload and
/// managed reference cell stays in place; `__rt_hash_reindex_dense` then renumbers the keys
/// `0..n-1` in the new chain order and moves the entries into a fresh dense hash.
fn lower_hash_shuffle(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    _array: ValueId,
) -> Result<()> {
    lower_hash_relink_reindex(ctx, inst, "shuffle", None)
}

/// Calls the user-sort helper with a static comparator and optional late-static environment.
pub(super) fn lower_user_sort_static_callback(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 2)?;
    let array = expect_operand(inst, 0)?;
    let callback = expect_operand(inst, 1)?;
    let preserving_hash = hash_preserving_user_sort(ctx, array, name)?;
    let elem_ty = if preserving_hash {
        hash_user_sort_compared_type(ctx, array, name)?
    } else {
        user_sort_element_type(ctx.value_php_type(array)?, name)?
    };
    let sort_helper = if !preserving_hash {
        user_sort_runtime_label(&elem_ty)
    } else if name == "uksort" {
        "__rt_hash_uksort"
    } else {
        "__rt_hash_uasort"
    };
    let callback_arg_types = [elem_ty.clone(), elem_ty];
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    receiver.require_writable(name)?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    if preserving_hash {
        if !super::hash_sort_source_is_published_mixed_cell(ctx, array)? {
            ensure_unique_hash_sort_source(ctx, array)?;
        }
    } else {
        ensure_unique_sort_source(ctx, array)?;
    }
    // The comparator is user code: publish with the retain deferred until the helper is back,
    // so a throwing comparator leaves no retained reference behind.
    let retain_owed = receiver.store_back_value_before_callback(ctx, array)?;
    let callback_ty = ctx.value_php_type(callback)?.codegen_repr();
    let callback_owner = format!("{} callback", name);
    if callback_ty == PhpType::Callable && static_callback_operand_is_recoverable(ctx, callback) {
        let callback_binding = static_sort_callback_binding(
            ctx,
            callback,
            &callback_owner,
            Some(&callback_arg_types),
        )?;
        return lower_user_sort_with_static_callback_binding(
            ctx,
            inst,
            array,
            callback_binding,
            sort_helper,
            retain_owed,
            preserving_hash,
        );
    }
    match callback_ty {
        PhpType::Callable => {
            lower_descriptor_callback_runtime(
                ctx,
                callback,
                callback_arg_types.to_vec(),
                PhpType::Int,
                |ctx, wrapper_label, env_bytes| {
                    emit_user_sort_invocation(
                        ctx,
                        array,
                        wrapper_label,
                        env_bytes,
                        sort_helper,
                        preserving_hash,
                        retain_owed,
                    )
                },
            )?;
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                1,
            );
            store_if_result(ctx, inst)?;
            return Ok(());
        }
        PhpType::Mixed | PhpType::Union(_) => {
            // A callback of unknown type resolves at run time like the boxed `array_map` one:
            // a descriptor, or php's catchable TypeError naming the argument.
            let message: &'static str = match name {
                "uasort" => "uasort(): Argument #2 ($callback) must be a valid callback",
                "uksort" => "uksort(): Argument #2 ($callback) must be a valid callback",
                _ => "usort(): Argument #2 ($callback) must be a valid callback",
            };
            let wrapper_label = emit_descriptor_callback_wrapper(
                ctx, callback_arg_types.to_vec(), PhpType::Int,
            );
            crate::codegen::lower_inst::callables::emit_runtime_mixed_callable_descriptor_value_with_type_error(
                ctx, callback, name, message,
            )?;
            let result = abi::int_result_reg(ctx.emitter);
            let owner = abi::tertiary_scratch_reg(ctx.emitter);
            let env_bytes = reserve_descriptor_callback_env_from_reg(ctx, result);
            abi::emit_temporary_stack_address(ctx.emitter, owner, 0);
            abi::emit_push_call_operand_owner(ctx.emitter, owner, true);
            let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
            let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
            let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
            abi::emit_symbol_address(ctx.emitter, callback_arg_reg, &wrapper_label);
            ctx.load_value_to_reg(array, array_arg_reg)?;
            abi::emit_temporary_stack_address(ctx.emitter, env_arg_reg, abi::CALL_OPERAND_OWNER_RECORD_BYTES);
            abi::emit_call_label(ctx.emitter, sort_helper);
            if retain_owed {
                ctx.retain_receiver_after_callback(array)?;
            }
            abi::emit_pop_call_operand_owner(ctx.emitter);
            abi::emit_load_temporary_stack_slot(ctx.emitter, result, 0);
            callable_descriptor::emit_release_current_descriptor(ctx.emitter);
            abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
            abi::emit_load_int_immediate(ctx.emitter, result, 1);
            store_if_result(ctx, inst)?;
            return Ok(());
        }
        PhpType::Str => {
            lower_runtime_string_descriptor_callback(
                ctx,
                callback,
                Some(&PhpType::Array(Box::new(callback_arg_types[0].clone()))),
                callback_arg_types.to_vec(),
                PhpType::Int,
                super::super::instruction_strict_php_profile(inst),
                name,
                |ctx, wrapper_label, env_bytes| {
                    emit_user_sort_invocation(
                        ctx,
                        array,
                        wrapper_label,
                        env_bytes,
                        sort_helper,
                        preserving_hash,
                        retain_owed,
                    )
                },
            )?;
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                1,
            );
            store_if_result(ctx, inst)?;
            return Ok(());
        }
        _ => {}
    }
    let callback_binding = static_sort_callback_binding(
        ctx,
        callback,
        &callback_owner,
        Some(&callback_arg_types),
    )?;
    lower_user_sort_with_static_callback_binding(
        ctx,
        inst,
        array,
        callback_binding,
        sort_helper,
        retain_owed,
        preserving_hash,
    )
}

/// Reports whether `uasort` or `uksort` should relink a hash instead of permuting packed slots.
fn hash_preserving_user_sort(
    ctx: &FunctionContext<'_>,
    array: ValueId,
    name: &str,
) -> Result<bool> {
    if !matches!(name, "uasort" | "uksort") {
        return Ok(false);
    }
    Ok(matches!(
        ctx.value_php_type(array)?.codegen_repr(),
        PhpType::AssocArray { .. }
    ))
}

/// Returns the type the user comparator receives for a hash-preserving sort.
///
/// `uksort` compares integer keys. `uasort` compares 8-byte value payloads. String keys and
/// string values stay unsupported: the comparator ABI for those is two registers per operand.
fn hash_user_sort_compared_type(
    ctx: &FunctionContext<'_>,
    array: ValueId,
    name: &str,
) -> Result<PhpType> {
    let PhpType::AssocArray { key, value } = ctx.value_php_type(array)?.codegen_repr() else {
        return Err(CodegenIrError::unsupported(format!(
            "{name} hash sort requires an associative array"
        )));
    };
    let compared = if name == "uksort" {
        key.codegen_repr()
    } else {
        value.codegen_repr()
    };
    if matches!(
        compared,
        PhpType::Int
            | PhpType::Bool
            | PhpType::Mixed
            | PhpType::Object(_)
            | PhpType::Void
            | PhpType::Never
    ) {
        return Ok(compared);
    }
    Err(CodegenIrError::unsupported(format!(
        "{name} for PHP type {:?}",
        ctx.value_php_type(array)?
    )))
}

/// Calls a user-sort runtime with the callback, receiver, and optional capture environment.
///
/// Indexed helpers take `(callback, array, env)`. Hash helpers take `(array, callback, env)`
/// because the shared link sorter already owns the first argument as the table.
fn emit_user_sort_invocation(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    wrapper_label: &str,
    env_bytes: usize,
    sort_helper: &str,
    preserving_hash: bool,
    retain_owed: bool,
) -> Result<()> {
    let callback_reg = abi::int_arg_reg_name(ctx.emitter.target, if preserving_hash { 1 } else { 0 });
    let array_reg = abi::int_arg_reg_name(ctx.emitter.target, if preserving_hash { 0 } else { 1 });
    let env_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    if preserving_hash {
        ctx.load_value_to_reg(array, array_reg)?;
        abi::emit_symbol_address(ctx.emitter, callback_reg, wrapper_label);
    } else {
        abi::emit_symbol_address(ctx.emitter, callback_reg, wrapper_label);
        ctx.load_value_to_reg(array, array_reg)?;
    }
    load_static_callback_env_arg(ctx, env_reg, env_bytes);
    abi::emit_call_label(ctx.emitter, sort_helper);
    if retain_owed {
        ctx.retain_receiver_after_callback(array)?;
    }
    Ok(())
}

/// Calls the user-sort runtime with a statically recovered callback binding.
///
/// `sort_helper` selects the slot permuter matching the receiver's element
/// width: `__rt_usort` for 8-byte payload slots, `__rt_usort_str` for the
/// 16-byte `[ptr][len]` string descriptors. `retain_owed` is the deferred retain of
/// `ReceiverPlace::store_back_value_before_callback`, emitted once the helper — and so the
/// comparator — has returned.
pub(super) fn lower_user_sort_with_static_callback_binding(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    callback_binding: StaticSortCallbackBinding,
    sort_helper: &str,
    retain_owed: bool,
    preserving_hash: bool,
) -> Result<()> {
    let callback_label = sort_callback_label_returning_int(ctx, &callback_binding)?;
    let env_bytes = reserve_static_callback_env(ctx, callback_binding.env_source)?;
    emit_user_sort_invocation(
        ctx,
        array,
        &callback_label,
        env_bytes,
        sort_helper,
        preserving_hash,
        retain_owed,
    )?;
    if env_bytes != 0 {
        abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
    }
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        1,
    );
    store_if_result(ctx, inst)
}

/// Returns a callback label whose runtime ABI produces an integer comparison result.
pub(super) fn sort_callback_label_returning_int(
    ctx: &mut FunctionContext<'_>,
    callback_binding: &StaticSortCallbackBinding,
) -> Result<String> {
    match callback_binding.return_ty.codegen_repr() {
        PhpType::Int | PhpType::Bool => Ok(callback_binding.label.clone()),
        PhpType::Mixed | PhpType::Union(_) => {
            Ok(emit_sort_callback_mixed_return_int_adapter(ctx, &callback_binding.label))
        }
        other => Err(CodegenIrError::unsupported(format!(
            "user sort callback return PHP type {:?}",
            other
        ))),
    }
}

/// Emits a sort callback adapter that casts an owned Mixed return value to int.
pub(super) fn emit_sort_callback_mixed_return_int_adapter(
    ctx: &mut FunctionContext<'_>,
    inner_label: &str,
) -> String {
    let wrapper_label = ctx.next_label("sort_callback_mixed_return_int");
    let done_label = ctx.next_label("sort_callback_after_mixed_return_int");
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&wrapper_label);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // reserve wrapper spill space for the runtime sort return address
            ctx.emitter.instruction("str x30, [sp, #8]");                       // preserve the runtime sort return address across nested callback work
            abi::emit_call_label(ctx.emitter, inner_label);
            emit_owned_mixed_result_cast_to_int(ctx);
            ctx.emitter.instruction("ldr x30, [sp, #8]");                       // restore the runtime sort return address after result coercion
            ctx.emitter.instruction("add sp, sp, #16");                         // release wrapper spill space before returning to the sort helper
            ctx.emitter.instruction("ret");                                     // return the integer comparator result to the sort helper
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rbp");                                // preserve the runtime sort frame pointer across nested callback work
            ctx.emitter.instruction("mov rbp, rsp");                            // establish an aligned frame for nested runtime calls
            abi::emit_call_label(ctx.emitter, inner_label);
            emit_owned_mixed_result_cast_to_int(ctx);
            ctx.emitter.instruction("pop rbp");                                 // restore the runtime sort frame pointer before returning
            ctx.emitter.instruction("ret");                                     // return the integer comparator result to the sort helper
        }
    }
    ctx.emitter.label(&done_label);
    wrapper_label
}

/// Casts the current owned Mixed result to int and releases the consumed Mixed cell.
pub(super) fn emit_owned_mixed_result_cast_to_int(ctx: &mut FunctionContext<'_>) {
    move_sort_callback_int_result_to_first_arg(ctx);
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_push_reg(ctx.emitter, arg_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("str x0, [sp, #16]");                       // save the coerced integer above the saved Mixed pointer
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");           // save the coerced integer above the saved Mixed pointer
        }
    }
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, result_reg);
}

/// Moves the integer result register into the first argument register when required.
pub(super) fn move_sort_callback_int_result_to_first_arg(ctx: &mut FunctionContext<'_>) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    if result_reg == arg_reg {
        return;
    }
    ctx.emitter.instruction(&format!("mov {}, {}", arg_reg, result_reg));       // move the callback result into the runtime cast argument register
}

/// Calls the key-sort helper for array-like values.
/// Direction of a PHP key sort (`ksort` versus `krsort`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum KeySortOrder {
    /// Ascending key order, as produced by `ksort()`.
    Ascending,
    /// Descending key order, as produced by `krsort()`.
    Descending,
}

/// Lowers `ksort()` / `krsort()` for every receiver shape the backend can represent.
///
/// Hash-backed associative arrays are reordered by `__rt_hash_ksort` / `__rt_hash_krsort`,
/// which relink the table's insertion-order chain and therefore keep each key attached to
/// its own value. An indexed array stores its keys implicitly as slot positions `0..n-1`,
/// which are already in ascending key order, so `ksort()` on one is a genuine no-op, as is
/// either sort over a statically empty indexed array. EIR argument lowering promotes a
/// non-empty packed receiver to an integer-keyed hash before `krsort()` reaches this layer.
pub(super) fn lower_array_key_sort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    order: KeySortOrder,
) -> Result<()> {
    ensure_arg_count_between(inst, name, 1, 2)?;
    let array = expect_operand(inst, 0)?;
    let flags = match inst.operands.get(1) {
        Some(flags) => super::HashSortFlags::Value(*flags),
        None => super::HashSortFlags::Regular,
    };
    match ctx.value_php_type(array)?.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => super::boxed_mutation::lower_boxed_array_key_sort(
            ctx, inst, array, name, order, flags,
        ),
        PhpType::AssocArray { .. } => {
            let helper = match order {
                KeySortOrder::Ascending => "__rt_hash_ksort",
                KeySortOrder::Descending => "__rt_hash_krsort",
            };
            lower_hash_link_sort_with_flags(ctx, inst, helper, flags)
        }
        // `array<mixed>` promises no storage shape: a keyed write whose key is only known at run
        // time (`$g[$name] = $c` over a bare `array` parameter's keys) promotes the list to a
        // hash in place while the static type stays `array<mixed>`. Answering "already sorted"
        // from the static type left symfony/console's `list` in registration order. The storage
        // decides: a hash is sorted like any other, a real list keeps the no-op.
        PhpType::Array(elem)
            if order == KeySortOrder::Ascending && elem.codegen_repr() == PhpType::Mixed =>
        {
            lower_gradual_list_key_sort(ctx, inst, array, flags)
        }
        PhpType::Array(elem)
            if order == KeySortOrder::Ascending
                || matches!(elem.codegen_repr(), PhpType::Never | PhpType::Void) =>
        {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                1,
            );
            store_if_result(ctx, inst)
        }
        PhpType::Array(elem) => Err(CodegenIrError::unsupported(format!(
            "{} for indexed array<{:?}>: an indexed array stores its keys as slot \
             positions 0..n-1, so descending key order has no representation; convert the \
             receiver to an associative array (for example with array_reverse($a, true)) \
             before sorting it by key",
            name, elem
        ))),
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            name, other
        ))),
    }
}

/// Sorts raw float slots with PHP's stable comparison schedule, including NAN placement.
fn emit_float_slot_sort(ctx: &mut FunctionContext<'_>, name: &str) -> Result<()> {
    let descending = match name {
        "sort" => 0,
        "rsort" => 1,
        other => return Err(CodegenIrError::unsupported(format!(
            "{other} over indexed-array elements of PHP type Float"
        ))),
    };
    let direction_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_int_immediate(ctx.emitter, direction_reg, descending);
    abi::emit_call_label(ctx.emitter, "__rt_sort_float");
    Ok(())
}

/// Ascending key sort of an `array<mixed>` value, dispatched on its runtime storage.
fn lower_gradual_list_key_sort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    flags: super::HashSortFlags,
) -> Result<()> {
    let list = ctx.next_label("ksort_gradual_list");
    let done = ctx.next_label("ksort_gradual_done");
    let arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, arg)?;
    // `__rt_heap_kind` probes the pointer in the integer RESULT register (`rax` on x86_64), not
    // in the first argument register.
    abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), arg);
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #3");                              // heap kind 3 is associative hash storage
            ctx.emitter.instruction(&format!("b.ne {}", list));                 // a real list is already in key order
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 3");                              // heap kind 3 is associative hash storage
            ctx.emitter.instruction(&format!("jne {}", list));                  // a real list is already in key order
        }
    }
    lower_hash_link_sort_with_flags(ctx, inst, "__rt_hash_ksort", flags)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&list);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    store_if_result(ctx, inst)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Sorts an indexed array of boxed `Mixed` cells through `__rt_usort`, with the same stable PHP
/// schedule as raw float slots.
///
/// The comparator is a runtime callback rather than a user function, so no
/// capture environment is passed and `__rt_usort` keeps its two-argument path.
/// A runtime guard first rejects container, object, resource, and callable tags,
/// whose PHP ordering is not implemented by the shared comparator.
pub(super) fn emit_mixed_slot_sort(ctx: &mut FunctionContext<'_>, name: &str) -> Result<()> {
    let descending = match name {
        "sort" => 0,
        "rsort" => 1,
        other => return Err(CodegenIrError::unsupported(format!(
            "{other} over indexed-array elements of PHP type Mixed"
        ))),
    };
    abi::emit_call_label(ctx.emitter, "__rt_mixed_sort_require_scalars");
    let array_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, array_reg, result_reg);
    let direction_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_int_immediate(ctx.emitter, direction_reg, descending);
    abi::emit_call_label(ctx.emitter, "__rt_sort_mixed");
    Ok(())
}

/// Returns the indexed-array element type accepted by the selected sort helper.
///
/// `Mixed` and `Float` are accepted wherever strings are, because those are the sorts that
/// reach the shared `__rt_php_compare` ordering: `Mixed` uses `__rt_sort_mixed` after a runtime
/// scalar guard, while raw floats use `__rt_sort_float`. Both use PHP's comparison schedule
/// for NAN placement and the comparator used by `<` and `<=>`. A float needs that route because its slot holds the value
/// itself rather than a pointer, so neither the integer nor the string helper can order it.
/// The sorts that pass `allow_strings = false` (`asort`, `natsort`, etc.) keep refusing both
/// because they have no comparator to hand a slot to, and a loud refusal is the right answer
/// until they do.
pub(super) fn indexed_sort_element_type(ty: PhpType, name: &str, allow_strings: bool) -> Result<PhpType> {
    match ty.codegen_repr() {
        PhpType::Array(elem) => {
            let elem = elem.codegen_repr();
            if matches!(elem, PhpType::Int | PhpType::Void | PhpType::Never)
                || (allow_strings && matches!(elem, PhpType::Str | PhpType::Mixed | PhpType::Float))
            {
                return Ok(elem);
            }
            Err(CodegenIrError::unsupported(format!(
                "{} indexed-array element PHP type {:?}",
                name, elem
            )))
        }
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            name, other
        ))),
    }
}

/// Returns the indexed-array element type accepted by a user-comparator sort.
///
/// User-comparator sorts (`usort`/`uasort`/`uksort`) permute existing
/// pointer-sized slots through `__rt_usort`, so integer and object/refcounted
/// handles and boxed `Mixed` cells (each a single 8-byte payload) are sortable;
/// the comparator decides the ordering and receives each element through an ABI
/// adapter when the runtime slot type differs from its declared parameters.
/// String elements are 16-byte `[ptr][len]` descriptors, so they are routed to
/// the dedicated `__rt_usort_str` slot permuter instead; only `usort` accepts
/// them because it is the sort that renumbers keys, which an indexed array
/// without key storage can represent exactly.
pub(super) fn user_sort_element_type(ty: PhpType, name: &str) -> Result<PhpType> {
    match ty.codegen_repr() {
        PhpType::Array(elem) => {
            let elem = elem.codegen_repr();
            if matches!(
                elem,
                PhpType::Int
                    | PhpType::Void
                    | PhpType::Never
                    | PhpType::Mixed
                    | PhpType::Object(_)
                    // A list of rows (`usort($serviceTags, fn (array $a, array $b) => ...)`,
                    // doctrine-bundle's `EntityListenerPass`, psysh's `FuzzyMatcher`) holds one
                    // refcounted container pointer per slot, which the permuter moves exactly
                    // like an object handle.
                    | PhpType::AssocArray { .. }
                    | PhpType::Array(_)
            ) || (elem == PhpType::Str && name == "usort")
            {
                return Ok(elem);
            }
            Err(CodegenIrError::unsupported(format!(
                "{} indexed-array element PHP type {:?}",
                name, elem
            )))
        }
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            name, other
        ))),
    }
}


/// Returns the user-sort runtime helper matching an indexed array's slot width.
///
/// String elements occupy 16-byte `[ptr][len]` slots and must be permuted by
/// `__rt_usort_str`; every other supported element kind is a single 8-byte
/// payload handled by `__rt_usort`.
fn user_sort_runtime_label(elem_ty: &PhpType) -> &'static str {
    if elem_ty.codegen_repr() == PhpType::Str {
        "__rt_usort_str"
    } else {
        "__rt_usort"
    }
}

/// Splits a shared indexed array before a sort helper mutates its slots in place.
pub(super) fn ensure_unique_sort_source(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    ctx.store_result_value(array)
}

/// Splits a shared hash table before a sort helper relinks its iteration order in place.
pub(super) fn ensure_unique_hash_sort_source(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, array_arg_reg)?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_ensure_unique");
    ctx.store_result_value(array)
}

/// Leaves the same `[original, list]` pair as [`emit_promoted_operand_as_temp_list`] for an
/// operand that is already a packed list: the list is the original itself, retained once so
/// [`emit_restore_promoted_operand`] can release it unconditionally.
pub(crate) fn emit_retained_operand_pair(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(array)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
    abi::emit_push_reg(ctx.emitter, result_reg);
    Ok(())
}
