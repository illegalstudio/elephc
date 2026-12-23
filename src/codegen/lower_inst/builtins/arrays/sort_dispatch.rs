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
    super::super::ensure_arg_count(inst, name, 1)?;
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
    } else if name == "uksort" && elem_ty == PhpType::Mixed {
        // Mixed keys are integers and strings side by side: the runtime boxes each one.
        "__rt_hash_uksort_boxed"
    } else if name == "uksort" {
        "__rt_hash_uksort"
    } else {
        "__rt_hash_uasort"
    };
    let callback_arg_types = [elem_ty.clone(), elem_ty.clone()];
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
    // The idiomatic `usort($a, fn($x, $y) => $x <=> $y)` on an `array<int>` is exactly
    // `sort($a)`: both renumber keys, both are stable, and `<=>` on integers is the same
    // numeric order the raw integer sorter implements. Recognizing the whole comparator body
    // keeps the common case on the allocation-free native sorter instead of boxing two cells
    // per comparison.
    if name == "usort"
        && callback_ty == PhpType::Callable
        && sort_helper == "__rt_usort"
        && elem_ty.codegen_repr() == PhpType::Int
    {
        if let Some(direction) = direct_spaceship_sort_direction(ctx, callback)? {
            let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
            ctx.load_value_to_reg(array, array_arg_reg)?;
            let sort_label = match direction {
                SpaceshipSortDirection::Ascending => "__rt_sort_int",
                SpaceshipSortDirection::Descending => "__rt_rsort_int",
            };
            abi::emit_call_label(ctx.emitter, sort_label);
            if retain_owed {
                ctx.retain_receiver_after_callback(array)?;
            }
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                1,
            );
            store_if_result(ctx, inst)?;
            return Ok(());
        }
    }
    // `usort()` on 8-byte slots can call a capture-free closure entry directly. The descriptor
    // path boxes both operands into a temporary argument array and installs an exception
    // boundary for every comparison; a direct wrapper only boxes the raw operands whose
    // parameter is declared `mixed`.
    if name == "usort" && callback_ty == PhpType::Callable && sort_helper == "__rt_usort" {
        if let Some(wrapper_label) = try_emit_direct_sort_closure(ctx, callback, &elem_ty)? {
            let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
            let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
            let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
            abi::emit_symbol_address(ctx.emitter, callback_arg_reg, &wrapper_label);
            ctx.load_value_to_reg(array, array_arg_reg)?;
            abi::emit_load_int_immediate(ctx.emitter, env_arg_reg, 0);
            abi::emit_call_label(ctx.emitter, sort_helper);
            if retain_owed {
                ctx.retain_receiver_after_callback(array)?;
            }
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                1,
            );
            store_if_result(ctx, inst)?;
            return Ok(());
        }
    }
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
/// `uksort` compares integer keys raw, or `mixed` keys (integers and strings side by side) as
/// boxed cells through `__rt_hash_uksort_boxed`. `uasort` compares 8-byte value payloads.
/// Statically string keys and string values stay unsupported: the comparator ABI for those is
/// two registers per operand.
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

/// Direction of a capture-free `fn($a, $b) => $a <=> $b` comparator.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SpaceshipSortDirection {
    Ascending,
    Descending,
}

/// Returns the direction when a capture-free comparator is exactly `$a <=> $b` (or reversed).
fn direct_spaceship_sort_direction(
    ctx: &FunctionContext<'_>,
    callback: ValueId,
) -> Result<Option<SpaceshipSortDirection>> {
    let Some(closure) = super::map_dispatch::capture_free_closure(ctx, callback)? else {
        return Ok(None);
    };
    Ok(spaceship_closure_direction(closure))
}

