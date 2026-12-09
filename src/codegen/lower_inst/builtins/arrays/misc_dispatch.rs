//! Purpose:
//! Array values, keys, range, pop, sort, edge-key, and hash builtin entry points.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays`.
//!
//! Key details:
//! - Preserves callback ABI, target parity, array storage, and ownership contracts.

use super::*;
use super::sort_dispatch::KeySortOrder;
use crate::codegen::lower_inst::receiver_place::ReceiverPlace;
use super::range_size;

/// Lowers `array_values()` through the dedicated values-array builtin emitter.
pub(crate) fn lower_array_values(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    values::lower_array_values(ctx, inst)
}

/// Lowers `array_keys()` through the dedicated keys-array builtin emitter.
pub(crate) fn lower_array_keys(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    keys::lower_array_keys(ctx, inst)
}

/// Lowers `range()` for integer endpoints through the shared runtime constructor.
///
/// PHP's optional `$step` becomes the helper's third argument. Its sign never chooses the
/// direction (`start` vs `end` does), so the three `ValueError`s php-src raises for a bad step
/// are emitted here, before the helper ever sees the arguments.
pub(crate) fn lower_range(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "range", 2, 3)?;
    let start = expect_operand(inst, 0)?;
    let end = expect_operand(inst, 1)?;
    let step = inst.operands.get(2).copied();
    require_range_endpoint(ctx.value_php_type(start)?, "start")?;
    require_range_endpoint(ctx.value_php_type(end)?, "end")?;
    // Two string endpoints are a CHARACTER range (`range('a', 'e')`), which this integer
    // constructor cannot build; one string against a number is a numeric string php converts.
    if ctx.value_php_type(start)? == PhpType::Str && ctx.value_php_type(end)? == PhpType::Str {
        return Err(CodegenIrError::unsupported("range between two string endpoints"));
    }
    if let Some(step) = step {
        require_range_endpoint(ctx.value_php_type(step)?, "step")?;
    }
    require_range_result_type(&inst.result_php_type.codegen_repr())?;
    // Resolve each argument to a plain integer, unboxing a Mixed cell read from a heterogeneous
    // array. Each resolution may call __rt_mixed_cast_int, which clobbers caller-saved registers,
    // so already-resolved values are spilled across it instead of being staged in argument registers.
    resolve_int_operand_to_result(ctx, start, "range start")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    resolve_int_operand_to_result(ctx, end, "range end")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match step {
        Some(step) => {
            resolve_int_operand_to_result(ctx, step, "range step")?;
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("mov x2, x0");                      // move the resolved range step into the third runtime argument
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("mov rdx, rax");                    // move the resolved range step into the third runtime argument
                }
            }
        }
        None => {
            let step_reg = match ctx.emitter.target.arch {
                Arch::AArch64 => "x2",
                Arch::X86_64 => "rdx",
            };
            abi::emit_load_int_immediate(ctx.emitter, step_reg, 1);
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x1"); // restore the resolved range end into the second runtime argument
            abi::emit_pop_reg(ctx.emitter, "x0"); // restore the resolved range start into the first runtime argument
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "rsi"); // restore the resolved range end into the second runtime argument
            abi::emit_pop_reg(ctx.emitter, "rdi"); // restore the resolved range start into the first runtime argument
        }
    }
    emit_range_guards(ctx, step.is_some());
    abi::emit_call_label(ctx.emitter, "__rt_range");
    store_if_result(ctx, inst)
}

