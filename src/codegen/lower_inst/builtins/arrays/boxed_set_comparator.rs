//! Purpose:
//! Adapts both array layouts to descriptor-driven comparator set selection.
//!
//! Called from:
//! - The runtime-function dispatchers of `array_udiff`, `array_uintersect` and their eight
//!   key-aware relatives, from `array_diff_ukey` to `array_uintersect_uassoc`.
//!
//! Key details:
//! - Stack triples borrow EIR operands; the runtime consumes only the acquired descriptors.
//! - Both arrays are validated before callback ownership is acquired.
//! - Every form calls `__rt_array_udiff_uintersect`; the mode word built from the `SET_*`
//!   bits selects how values and keys are matched and whether a match keeps the entry.
//! - A rejected comparator raises its `TypeError` from inside the normalization, so nothing
//!   may be owned at that point. A form with two comparators therefore normalizes the value
//!   comparator once only to report it first, as PHP orders the two errors, and releases it;
//!   it then acquires the key comparator, parks it on the temporary stack, and acquires the
//!   value comparator again, which can no longer fail.

use super::*;
use crate::codegen_support::runtime::{
    SET_INTERSECT, SET_KEYS_BY_CALLBACK, SET_KEYS_IDENTICAL, SET_VALUES_AS_STRINGS,
    SET_VALUES_IGNORED,
};
use crate::ir::RuntimeFnId;

use elephc_memoir::values::stack_cell::BORROWED_MIXED_ARG_CELL_BYTES;

/// Callback cell passed to the existing callable normalizer.
const CALLBACK_CELL: usize = BORROWED_MIXED_ARG_CELL_BYTES;
/// Borrowed second-array cell, following the first-array and callback cells.
const SECOND_ARRAY_CELL: usize = 2 * BORROWED_MIXED_ARG_CELL_BYTES;
/// Stack slot retaining the key comparator until the call.
const KEY_DESCRIPTOR: usize = 3 * BORROWED_MIXED_ARG_CELL_BYTES;
/// Aligned stack reservation for the three cells and descriptor slot.
const BORROWED_BYTES: usize = KEY_DESCRIPTOR + 16;