/// Recognizes a closure whose whole body is a spaceship of its two parameters.
///
/// Only operations that move or clone the parameters around the comparison are admitted, so the
/// closure cannot run user code, warn, write globals, or produce output. The caller still
/// restricts the substitution to integer elements, where numeric `<=>` is the raw order.
fn spaceship_closure_direction(
    closure: &crate::ir::Function,
) -> Option<SpaceshipSortDirection> {
    if closure.params.len() != 2
        || closure
            .params
            .iter()
            .any(|param| param.by_ref || param.variadic)
    {
        return None;
    }
    let entry = closure.block(closure.entry)?;
    let crate::ir::Terminator::Return {
        value: Some(returned),
    } = entry.terminator.as_ref()?
    else {
        return None;
    };
    let mut spaceship = None;
    for instruction in &closure.instructions {
        match instruction.op {
            crate::ir::Op::Spaceship => {
                if spaceship.is_some() {
                    return None;
                }
                spaceship = Some(instruction);
            }
            crate::ir::Op::LoadLocal
            | crate::ir::Op::StoreLocal
            | crate::ir::Op::ReleaseLocalSlot
            | crate::ir::Op::Acquire
            | crate::ir::Op::Release
            | crate::ir::Op::Move
            | crate::ir::Op::Borrow
            | crate::ir::Op::EnsureOwned
            | crate::ir::Op::MixedClone
            | crate::ir::Op::Nop
            | crate::ir::Op::ConcatReset => {}
            _ => return None,
        }
    }
    let spaceship = spaceship?;
    if spaceship.result != Some(*returned) || spaceship.operands.len() != 2 {
        return None;
    }
    let left = closure_value_param(closure, spaceship.operands[0], 0)?;
    let right = closure_value_param(closure, spaceship.operands[1], 0)?;
    match (left, right) {
        (0, 1) => Some(SpaceshipSortDirection::Ascending),
        (1, 0) => Some(SpaceshipSortDirection::Descending),
        _ => None,
    }
}

/// Traces a closure value back to the parameter slot it reads through ownership wrappers.
fn closure_value_param(
    closure: &crate::ir::Function,
    value: ValueId,
    depth: usize,
) -> Option<usize> {
    if depth > 8 {
        return None;
    }
    let crate::ir::ValueDef::Instruction { block, index, inst } = closure.value(value)?.def else {
        return None;
    };
    let instruction = closure.instruction(inst)?;
    match instruction.op {
        crate::ir::Op::Acquire
        | crate::ir::Op::Move
        | crate::ir::Op::Borrow
        | crate::ir::Op::EnsureOwned
        | crate::ir::Op::MixedClone
            if instruction.operands.len() == 1 =>
        {
            closure_value_param(closure, instruction.operands[0], depth + 1)
        }
        crate::ir::Op::LoadLocal => {
            let Some(crate::ir::Immediate::LocalSlot(slot)) = instruction.immediate else {
                return None;
            };
            let slot_index = slot.as_raw() as usize;
            // Parameters occupy the leading local slots of a closure body.
            if slot_index < closure.params.len() {
                return Some(slot_index);
            }
            let stored = closure_block_store(closure, block, index, slot)?;
            closure_value_param(closure, stored, depth + 1)
        }
        _ => None,
    }
}

/// Resolves the last store to a non-parameter local before a load in the same closure block.
fn closure_block_store(
    closure: &crate::ir::Function,
    block: crate::ir::BlockId,
    load_index: u32,
    slot: crate::ir::LocalSlotId,
) -> Option<ValueId> {
    let block = closure.block(block)?;
    for inst_id in block
        .instructions
        .iter()
        .take(load_index as usize)
        .rev()
    {
        let instruction = closure.instruction(*inst_id)?;
        let Some(crate::ir::Immediate::LocalSlot(candidate)) = instruction.immediate else {
            continue;
        };
        if candidate != slot {
            continue;
        }
        match instruction.op {
            crate::ir::Op::StoreLocal => return instruction.operands.first().copied(),
            crate::ir::Op::LoadLocal | crate::ir::Op::ReleaseLocalSlot => continue,
            _ => return None,
        }
    }
    None
}