/// Raises every `range()` `ValueError` reference PHP checks before the runtime helper runs.
///
/// The guards read `start`/`end`/`step` while they still sit in their ABI argument registers, so
/// one sequence covers every supported target. Reference PHP rejects, in this order: a zero step,
/// a negative step when `$start < $end` (a decreasing range accepts either sign), a step whose
/// magnitude exceeds the spanned interval — except when `$start === $end`, which always yields the
/// single-element `[$start]` — and finally a requested element count past the maximum array size.
/// The magnitude comparison is UNSIGNED so `PHP_INT_MIN`, whose negation is itself, still reads as
/// wider than any span instead of wrapping back to a negative "magnitude".
///
/// `has_explicit_step` skips the three `$step` guards for a two-argument `range()`: the implicit
/// step is the literal `1` this lowering just materialized, which none of them can reject. The
/// size guard runs either way, because `range(1, 3000000000)` is oversized without any `$step`.
fn emit_range_guards(ctx: &mut FunctionContext<'_>, has_explicit_step: bool) {
    let (start_reg, end_reg, step_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x0", "x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi", "rdx"),
    };
    if has_explicit_step {
        crate::codegen::lower_inst::exceptions::emit_value_error_unless(
            ctx,
            crate::codegen::lower_inst::exceptions::ValueGuard::NotEqualToImmediate(step_reg, 0),
            RANGE_ZERO_STEP_MESSAGE,
        );
        crate::codegen::lower_inst::exceptions::emit_value_error_unless(
            ctx,
            crate::codegen::lower_inst::exceptions::ValueGuard::NonNegativeUnlessSignedBelow(
                step_reg, start_reg, end_reg,
            ),
            RANGE_NEGATIVE_STEP_MESSAGE,
        );
        crate::codegen::lower_inst::exceptions::emit_value_error_unless(
            ctx,
            crate::codegen::lower_inst::exceptions::ValueGuard::MagnitudeWithinSpan(
                step_reg, start_reg, end_reg,
            ),
            RANGE_STEP_TOO_WIDE_MESSAGE,
        );
    }
    range_size::emit_range_size_guard(ctx);
}

/// Lowers `array_pop()` for indexed arrays by mutating length and boxing `T|null` as Mixed.
pub(crate) fn lower_array_pop(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "array_pop", 1)?;
    let array = expect_operand(inst, 0)?;
    match ctx.value_php_type(array)?.codegen_repr() {
        PhpType::Mixed => {
            return boxed_mutation::lower_boxed_array_take(ctx, inst, array, false);
        }
        PhpType::Union(_) => {
            return pop_shift_dynamic::lower_array_pop_dynamic(ctx, inst, array);
        }
        PhpType::AssocArray { .. } => {
            return boxed_mutation::lower_assoc_array_pop(ctx, inst, array);
        }
        _ => {}
    }
    let elem_ty = array_pop_element_type(ctx.value_php_type(array)?)?;
    require_array_pop_result_type(&inst.result_php_type.codegen_repr())?;
    lower_by_runtime_storage_kind(
        ctx,
        array,
        |ctx| lower_indexed_array_pop(ctx, inst, array, &elem_ty),
        |ctx| boxed_mutation::lower_assoc_array_pop(ctx, inst, array),
    )
}

/// Pops the last slot of a packed indexed array (the indexed arm of `array_pop()`).
fn lower_indexed_array_pop(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    elem_ty: &PhpType,
) -> Result<()> {
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    // A load out of a Mixed-widened local carries a detached owner of its own, so the slot's box
    // still owns the array the split below consumes from. Retiring that box first lets the
    // publish install the only box; without it `array_pop()` on such a local left the superseded
    // box (and the array behind it) unreleased on every call.
    if matches!(receiver, ReceiverPlace::Local(_)) {
        receiver.prepare_consuming_storeback(ctx, array)?;
    }
    ensure_unique_array_pop_source(ctx, array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_array_pop_aarch64(ctx, array, elem_ty)?,
        Arch::X86_64 => lower_array_pop_x86_64(ctx, array, elem_ty)?,
    }
    store_if_result(ctx, inst)
}

/// Lowers `array_shift()` for indexed arrays by compacting slots and boxing `T|null` as Mixed.
pub(crate) fn lower_array_shift(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "array_shift", 1)?;
    let array = expect_operand(inst, 0)?;
    match ctx.value_php_type(array)?.codegen_repr() {
        PhpType::Union(_) => {
            return pop_shift_dynamic::lower_array_shift_dynamic(ctx, inst, array);
        }
        PhpType::AssocArray { .. } => {
            return pop_shift_dynamic::lower_assoc_array_shift(ctx, inst, array);
        }
        _ => {}
    }
    shift::lower_array_shift(ctx, inst)
}

/// Lowers `array_unshift()` for indexed arrays by prepending a scalar payload.
pub(crate) fn lower_array_unshift(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    unshift::lower_array_unshift(ctx, inst)
}

/// Lowers `sort()`, rebuilding a hash receiver re-keyed from zero the way PHP does.
pub(crate) fn lower_sort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if sort_receiver_is_hash(ctx, inst)? {
        return lower_hash_reindexing_sort(ctx, inst, "sort", "__rt_sort_int", "__rt_sort_str");
    }
    lower_indexed_array_sort(ctx, inst, "sort", "__rt_sort_int", Some("__rt_sort_str"))
}