/// One comparator set operation: its PHP name, runtime mode and comparator operands.
struct SetForm {
    /// PHP function name, for diagnostics.
    name: &'static str,
    /// Combination of the runtime's `SET_*` mode bits.
    mode: i64,
    /// Operand index and invalid-callback message of the value comparator, if any.
    value_comparator: Option<(usize, &'static str)>,
    /// Operand index and invalid-callback message of the key comparator, if any.
    key_comparator: Option<(usize, &'static str)>,
    /// Whether a boxed non-array argument raises PHP's `TypeError` naming the type it holds.
    names_given_type: bool,
}

/// Selects first-array entries that compare unequal to every second-array value.
pub(crate) fn lower_array_udiff(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_comparator(ctx, inst, &SetForm {
        name: "array_udiff",
        mode: 0,
        value_comparator: Some((2, "array_udiff(): Argument #3 ($callback) must be a valid callback")),
        key_comparator: None,
        names_given_type: false,
    })
}

/// Selects first-array entries with an equal second-array value, preserving original keys.
pub(crate) fn lower_array_uintersect(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_comparator(ctx, inst, &SetForm {
        name: "array_uintersect",
        mode: SET_INTERSECT,
        value_comparator: Some((2, "array_uintersect(): Argument #3 ($callback) must be a valid callback")),
        key_comparator: None,
        names_given_type: false,
    })
}

/// Lowers one of the eight key-aware comparator set operations.
pub(crate) fn lower_array_keyed_comparator_set(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    let form = match target {
        RuntimeFnId::ArrayDiffUkey => SetForm {
            name: "array_diff_ukey",
            mode: SET_VALUES_IGNORED | SET_KEYS_BY_CALLBACK,
            value_comparator: None,
            key_comparator: Some((2, "array_diff_ukey(): Argument #3 must be a valid callback")),
            names_given_type: true,
        },
        RuntimeFnId::ArrayIntersectUkey => SetForm {
            name: "array_intersect_ukey",
            mode: SET_INTERSECT | SET_VALUES_IGNORED | SET_KEYS_BY_CALLBACK,
            value_comparator: None,
            key_comparator: Some((2, "array_intersect_ukey(): Argument #3 must be a valid callback")),
            names_given_type: true,
        },
        RuntimeFnId::ArrayDiffUassoc => SetForm {
            name: "array_diff_uassoc",
            mode: SET_VALUES_AS_STRINGS | SET_KEYS_BY_CALLBACK,
            value_comparator: None,
            key_comparator: Some((2, "array_diff_uassoc(): Argument #3 must be a valid callback")),
            names_given_type: true,
        },
        RuntimeFnId::ArrayIntersectUassoc => SetForm {
            name: "array_intersect_uassoc",
            mode: SET_INTERSECT | SET_VALUES_AS_STRINGS | SET_KEYS_BY_CALLBACK,
            value_comparator: None,
            key_comparator: Some((2, "array_intersect_uassoc(): Argument #3 must be a valid callback")),
            names_given_type: true,
        },
        RuntimeFnId::ArrayUdiffAssoc => SetForm {
            name: "array_udiff_assoc",
            mode: SET_KEYS_IDENTICAL,
            value_comparator: Some((2, "array_udiff_assoc(): Argument #3 must be a valid callback")),
            key_comparator: None,
            names_given_type: true,
        },
        RuntimeFnId::ArrayUintersectAssoc => SetForm {
            name: "array_uintersect_assoc",
            mode: SET_INTERSECT | SET_KEYS_IDENTICAL,
            value_comparator: Some((2, "array_uintersect_assoc(): Argument #3 must be a valid callback")),
            key_comparator: None,
            names_given_type: true,
        },
        RuntimeFnId::ArrayUdiffUassoc => SetForm {
            name: "array_udiff_uassoc",
            mode: SET_KEYS_BY_CALLBACK,
            value_comparator: Some((2, "array_udiff_uassoc(): Argument #3 must be a valid callback")),
            key_comparator: Some((3, "array_udiff_uassoc(): Argument #4 must be a valid callback")),
            names_given_type: true,
        },
        RuntimeFnId::ArrayUintersectUassoc => SetForm {
            name: "array_uintersect_uassoc",
            mode: SET_INTERSECT | SET_KEYS_BY_CALLBACK,
            value_comparator: Some((2, "array_uintersect_uassoc(): Argument #3 must be a valid callback")),
            key_comparator: Some((3, "array_uintersect_uassoc(): Argument #4 must be a valid callback")),
            names_given_type: true,
        },
        other => {
            return Err(CodegenIrError::invalid_module(format!(
                "{} is not a keyed comparator set operation",
                other.as_eir()
            )));
        }
    };
    lower_comparator(ctx, inst, &form)
}

/// Validates both arrays, acquires the comparators and returns the runtime's independently
/// owned Mixed result.
fn lower_comparator(ctx: &mut FunctionContext<'_>, inst: &Instruction, form: &SetForm) -> Result<()> {
    let name = form.name;
    let comparators = usize::from(form.value_comparator.is_some()) + usize::from(form.key_comparator.is_some());
    super::super::ensure_arg_count(inst, name, 2 + comparators)?;
    let first = expect_operand(inst, 0)?;
    let second = expect_operand(inst, 1)?;
    let result = abi::int_result_reg(ctx.emitter);
    if form.names_given_type {
        // PHP names the type a boxed non-array holds; only a boxed operand can hold one.
        for (operand, argument) in [(first, "#1 ($array)"), (second, "#2")] {
            if matches!(ctx.value_php_type(operand)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
                ctx.load_value_to_result(operand)?;
                super::mixed_array_argument_guard::emit_mixed_array_argument_guard(ctx, name, argument, result)?;
            }
        }
    }
    abi::emit_reserve_temporary_stack(ctx.emitter, BORROWED_BYTES);
    super::boxed_membership::store_borrowed_cell(ctx, first, 0)?;
    super::boxed_membership::store_borrowed_cell(ctx, second, SECOND_ARRAY_CELL)?;
    let array_messages = if form.names_given_type {
        [
            format!("{name}(): Argument #1 ($array) must be of type array"),
            format!("{name}(): Argument #2 must be of type array"),
        ]
    } else {
        [
            format!("{name}(): Argument #1 ($array1) must be of type array"),
            format!("{name}(): Argument #2 ($array2) must be of type array"),
        ]
    };
    for (message, offset) in array_messages.iter().zip([0, SECOND_ARRAY_CELL]) {
        super::boxed_predicates::validate_source_at(ctx, message, BORROWED_BYTES, offset);
    }
    if let (Some(value), Some(_)) = (form.value_comparator, form.key_comparator) {
        acquire_comparator(ctx, inst, name, value)?;
        crate::codegen_support::callable_descriptor::emit_release_current_descriptor(ctx.emitter);
    }
    match form.key_comparator {
        Some(key) => acquire_comparator(ctx, inst, name, key)?,
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_store_to_sp(ctx.emitter, result, KEY_DESCRIPTOR);
    match form.value_comparator {
        Some(value) => acquire_comparator(ctx, inst, name, value)?,
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), result);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 5), KEY_DESCRIPTOR);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), 0);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), SECOND_ARRAY_CELL);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), form.mode);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 4),
        ctx.callable_callback_scope(),
    );
    abi::emit_call_label(ctx.emitter, "__rt_array_udiff_uintersect");
    abi::emit_release_temporary_stack(ctx.emitter, BORROWED_BYTES);
    store_if_result(ctx, inst)
}

/// Normalizes one comparator operand into an acquired callable descriptor, left in the
/// integer result register. An operand that is not callable raises `error` instead.
fn acquire_comparator(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    (operand, error): (usize, &'static str),
) -> Result<()> {
    let callback = expect_operand(inst, operand)?;
    super::boxed_membership::store_borrowed_cell(ctx, callback, CALLBACK_CELL)?;
    super::boxed_predicates::acquire_callback_descriptor(ctx, inst, callback, name, error)
}