/// Emits a direct comparator wrapper for a capture-free closure used by `usort()`.
///
/// The generic descriptor path boxes both operands into a temporary argument array and routes
/// every comparison through `__rt_callable_invoke_owned_args`, which installs an exception
/// boundary before the closure runs. A capture-free closure needs none of that: this wrapper
/// boxes only the operands whose parameter is declared `mixed`, calls the closure entry
/// directly, and casts a `mixed` result to the integer the sort helper reads.
fn try_emit_direct_sort_closure(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
    elem_ty: &PhpType,
) -> Result<Option<String>> {
    let element = elem_ty.codegen_repr();
    if !matches!(
        element,
        PhpType::Int | PhpType::Bool | PhpType::Mixed | PhpType::Object(_)
    ) {
        return Ok(None);
    }
    let Some(closure) = super::map_dispatch::capture_free_closure(ctx, callback)? else {
        return Ok(None);
    };
    if closure.params.len() != 2
        || closure.flags.is_generator
        || closure.flags.is_fiber_wrapper
        || closure.flags.by_ref_return
    {
        return Ok(None);
    }
    let mut boxed = [false, false];
    let mut mixed_params = [false, false];
    for (index, param) in closure.params.iter().enumerate() {
        if param.by_ref || param.variadic {
            return Ok(None);
        }
        let declared = param.php_type.codegen_repr();
        if declared == PhpType::Mixed || matches!(declared, PhpType::Union(_)) {
            mixed_params[index] = true;
        }
        if declared == element {
            continue;
        }
        if declared == PhpType::Mixed || matches!(declared, PhpType::Union(_)) {
            boxed[index] = true;
            continue;
        }
        // The descriptor path owns every coercion and TypeError for a declared scalar
        // parameter; this wrapper only adapts raw slots to `mixed`.
        return Ok(None);
    }
    // A pure `$a <=> $b` comparator over boxed `mixed` slots can call the runtime slot
    // comparator directly: the arguments are already the cells it unboxes, so neither a
    // closure call nor a boxing step is needed, and containers/objects keep PHP's ordering.
    if element == PhpType::Mixed && mixed_params == [true, true] {
        if let Some(direction) = spaceship_closure_direction(closure) {
            return Ok(Some(emit_mixed_spaceship_comparator_wrapper(
                ctx, direction,
            )));
        }
    }
    let return_ty = closure.return_php_type.codegen_repr();
    if !matches!(
        return_ty,
        PhpType::Int | PhpType::Bool | PhpType::Mixed | PhpType::Union(_)
    ) {
        return Ok(None);
    }
    let symbol = crate::names::function_symbol(&closure.name);
    Ok(Some(emit_direct_sort_closure_wrapper(
        ctx, &symbol, &element, boxed, &return_ty,
    )))
}

/// Emits a comparator wrapper that delegates a pure `$a <=> $b` body to the runtime slot
/// comparator over two boxed `mixed` cells.
///
/// `__rt_php_compare_slots` is the same ordering `<` and `<=>` use, so containers, objects,
/// `NAN`, and mixed scalar comparisons keep PHP's exact answer without boxing or calling the
/// closure. The descending form swaps the operands instead of negating the result, which also
/// keeps PHP's `NAN` behavior (`$b <=> $a` is not always `-($a <=> $b)`).
fn emit_mixed_spaceship_comparator_wrapper(
    ctx: &mut FunctionContext<'_>,
    direction: SpaceshipSortDirection,
) -> String {
    let label = ctx.next_global_label("usort_mixed_spaceship");
    let scope = ctx.emitter.begin_out_of_line();
    ctx.emitter.blank();
    ctx.emitter.comment(&format!("direct usort mixed comparator wrapper: {label}"));
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.raw(".align 2"),
        Arch::X86_64 => ctx.emitter.raw(".align 16"),
    }
    ctx.emitter.label_global(&label);
    match (ctx.emitter.target.arch, direction) {
        (Arch::AArch64, SpaceshipSortDirection::Ascending) => {
            ctx.emitter.instruction("b __rt_php_compare_slots");                // compare a (x0) with b (x1)
        }
        (Arch::AArch64, SpaceshipSortDirection::Descending) => {
            ctx.emitter.instruction("mov x9, x0");                              // save a while b becomes the left operand
            ctx.emitter.instruction("mov x0, x1");                              // left operand = b
            ctx.emitter.instruction("mov x1, x9");                              // right operand = a
            ctx.emitter.instruction("b __rt_php_compare_slots");                // return b <=> a
        }
        (Arch::X86_64, SpaceshipSortDirection::Ascending) => {
            ctx.emitter.instruction("jmp __rt_php_compare_slots");              // compare a (rdi) with b (rsi)
        }
        (Arch::X86_64, SpaceshipSortDirection::Descending) => {
            ctx.emitter.instruction("mov rax, rdi");                            // save a while b becomes the left operand
            ctx.emitter.instruction("mov rdi, rsi");                            // left operand = b
            ctx.emitter.instruction("mov rsi, rax");                            // right operand = a
            ctx.emitter.instruction("jmp __rt_php_compare_slots");              // return b <=> a
        }
    }
    ctx.emitter.end_out_of_line(scope);
    label
}