/// Lowers `rsort()`, rebuilding a hash receiver re-keyed from zero the way PHP does.
pub(crate) fn lower_rsort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if sort_receiver_is_hash(ctx, inst)? {
        return lower_hash_reindexing_sort(ctx, inst, "rsort", "__rt_rsort_int", "__rt_rsort_str");
    }
    lower_indexed_array_sort(ctx, inst, "rsort", "__rt_rsort_int", Some("__rt_rsort_str"))
}

/// Lowers `asort()` for indexed integer arrays through the value-sort runtime wrapper.
/// Lowers `asort()`, routing hash receivers to the insertion-order value sorter.
///
/// A hash-backed associative array keeps its key/value association while its iteration
/// order changes, which `__rt_hash_asort` implements by relinking the table's chain.
/// Indexed arrays have no separate key storage, so they keep using the slot permuter.
pub(crate) fn lower_asort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "asort", 1, 2)?;
    let array = expect_operand(inst, 0)?;
    if ctx.value_php_type(array)?.codegen_repr() == PhpType::Mixed {
        return super::boxed_mutation::lower_boxed_array_value_sort(
            ctx, inst, array, "asort", "__rt_hash_asort",
        );
    }
    if sort_receiver_is_hash(ctx, inst)? {
        return lower_hash_link_sort(ctx, inst, "__rt_hash_asort");
    }
    lower_indexed_array_sort(ctx, inst, "asort", "__rt_asort", None)
}

/// Lowers `arsort()` for indexed integer arrays through the descending value-sort wrapper.
/// Lowers `arsort()`, routing hash receivers to the descending insertion-order value sorter.
pub(crate) fn lower_arsort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "arsort", 1, 2)?;
    let array = expect_operand(inst, 0)?;
    if ctx.value_php_type(array)?.codegen_repr() == PhpType::Mixed {
        return super::boxed_mutation::lower_boxed_array_value_sort(
            ctx, inst, array, "arsort", "__rt_hash_arsort",
        );
    }
    if sort_receiver_is_hash(ctx, inst)? {
        return lower_hash_link_sort(ctx, inst, "__rt_hash_arsort");
    }
    lower_indexed_array_sort(ctx, inst, "arsort", "__rt_arsort", None)
}

/// Lowers `ksort()` through the key-sort helper surface.
pub(crate) fn lower_ksort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_array_key_sort(ctx, inst, "ksort", KeySortOrder::Ascending)
}

/// Lowers `krsort()` through the reverse key-sort helper surface.
pub(crate) fn lower_krsort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_array_key_sort(ctx, inst, "krsort", KeySortOrder::Descending)
}

/// Lowers `natsort()` for indexed integer arrays through the natural-sort runtime wrapper.
///
/// A promoted integer list is a hash. Natural order follows the decimal spelling, which
/// differs from numeric order for negatives, so the hash uses that comparator. String
/// hashes stay on the indexed refusal.
pub(crate) fn lower_natsort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if integer_hash_value_sort(ctx, inst)? {
        return lower_hash_link_sort(ctx, inst, "__rt_hash_natsort");
    }
    lower_indexed_array_sort(ctx, inst, "natsort", "__rt_natsort", None)
}

/// Lowers `natcasesort()` for indexed integer arrays through the case-insensitive wrapper.
///
/// Integer values have no case, so a promoted integer list uses the same natural-order
/// value sort as `natsort()`.
pub(crate) fn lower_natcasesort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if integer_hash_value_sort(ctx, inst)? {
        return lower_hash_link_sort(ctx, inst, "__rt_hash_natsort");
    }
    lower_indexed_array_sort(ctx, inst, "natcasesort", "__rt_natcasesort", None)
}

/// Reports whether this receiver is a hash whose values are integers.
fn integer_hash_value_sort(ctx: &FunctionContext<'_>, inst: &Instruction) -> Result<bool> {
    let array = expect_operand(inst, 0)?;
    Ok(matches!(
        ctx.value_php_type(array)?.codegen_repr(),
        PhpType::AssocArray { value, .. } if value.codegen_repr() == PhpType::Int
    ))
}

/// Lowers `shuffle()` for indexed arrays with 8-byte slots by mutating the source array in place.
pub(crate) fn lower_shuffle(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    // `Iterable` belongs with the gradual shapes here: it is the representation a local takes
    // when it can hold either array shape, and the indexed lowering below walks fixed-size slots
    // that a hash does not have -- it segfaults rather than refusing.
    if matches!(
        ctx.value_php_type(array)?.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_) | PhpType::Iterable
    ) {
        return pop_shift_dynamic::lower_shuffle_dynamic(ctx, inst, array);
    }
    lower_indexed_array_shuffle(ctx, inst)
}

