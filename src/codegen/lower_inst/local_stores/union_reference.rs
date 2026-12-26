//! Purpose:
//! Converts a value written through a reference to a scalar or union-typed property, as PHP does.
//!
//! Called from:
//! - `store_value_to_raw_ref_cell_as` for writes into boxed Mixed reference cells, and for writes
//!   into scalar cells whose source has another type.
//!
//! Key details:
//! - Only modules holding a declaration coercion callback, or linking the eval bridge, pay for
//!   the runtime lookup.
//! - The callback borrows its boxed source and returns one owned candidate, or throws PHP's
//!   `TypeError` before the property changes. It runs behind
//!   `__rt_reference_validation_coerce`, so the store's boxed source is released either way.

use super::*;

const SCRATCH_BYTES: usize = 48;
const CONTEXT: usize = 0;
const PENDING: usize = 8;
const SOURCE: usize = 16;
const DESCRIPTOR: usize = 24;
const CANDIDATE: usize = 32;

/// Emits the converting store taken when the target is a coercing property's cell, and returns the
/// label the ordinary store path must publish after it.
pub(super) fn emit_if_union_cell(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, value: ValueId, source_ty: &PhpType,
    target_ty: &PhpType, previous: RefCellStorePrevious,
) -> Result<Option<String>> {
    let converts = match target_ty {
        PhpType::Mixed => true,
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str | PhpType::TaggedScalar => {
            source_ty.codegen_repr() != *target_ty
        }
        _ => false,
    };
    // `eval()` can bind any boxed variable to a typed property without the compiled code showing it.
    let evaluated = *target_ty == PhpType::Mixed
        && ctx.module.required_runtime_features.eval_bridge;
    if !converts
        || !(evaluated || ctx.module.functions.iter()
            .any(|function| function.flags.is_native_reference_validator))
    {
        return Ok(None);
    }
    let ordinary = ctx.next_label("union_reference_ordinary");
    let done = ctx.next_label("union_reference_done");
    let result = abi::int_result_reg(ctx.emitter);
    let offset = ctx.local_offset(slot)?;
    abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), offset);
    abi::emit_call_label(ctx.emitter, if evaluated {
        "__rt_reference_mixed_coercer"
    } else {
        "__rt_property_reference_union_coercer"
    });
    let found = ctx.next_label("union_reference_found");
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &found);
    ctx.load_value_to_result(value)?;
    abi::emit_jump(ctx.emitter, &ordinary);

    ctx.emitter.label(&found);
    abi::emit_reserve_temporary_stack(ctx.emitter, SCRATCH_BYTES);
    abi::emit_store_to_sp(ctx.emitter, result, DESCRIPTOR);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    abi::emit_store_to_sp(ctx.emitter, result, PENDING);
    // Context bit zero is the assigning file's `strict_types`.
    abi::emit_load_int_immediate(ctx.emitter, result, i64::from(ctx.strict_store));
    abi::emit_store_to_sp(ctx.emitter, result, CONTEXT);
    ctx.load_value_to_result(value)?;
    // The store owns one boxed source: a fresh box, or the Mixed reference it was handed.
    if source_ty.codegen_repr() != PhpType::Mixed {
        if ctx.value_can_own_mixed_box_source(value)? {
            emit_box_current_owned_value_as_mixed(ctx.emitter, source_ty);
        } else {
            emit_box_current_value_as_mixed(ctx.emitter, source_ty);
        }
    }
    abi::emit_store_to_sp(ctx.emitter, result, SOURCE);
    let target = ctx.emitter.target;
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 0), CONTEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), DESCRIPTOR);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), SOURCE);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 3), CANDIDATE);
    abi::emit_call_label(ctx.emitter, "__rt_reference_validation_coerce");
    abi::emit_store_to_sp(ctx.emitter, result, DESCRIPTOR);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, SOURCE);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    let converted = ctx.next_label("union_reference_converted");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, DESCRIPTOR);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &converted);
    // -- raise the callback's TypeError, chaining any exception already in flight --
    let older = match target.arch { Arch::AArch64 => "x1", Arch::X86_64 => "rdi" };
    abi::emit_load_symbol_to_reg(ctx.emitter, older, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(ctx.emitter, "_exc_value", 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, PENDING);
    abi::emit_call_label(ctx.emitter, "__rt_exception_chain");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, PENDING);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, "_exc_value", 0);
    abi::emit_release_temporary_stack(ctx.emitter, SCRATCH_BYTES);
    abi::emit_jump(ctx.emitter, "__rt_throw_current");
    ctx.emitter.label(&converted);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, CANDIDATE);
    abi::emit_release_temporary_stack(ctx.emitter, SCRATCH_BYTES);
    // A scalar cell holds the bare value: unbox the candidate, which has the declared type.
    if *target_ty != PhpType::Mixed {
        coerce_ref_cell_store_value(ctx, &PhpType::Mixed, target_ty)?;
    }
    // The candidate is its own owner even when it is the cell's current box (an in-place
    // increment, or an accepted value written back), so the previous owner always retires.
    let previous = match previous {
        RefCellStorePrevious::Retire => RefCellStorePrevious::RetireAcquired,
        other => other,
    };
    publish_current_ref_cell_value(ctx, slot, target_ty, previous)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&ordinary);
    Ok(Some(done))
}