/// Emits one out-of-line comparator wrapper that calls a closure entry point directly.
///
/// Incoming ABI: two raw element slots (`x0`/`x1`, `rdi`/`rsi`). Outgoing ABI: the same two
/// values in the closure's parameter registers, with a boxed `mixed` cell only where the
/// parameter is declared `mixed`. The result is the integer comparison the sort helper reads.
fn emit_direct_sort_closure_wrapper(
    ctx: &mut FunctionContext<'_>,
    closure_symbol: &str,
    element: &PhpType,
    boxed: [bool; 2],
    return_ty: &PhpType,
) -> String {
    let label = ctx.next_global_label("usort_direct_closure");
    let mixed_return = matches!(return_ty, PhpType::Mixed | PhpType::Union(_));
    let scope = ctx.emitter.begin_out_of_line();
    ctx.emitter.blank();
    ctx.emitter.comment(&format!("direct usort comparator wrapper: {label}"));
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.raw(".align 2"),
        Arch::X86_64 => ctx.emitter.raw(".align 16"),
    }
    ctx.emitter.label_global(&label);
    if !boxed[0] && !boxed[1] && !mixed_return {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("b {closure_symbol}"));        // tail-call a comparator whose raw parameter and integer result already match
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("jmp {closure_symbol}"));      // tail-call a comparator whose raw parameter and integer result already match
            }
        }
        ctx.emitter.end_out_of_line(scope);
        return label;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #64");                         // reserve the raw operands, boxed arguments, and result slots
            ctx.emitter.instruction("stp x29, x30, [sp, #48]");                 // preserve the wrapper return address across the closure and boxing calls
            ctx.emitter.instruction("add x29, sp, #48");                        // establish a stable wrapper frame
            ctx.emitter.instruction("str x0, [x29, #-48]");                     // save the first raw comparator operand
            ctx.emitter.instruction("str x1, [x29, #-40]");                     // save the second raw comparator operand
            if boxed[0] {
                ctx.emitter.instruction("ldr x0, [x29, #-48]");                 // reload the first operand for boxing
                super::map_dispatch::box_direct_closure_argument(ctx.emitter, element);
                ctx.emitter.instruction("str x0, [x29, #-32]");                 // keep the owned first argument box in its cleanup slot
                ctx.emitter.instruction("add x11, x29, #-32");                  // address the first owner slot for the exception unwinder
                abi::emit_push_call_operand_owner(ctx.emitter, "x11", false);
            }
            if boxed[1] {
                ctx.emitter.instruction("ldr x0, [x29, #-40]");                 // reload the second operand for boxing
                super::map_dispatch::box_direct_closure_argument(ctx.emitter, element);
                ctx.emitter.instruction("str x0, [x29, #-24]");                 // keep the owned second argument box in its cleanup slot
                ctx.emitter.instruction("add x11, x29, #-24");                  // address the second owner slot for the exception unwinder
                abi::emit_push_call_operand_owner(ctx.emitter, "x11", false);
            }
            if boxed[0] {
                ctx.emitter.instruction("ldr x0, [x29, #-32]");                 // pass the boxed first comparator operand
            } else {
                ctx.emitter.instruction("ldr x0, [x29, #-48]");                 // pass the raw first comparator operand
            }
            if boxed[1] {
                ctx.emitter.instruction("ldr x1, [x29, #-24]");                 // pass the boxed second comparator operand
            } else {
                ctx.emitter.instruction("ldr x1, [x29, #-40]");                 // pass the raw second comparator operand
            }
            ctx.emitter.instruction(&format!("bl {closure_symbol}"));           // invoke the closure body directly
            ctx.emitter.instruction("str x0, [x29, #-16]");                     // keep the owned closure result
            if mixed_return {
                ctx.emitter.instruction("ldr x0, [x29, #-16]");                 // reload the boxed closure result
                ctx.emitter.instruction("bl __rt_mixed_cast_int");              // convert the PHP comparison result to the integer the helper reads
            }
            ctx.emitter.instruction("str x0, [x29, #-8]");                      // keep the integer comparison result
            if mixed_return {
                ctx.emitter.instruction("ldr x9, [x29, #-16]");                 // load the closure result before clearing its slot
                ctx.emitter.instruction("str xzr, [x29, #-16]");                // clear the slot so a throwing release cannot free it twice
                ctx.emitter.instruction("mov x0, x9");                          // pass the closure result box to the release helper
                ctx.emitter.instruction("bl __rt_decref_mixed");                // retire the closure result box
            }
            if boxed[0] {
                ctx.emitter.instruction("ldr x9, [x29, #-32]");                 // load the first argument box before clearing its cleanup slot
                ctx.emitter.instruction("str xzr, [x29, #-32]");                // clear the slot so a throwing release cannot free it twice
                ctx.emitter.instruction("mov x0, x9");                          // pass the first argument box to the release helper
                ctx.emitter.instruction("bl __rt_decref_mixed");                // retire the first temporary argument box
            }
            if boxed[1] {
                ctx.emitter.instruction("ldr x9, [x29, #-24]");                 // load the second argument box before clearing its cleanup slot
                ctx.emitter.instruction("str xzr, [x29, #-24]");                // clear the slot so a throwing release cannot free it twice
                ctx.emitter.instruction("mov x0, x9");                          // pass the second argument box to the release helper
                ctx.emitter.instruction("bl __rt_decref_mixed");                // retire the second temporary argument box
            }
            if boxed[1] {
                abi::emit_pop_call_operand_owner(ctx.emitter);
            }
            if boxed[0] {
                abi::emit_pop_call_operand_owner(ctx.emitter);
            }
            ctx.emitter.instruction("ldr x0, [x29, #-8]");                      // return the integer comparison result to the sort helper
            ctx.emitter.instruction("ldp x29, x30, [sp, #48]");                 // restore the wrapper return address
            ctx.emitter.instruction("add sp, sp, #64");                         // release the wrapper frame
            ctx.emitter.instruction("ret");                                     // return the comparison result
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rbp");                                // preserve the wrapper return address across the closure and boxing calls
            ctx.emitter.instruction("mov rbp, rsp");                            // establish a stable wrapper frame
            ctx.emitter.instruction("sub rsp, 64");                             // reserve the raw operands, boxed arguments, and result slots
            ctx.emitter.instruction("mov QWORD PTR [rbp - 8], rdi");            // save the first raw comparator operand
            ctx.emitter.instruction("mov QWORD PTR [rbp - 16], rsi");           // save the second raw comparator operand
            if boxed[0] {
                ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 8]");        // reload the first operand for boxing
                super::map_dispatch::box_direct_closure_argument(ctx.emitter, element);
                ctx.emitter.instruction("mov QWORD PTR [rbp - 24], rax");       // keep the owned first argument box in its cleanup slot
                ctx.emitter.instruction("lea r11, [rbp - 24]");                 // address the first owner slot for the exception unwinder
                abi::emit_push_call_operand_owner(ctx.emitter, "r11", false);
            }
            if boxed[1] {
                ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 16]");       // reload the second operand for boxing
                super::map_dispatch::box_direct_closure_argument(ctx.emitter, element);
                ctx.emitter.instruction("mov QWORD PTR [rbp - 32], rax");       // keep the owned second argument box in its cleanup slot
                ctx.emitter.instruction("lea r11, [rbp - 32]");                 // address the second owner slot for the exception unwinder
                abi::emit_push_call_operand_owner(ctx.emitter, "r11", false);
            }
            if boxed[0] {
                ctx.emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");       // pass the boxed first comparator operand
            } else {
                ctx.emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");        // pass the raw first comparator operand
            }
            if boxed[1] {
                ctx.emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");       // pass the boxed second comparator operand
            } else {
                ctx.emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");       // pass the raw second comparator operand
            }
            ctx.emitter.instruction(&format!("call {closure_symbol}"));         // invoke the closure body directly
            ctx.emitter.instruction("mov QWORD PTR [rbp - 40], rax");           // keep the owned closure result
            if mixed_return {
                ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 40]");       // reload the boxed closure result
                ctx.emitter.instruction("call __rt_mixed_cast_int");            // convert the PHP comparison result to the integer the helper reads
            }
            ctx.emitter.instruction("mov QWORD PTR [rbp - 48], rax");           // keep the integer comparison result
            if mixed_return {
                ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 40]");       // load the closure result before clearing its slot
                ctx.emitter.instruction("mov QWORD PTR [rbp - 40], 0");         // clear the slot so a throwing release cannot free it twice
                ctx.emitter.instruction("call __rt_decref_mixed");              // retire the closure result box
            }
            if boxed[0] {
                ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 24]");       // load the first argument box before clearing its cleanup slot
                ctx.emitter.instruction("mov QWORD PTR [rbp - 24], 0");         // clear the slot so a throwing release cannot free it twice
                ctx.emitter.instruction("call __rt_decref_mixed");              // retire the first temporary argument box
            }
            if boxed[1] {
                ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 32]");       // load the second argument box before clearing its cleanup slot
                ctx.emitter.instruction("mov QWORD PTR [rbp - 32], 0");         // clear the slot so a throwing release cannot free it twice
                ctx.emitter.instruction("call __rt_decref_mixed");              // retire the second temporary argument box
            }
            if boxed[1] {
                abi::emit_pop_call_operand_owner(ctx.emitter);
            }
            if boxed[0] {
                abi::emit_pop_call_operand_owner(ctx.emitter);
            }
            ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 48]");           // return the integer comparison result to the sort helper
            ctx.emitter.instruction("leave");                                   // restore the wrapper frame
            ctx.emitter.instruction("ret");                                     // return the comparison result
        }
    }
    ctx.emitter.end_out_of_line(scope);
    label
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
    if inst.operands.is_empty() || inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 or 2 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let array = expect_operand(inst, 0)?;
    let flags = match inst.operands.get(1) {
        Some(flags) => super::HashSortFlags::Value(*flags),
        None => super::HashSortFlags::Regular,
    };
    match ctx.value_php_type(array)?.codegen_repr() {
        PhpType::Mixed => super::boxed_mutation::lower_boxed_array_key_sort(
            ctx, inst, array, name, order, flags,
        ),
        PhpType::AssocArray { .. } => {
            let helper = match order {
                KeySortOrder::Ascending => "__rt_hash_ksort",
                KeySortOrder::Descending => "__rt_hash_krsort",
            };
            lower_hash_link_sort_with_flags(ctx, inst, helper, flags)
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

/// Sorts boxed scalar slots with the same stable PHP schedule as raw float slots.
/// The guard rejects unsupported container, object, resource and callable comparisons first.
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