/// Lowers `usort()` for indexed integer arrays with a static user comparator.
pub(crate) fn lower_usort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_user_sort_static_callback(ctx, inst, "usort")
}

/// Lowers `uksort()` through the user-sort helper for static comparators.
pub(crate) fn lower_uksort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_user_sort_static_callback(ctx, inst, "uksort")
}

/// Lowers `uasort()` through the user-sort helper for static comparators.
pub(crate) fn lower_uasort(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_user_sort_static_callback(ctx, inst, "uasort")
}

/// Lowers `array_key_exists()` through the dedicated key-existence builtin emitter.
pub(crate) fn lower_array_key_exists(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    key_exists::lower_array_key_exists(ctx, inst)
}

/// Lowers `array_is_list()` to the `__rt_array_is_list` runtime predicate, returning a bool.
///
/// The runtime helper accepts any array kind (indexed, associative hash, or boxed mixed cell) and
/// reports `1` when the keys are the sequential integers `0..n-1` in insertion order, `0` otherwise.
pub(crate) fn lower_array_is_list(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "array_is_list", 1)?;
    let array = expect_operand(inst, 0)?;
    require_array_like_operand(ctx.value_php_type(array)?, "array_is_list")?;
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, arg0)?;
    abi::emit_call_label(ctx.emitter, "__rt_array_is_list");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_array_has_refs()`: does the array hold a reference element?
pub(crate) fn lower_array_has_refs(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "__elephc_array_has_refs", 1)?;
    let array = expect_operand(inst, 0)?;
    require_array_like_operand(ctx.value_php_type(array)?, "__elephc_array_has_refs")?;
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, arg0)?;
    abi::emit_call_label(ctx.emitter, "__rt_array_has_refs");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_array_merge_packed()`: the native merge of two boxed packed
/// lists, or a null result when the gradual prelude's PHP loop has to decide.
pub(crate) fn lower_array_merge_packed(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "__elephc_array_merge_packed", 2)?;
    let first = expect_operand(inst, 0)?;
    let second = expect_operand(inst, 1)?;
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    ctx.load_value_to_reg(first, arg0)?;
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);                         // park the first box while the second one loads
    abi::emit_store_to_sp(ctx.emitter, arg0, 0);
    ctx.load_value_to_reg(second, arg1)?;
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg0, 0);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    abi::emit_call_label(ctx.emitter, "__rt_array_merge_packed");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_array_pad_packed()`: the native pad of a boxed packed list, or a
/// null result when the gradual prelude's PHP loop has to decide. The `$length` ValueError guard
/// is the typed `array_pad()`'s own.
pub(crate) fn lower_array_pad_packed(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "__elephc_array_pad_packed", 3)?;
    let array = expect_operand(inst, 0)?;
    let length = expect_operand(inst, 1)?;
    let value = expect_operand(inst, 2)?;
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    let arg2 = abi::int_arg_reg_name(ctx.emitter.target, 2);
    ctx.load_value_to_reg(array, arg0)?;
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);                         // park the list box while the other operands load
    abi::emit_store_to_sp(ctx.emitter, arg0, 0);
    ctx.load_value_to_reg(value, arg2)?;
    ctx.load_value_to_reg(length, arg1)?;
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg0, 0);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    super::slice_splice::emit_array_pad_length_guard(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_array_pad_packed");
    store_if_result(ctx, inst)
}

/// Lowers `array_key_first()` through the shared edge-key helper with selector `0`.
pub(crate) fn lower_array_key_first(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_array_edge_key(ctx, inst, "array_key_first", 0)
}

/// Lowers `array_key_last()` through the shared edge-key helper with selector `1`.
pub(crate) fn lower_array_key_last(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_array_edge_key(ctx, inst, "array_key_last", 1)
}

/// Loads the array operand plus a first/last selector, then calls `__rt_array_edge_key`.
///
/// `which` is `0` for the first key and `1` for the last. The runtime helper boxes the resulting
/// integer or string key into a mixed cell (or a boxed null for empty/non-array inputs) via a tail
/// call to `__rt_mixed_from_value`, leaving the boxed pointer in the integer result register.
pub(super) fn lower_array_edge_key(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    which: i64,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let array = expect_operand(inst, 0)?;
    let array_ty = ctx.value_php_type(array)?;
    require_array_like_operand(array_ty.clone(), name)?;
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    ctx.load_value_to_reg(array, arg0)?;
    if array_ty.codegen_repr() == PhpType::Mixed {
        // PHP checks the `array` parameter at run time: a `mixed` holding no array is a TypeError.
        super::mixed_array_argument_guard::emit_mixed_array_argument_guard(ctx, name, "#1 ($array)", arg0)?;
    }
    abi::emit_load_int_immediate(ctx.emitter, arg1, which);
    abi::emit_call_label(ctx.emitter, "__rt_array_edge_key");
    store_if_result(ctx, inst)
}

/// Lowers PHP 8.5 `array_first()` through the shared edge-value helper with selector `0`.
pub(crate) fn lower_array_first(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_array_edge_value(ctx, inst, "array_first", 0)
}

/// Lowers PHP 8.5 `array_last()` through the shared edge-value helper with selector `1`.
pub(crate) fn lower_array_last(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_array_edge_value(ctx, inst, "array_last", 1)
}

/// Loads the array operand plus a first/last selector, then calls `__rt_array_edge_value`.
///
/// `which` is `0` for the first value and `1` for the last. The runtime helper boxes the selected
/// element into a fresh mixed cell (or a boxed null for empty/non-array inputs) through a tail
/// call, leaving the boxed pointer in the integer result register. The operand is only borrowed.
fn lower_array_edge_value(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    which: i64,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let array = expect_operand(inst, 0)?;
    let array_ty = ctx.value_php_type(array)?;
    require_array_like_operand(array_ty.clone(), name)?;
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    ctx.load_value_to_reg(array, arg0)?;
    if array_ty.codegen_repr() == PhpType::Mixed {
        // PHP checks the `array` parameter at run time: a `mixed` holding no array is a TypeError.
        super::mixed_array_argument_guard::emit_mixed_array_argument_guard(ctx, name, "#1 ($array)", arg0)?;
    }
    abi::emit_load_int_immediate(ctx.emitter, arg1, which);
    abi::emit_call_label(ctx.emitter, "__rt_array_edge_value");
    store_if_result(ctx, inst)
}

/// Verifies an operand is array-like: `array_is_list` / `array_key_first` / `array_key_last` /
/// `array_first` / `array_last` accept
/// any indexed array, associative hash, or boxed mixed value, matching their uniform runtime helpers.
pub(super) fn require_array_like_operand(ty: PhpType, name: &str) -> Result<()> {
    match ty.codegen_repr() {
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed => Ok(()),
        // A named-argument variadic's raw list or hash pointer; the runtime reads the heap kind.
        PhpType::Iterable if name == "array_is_list" => Ok(()),
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            name, other
        ))),
    }
}

/// Validates a two-input hash builtin operand and reports whether it must be converted to a hash.
///
/// Associative arrays are used directly. Indexed arrays are converted to integer-keyed hashes at
/// runtime when their element representation is supported by the selected operation.
pub(super) fn two_hash_operand_needs_conversion(
    ty: PhpType,
    name: &str,
    allow_heap_indexed: bool,
) -> Result<bool> {
    // Every indexed element shape converts through `__rt_array_to_hash` now, so the caller's
    // heap-element permission no longer narrows the accepted operands.
    let _ = allow_heap_indexed;
    match ty.codegen_repr() {
        PhpType::AssocArray { .. } => Ok(false),
        // `__rt_array_to_hash` retains strings, heap values and inline tagged scalars alike,
        // so every indexed element shape can feed a hash-based operand. Keeping this open
        // also makes an empty `[]` operand (array<never>) convertible.
        PhpType::Array(_) => Ok(true),
        other => Err(CodegenIrError::unsupported(format!(
            "{} hash operand PHP type {:?}",
            name, other
        ))),
    }
}

/// Loads the array pointer currently in the integer result register and converts it to an owned hash.
///
/// `__rt_array_to_hash` reads its argument from the first argument register; on AArch64 the result
/// register already is that register, but on x86_64 the value lives in `rax` and must move to `rdi`.
pub(super) fn emit_convert_indexed_to_hash(ctx: &mut FunctionContext<'_>) {
    emit_convert_indexed_to_hash_with_gradual(ctx, false)
}

/// Promotes an operand to hash storage, checking the RUNTIME kind first when the operand's
/// static type is the gradual `array<mixed>`.
///
/// `array<mixed>` is what a declared `array` parameter carries and says nothing about keys, so
/// promoting unconditionally walked hash storage as if it were indexed — `array_diff_key()` on
/// a hash answered with invented keys and values. The conditional helper retains the operand on
/// its pass-through path, which keeps the caller's release of the "converted temporary" balanced.
pub(super) fn emit_convert_indexed_to_hash_with_gradual(
    ctx: &mut FunctionContext<'_>,
    gradual: bool,
) {
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // move the array pointer into the first SysV argument register
    }
    let label = if gradual {
        "__rt_array_to_hash_if_indexed"
    } else {
        "__rt_array_to_hash"
    };
    abi::emit_call_label(ctx.emitter, label);
}

/// Materializes one array-like operand as an independently owned Mixed-valued hash.
pub(super) fn materialize_owned_mixed_hash_operand(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    name: &str,
) -> Result<()> {
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(value, arg_reg)?;
    match ctx.value_php_type(value)?.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_to_owned_hash");
        }
        PhpType::AssocArray { .. } => {
            abi::emit_call_label(ctx.emitter, "__rt_hash_clone_shallow");
            if ctx.emitter.target.arch == Arch::X86_64 {
                ctx.emitter.instruction("mov rdi, rax");                        // pass the owned hash clone to the Mixed-value normalizer
            }
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
        }
        PhpType::Array(_) => {
            materialize_runtime_array_storage_to_owned_mixed_hash(ctx, value)?;
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{} hash operand PHP type {:?}",
                name, other
            )));
        }
    }
    Ok(())
}

/// Converts indexed or runtime-promoted array storage to an owned Mixed-valued hash.
///
/// A static `array<T>` may carry hash storage after a runtime string-keyed write. Array
/// consumers that need a hash must inspect that storage kind before deciding whether to convert
/// indexed entries or clone an existing hash; both branches normalize destination entries to
/// boxed Mixed cells for the shared gradual-container ABI.
fn materialize_runtime_array_storage_to_owned_mixed_hash(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<()> {
    let hash = ctx.next_label("array_storage_to_mixed_hash_hash");
    let done = ctx.next_label("array_storage_to_mixed_hash_done");
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(value, arg_reg)?;
    abi::emit_push_reg(ctx.emitter, arg_reg);
    // `__rt_heap_kind` probes the pointer in the integer RESULT register (`rax` on x86_64).
    abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), arg_reg);
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #3");                             // runtime kind 3 is promoted hash storage
            ctx.emitter.instruction(&format!("b.eq {}", hash));
            abi::emit_pop_reg(ctx.emitter, arg_reg);
            abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
            ctx.emitter.instruction(&format!("b {}", done));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 3");                             // runtime kind 3 is promoted hash storage
            ctx.emitter.instruction(&format!("je {}", hash));
            abi::emit_pop_reg(ctx.emitter, arg_reg);
            abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
            ctx.emitter.instruction(&format!("jmp {}", done));
        }
    }
    ctx.emitter.label(&hash);
    abi::emit_pop_reg(ctx.emitter, arg_reg);
    abi::emit_call_label(ctx.emitter, "__rt_hash_clone_shallow");
    ctx.emitter.label(&done);
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the owned hash to the Mixed-entry normalizer
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
    Ok(())
}

/// Lowers a two-array hash operation through owned Mixed-valued operand snapshots.
pub(super) fn lower_gradual_two_hash_arg_builtin(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    runtime_label: &str,
    mode: Option<i64>,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 2)?;
    let first = expect_operand(inst, 0)?;
    let second = expect_operand(inst, 1)?;
    let result_reg = abi::int_result_reg(ctx.emitter);

    materialize_owned_mixed_hash_operand(ctx, first, name)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    materialize_owned_mixed_hash_operand(ctx, second, name)?;
    abi::emit_push_reg(ctx.emitter, result_reg);

    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // load the first owned hash snapshot
            ctx.emitter.instruction("ldr x1, [sp]");                            // load the second owned hash snapshot
            if let Some(mode) = mode {
                ctx.emitter.instruction(&format!("mov x2, #{}", mode));         // pass the set-operation mode selector
            }
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // load the first owned hash snapshot
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp]");                // load the second owned hash snapshot
            if let Some(mode) = mode {
                ctx.emitter.instruction(&format!("mov edx, {}", mode));         // pass the set-operation mode selector
            }
        }
    }
    abi::emit_call_label(ctx.emitter, runtime_label);
    abi::emit_push_reg(ctx.emitter, result_reg);

    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // reload and release the second owned snapshot
            abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
            ctx.emitter.instruction("ldr x0, [sp, #32]");                       // reload and release the first owned snapshot
            abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");           // reload and release the second owned snapshot
            abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 32]");           // reload and release the first owned snapshot
            abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
        }
    }
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    box_hash_result_for_mixed_builtin(ctx, inst, &PhpType::Mixed);
    store_if_result(ctx, inst)
}

/// Lowers a two-input hash builtin: materializes both operands (converting scalar indexed inputs to
/// owned hashes), calls `runtime_label`, then releases any converted temporaries.
///
/// `mode` is loaded into the third argument register for `array_diff_assoc` (0) /
/// `array_intersect_assoc` (1). The result hash pointer is left in the integer result register.
/// `allow_heap_indexed` permits indexed arrays whose elements own runtime storage when the helper
/// preserves those values rather than comparing them through scalar-only paths.
/// Mirrors the legacy two-hash choreography but sources operands from EIR values.
pub(super) fn lower_two_hash_arg_builtin(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    runtime_label: &str,
    mode: Option<i64>,
    allow_heap_indexed: bool,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 2)?;
    let first = expect_operand(inst, 0)?;
    let second = expect_operand(inst, 1)?;
    let conv0 = two_hash_operand_needs_conversion(
        ctx.value_php_type(first)?,
        name,
        allow_heap_indexed,
    )?;
    let conv1 = two_hash_operand_needs_conversion(
        ctx.value_php_type(second)?,
        name,
        allow_heap_indexed,
    )?;
    let gradual0 = crate::codegen::lower_inst::arrays::array_union_operand_is_gradual(
        &ctx.value_php_type(first)?,
    );
    let gradual1 = crate::codegen::lower_inst::arrays::array_union_operand_is_gradual(
        &ctx.value_php_type(second)?,
    );
    let result_reg = abi::int_result_reg(ctx.emitter);

    // -- materialize first operand into the result register, convert if indexed, then spill --
    ctx.load_value_to_reg(first, result_reg)?;
    if conv0 {
        emit_convert_indexed_to_hash_with_gradual(ctx, gradual0);
    }
    abi::emit_push_reg(ctx.emitter, result_reg);

    // -- materialize second operand into the result register, convert if indexed --
    ctx.load_value_to_reg(second, result_reg)?;
    if conv1 {
        emit_convert_indexed_to_hash_with_gradual(ctx, gradual1);
    }

    if !conv0 && !conv1 {
        // -- fast path: both inputs are already hashes, no temporaries to free --
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x1, x0");                          // second hash pointer into the second argument register
                abi::emit_pop_reg(ctx.emitter, "x0");
                if let Some(m) = mode {
                    ctx.emitter.instruction(&format!("mov x2, #{}", m));        // mode selector into the third argument register
                }
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov rsi, rax");                        // second hash pointer into the second SysV argument register
                abi::emit_pop_reg(ctx.emitter, "rdi");
                if let Some(m) = mode {
                    ctx.emitter.instruction(&format!("mov edx, {}", m));        // mode selector into the third SysV argument register
                }
            }
        }
        abi::emit_call_label(ctx.emitter, runtime_label);
        return store_if_result(ctx, inst);
    }

    // -- freeing path: at least one input was converted to a temporary hash that must be released --
    abi::emit_push_reg(ctx.emitter, result_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // first hash pointer kept on the stack for freeing
            ctx.emitter.instruction("ldr x1, [sp]");                            // second hash pointer kept on the stack for freeing
            if let Some(m) = mode {
                ctx.emitter.instruction(&format!("mov x2, #{}", m));            // mode selector into the third argument register
            }
            abi::emit_call_label(ctx.emitter, runtime_label);
            ctx.emitter.instruction("str x0, [sp, #-16]!");                     // spill the result; stack holds [result, h2, h1]
            if conv1 {
                ctx.emitter.instruction("ldr x0, [sp, #16]");                   // reload the converted second hash temporary
                abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
            }
            if conv0 {
                ctx.emitter.instruction("ldr x0, [sp, #32]");                   // reload the converted first hash temporary
                abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
            }
            ctx.emitter.instruction("ldr x0, [sp], #16");                       // restore the result hash pointer
            ctx.emitter.instruction("add sp, sp, #32");                         // discard the two spilled input hash pointers
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // first hash pointer kept on the stack for freeing
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp]");                // second hash pointer kept on the stack for freeing
            if let Some(m) = mode {
                ctx.emitter.instruction(&format!("mov edx, {}", m));            // mode selector into the third SysV argument register
            }
            abi::emit_call_label(ctx.emitter, runtime_label);
            ctx.emitter.instruction("sub rsp, 16");                             // reserve a slot for the result
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // spill the result; stack holds [result, h2, h1]
            // `__rt_decref_hash` takes its hash in `rax`, which still holds the result here: loading
            // the temporary into `rdi` released the result instead, and the temporary leaked.
            if conv1 {
                ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");       // reload the converted second hash temporary
                abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
            }
            if conv0 {
                ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 32]");       // reload the converted first hash temporary
                abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
            }
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                // restore the result hash pointer
            ctx.emitter.instruction("add rsp, 48");                             // discard the result slot and the two spilled inputs
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `array_replace()` (right-wins hash merge of two hashes).
pub(crate) fn lower_array_replace(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.iter().any(|operand| {
        ctx.value_php_type(*operand).is_ok_and(|ty| {
            matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        })
    }) || matches!(
        inst.result_php_type.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return lower_gradual_two_hash_arg_builtin(
            ctx,
            inst,
            "array_replace",
            "__rt_array_replace",
            Some(0),
        );
    }
    lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_replace",
        "__rt_array_replace",
        Some(0),
        true,
    )
}

/// Lowers `array_replace_recursive()` (recursive right-wins hash merge).
pub(crate) fn lower_array_replace_recursive(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if inst.operands.iter().any(|operand| {
        ctx.value_php_type(*operand).is_ok_and(|ty| {
            matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        })
    }) || matches!(
        inst.result_php_type.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return lower_gradual_two_hash_arg_builtin(
            ctx,
            inst,
            "array_replace_recursive",
            "__rt_array_replace_recursive",
            None,
        );
    }
    lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_replace_recursive",
        "__rt_array_replace_recursive",
        None,
        true,
    )
}

/// Lowers `array_diff_assoc()` via the shared associative diff/intersect helper (mode 0 = diff).
pub(crate) fn lower_array_diff_assoc(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_diff_assoc",
        "__rt_assoc_diff_intersect",
        Some(0),
        false,
    )
}

/// Lowers `array_intersect_assoc()` via the shared associative diff/intersect helper (mode 1 = intersect).
pub(crate) fn lower_array_intersect_assoc(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_intersect_assoc",
        "__rt_assoc_diff_intersect",
        Some(1),
        false,
    )
}

/// Lowers `array_merge_recursive()` (recursive merge with scalar collisions combined into lists).
///
/// Its runtime helper retains or copies every heap-backed entry before publishing the merged hash,
/// so indexed arrays with string, object, or nested-array values can use the shared conversion.
pub(crate) fn lower_array_merge_recursive(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_merge_recursive",
        "__rt_array_merge_recursive",
        None,
        true,
    )
}

/// Emits `indexed` and `hash` as the two arms of a runtime storage-kind dispatch on `array`.
///
/// A static `array<T>` can carry associative storage after a sparse integer write promoted it at
/// runtime (`$a = [1, 2]; $a[7] = 3;`). The packed-slot emitters read the length at offset 0 and
/// the slots from offset 24, so running one over a hash header reads garbage or corrupts the
/// table. The arm selected here is the one whose helpers match the real heap kind (kind 3 = hash).
pub(crate) fn lower_by_runtime_storage_kind(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    indexed: impl FnOnce(&mut FunctionContext<'_>) -> Result<()>,
    hash: impl FnOnce(&mut FunctionContext<'_>) -> Result<()>,
) -> Result<()> {
    let hash_label = ctx.next_label("array_storage_hash");
    let done_label = ctx.next_label("array_storage_done");
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(array, result)?;
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #3");                              // runtime kind 3 is promoted hash storage
            ctx.emitter.instruction(&format!("b.eq {}", hash_label));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 3");                              // runtime kind 3 is promoted hash storage
            ctx.emitter.instruction(&format!("je {}", hash_label));
        }
    }
    indexed(ctx)?;
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&hash_label);
    hash(ctx)?;
    ctx.emitter.label(&done_label);
    Ok(())
}
