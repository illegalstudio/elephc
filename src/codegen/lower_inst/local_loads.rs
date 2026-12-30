//! Purpose:
//! Lowers scalar comparisons and local or ref-cell loads.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.
//! - EIR construction and codegen share the local-storage compatibility predicate.

use super::*;

/// Lowers a signed integer comparison into a boolean result value.
pub(super) fn lower_int_compare(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let predicate = immediate_operands::emit_int_compare(ctx, inst)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!(                                   // materialize the predicate result as 0 or 1
                "cset {}, {}",
                result_reg,
                aarch64_condition(predicate)?
            ));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!(                                   // materialize the predicate result in the low byte
                "set{} al", x86_64_condition(predicate)?
            ));
            ctx.emitter.instruction(&format!(                                   // widen the predicate byte into the integer result register
                "movzx {}, al", result_reg
            ));
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers an addressable local load into the result register and SSA destination slot.
pub(super) fn lower_load_local(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("load_local missing result value"))?;
    ctx.load_local_to_result(slot)?;
    // The slot's box type, so a `?ptr<T>` slot boxed for a `mixed` result reads null for 0.
    let source_ty = ctx.local_mixed_box_type(slot)?;
    let result_ty = ctx.value_php_type(result)?;
    if pointer_slot_read_as_null(&source_ty, &result_ty)
        && ctx.current_load_reads_stored_null(slot)
    {
        // A pointer slot keeps its storage when `null` is stored into it, so it now holds a zero
        // pointer: `$o = new C; if ($c) { $o = null; }` followed by a tail DCE copied into both
        // arms reads it back typed `null`. The null store provably reaches this load, so it
        // materializes PHP's null sentinel. Without that proof the `null` view may be a stale
        // fact over a live pointer, and the coercion below keeps refusing it.
        let result_reg = abi::int_result_reg(ctx.emitter);
        elephc_memoir::values::scalar_storage::emit_load_null_sentinel(ctx.emitter, result_reg);
        return ctx.store_result_value(result);
    }
    if source_ty.codegen_repr() == PhpType::Mixed
        && projection_can_borrow(ctx, result, &result_ty.codegen_repr())
    {
        coerce_borrowed_ref_cell_local(ctx, &source_ty, &result_ty)?;
    } else {
        coerce_loaded_local_to_result_type(ctx, &source_ty, &result_ty)?;
    }
    ctx.store_result_value(result)
}

/// A short-lived projection can borrow when the consumer retains it, only compares it,
/// or replaces it with a fresh projection from the receiver place. Never extend that
/// borrow past a branch or an operation that can replace the source slot.
fn projection_can_borrow(ctx: &FunctionContext<'_>, result: ValueId, ty: &PhpType) -> bool {
    use crate::ir::{Op, RuntimeCallTarget, RuntimeFnId};
    if !matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable | PhpType::Object(_)) {
        return false;
    }
    let function = ctx.function;
    let Some(mut tail) = function.blocks.iter().find_map(|block| {
        let mut instructions = block.instructions.iter().filter_map(|id| function.instruction(*id));
        instructions.find(|inst| inst.result == Some(result))?;
        Some(instructions)
    }) else { return false; };
    let Some(first) = tail.find(|inst| !matches!(inst.op, Op::Nop | Op::ConstI64 | Op::ConstStr)) else {
        return false;
    };
    if !first.operands.contains(&result) { return false; }
    let reload = matches!(ty, PhpType::AssocArray { .. })
        && first.operands.first() == Some(&result)
        && (first.op == Op::LoadArrayElemRefCell || matches!(first.immediate,
            Some(Immediate::RuntimeCall(
                RuntimeCallTarget::Function(RuntimeFnId::ArrayUnshift)
                | RuntimeCallTarget::ProfiledFunction { target: RuntimeFnId::ArrayUnshift, .. }
            ))
        ));
    let compare = matches!(ty, PhpType::Object(_)) && matches!(first.op, Op::StrictEq | Op::StrictNotEq | Op::InstanceOf | Op::IsNull | Op::TypePredicate);
    let acquire = first.op == Op::Acquire;
    if matches!(ty, PhpType::Object(_))
        && function.instructions.iter().filter(|i| i.op != Op::Nop && i.operands.contains(&result)).count() != 1
    { return false; }
    if !(reload || compare || acquire) { return false; }
    if function.blocks.iter().any(|block| block.terminator.as_ref()
        .is_some_and(|term| term.used_values().contains(&result))) { return false; }
    function.instructions.iter().filter(|inst| inst.op != Op::Nop && inst.operands.contains(&result)).all(|inst| {
        std::ptr::eq(inst, first) || (acquire && inst.op == Op::Acquire) || (reload && inst.op == Op::Release)
    })
}

/// Lowers `LoadLocalRefCellPtr`: reads the raw managed-cell pointer from a ref-cell owner slot.
///
/// The owner slot stores one pointer word regardless of the cell's payload type, so this load
/// must bypass the payload-typed coercion `LoadLocal` applies. The result is a borrowed address:
/// callers retain the cell themselves when they publish it into another owner.
pub(super) fn lower_load_local_ref_cell_ptr(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let result = inst.result.ok_or_else(|| {
        CodegenIrError::invalid_module("load_local_ref_cell_ptr missing result value")
    })?;
    let offset = ctx.local_offset(slot)?;
    abi::load_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
    ctx.store_int_result_value(result)
}

/// Returns whether a load reads pointer storage that can hold a zero pointer through a `null` view.
fn pointer_slot_read_as_null(source_ty: &PhpType, result_ty: &PhpType) -> bool {
    result_ty.codegen_repr() == PhpType::Void
        && matches!(
            source_ty.codegen_repr(),
            PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Object(_)
                | PhpType::Callable
                | PhpType::Iterable
                | PhpType::Packed(_)
                | PhpType::Buffer(_)
        )
}

/// Lowers an explicit local ref-cell load into the result register and SSA slot.
pub(super) fn lower_load_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_reference_read(ctx, inst, false)
}

/// Copies a reference value into owned Mixed storage without retyping its native payload ABI.
pub(super) fn lower_load_ref_cell_value(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_reference_read(ctx, inst, true)
}

/// Selects raw versus attached local storage and preserves the instruction's ownership contract.
fn lower_reference_read(ctx: &mut FunctionContext<'_>, inst: &Instruction, owned: bool) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("load_ref_cell missing result value"))?;
    let result_ty = ctx.value_php_type(result)?;
    emit_reference_read(ctx, slot, &result_ty, owned)?;
    ctx.store_result_value(result)
}

/// Materializes a reference slot's current payload into the result register.
///
/// The slot may be a raw box, an attached reference cell, or switch representation at run time;
/// each shape reads through its canonical-reference-aware path. The caller publishes the value.
/// A receiver reload after argument evaluation shares this reader so it observes the same
/// payload the original `load_ref_cell` did, rather than a raw first-word load of the cell.
pub(super) fn emit_reference_read(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, result_ty: &PhpType, owned: bool,
) -> Result<()> {
    if ctx.local_ref_cell_representation_is_definite(slot) {
        return load_reference_value(ctx, slot, result_ty, owned);
    }
    if !ctx.local_ref_cell_representation_is_dynamic(slot) {
        let source_ty = ctx.load_raw_local_to_result(slot)?;
        coerce_borrowed_ref_cell_local(ctx, &source_ty, result_ty)?;
        clone_raw_mixed_read(ctx, &source_ty, owned);
        return Ok(());
    }
    let state_offset = ctx.ref_cell_state(slot).ok_or_else(|| {
        CodegenIrError::invalid_module(format!(
            "dynamic ref-cell slot {} has no representation flag",
            slot.as_raw()
        ))
    })?;
    let ref_cell = ctx.next_label("dynamic_load_ref_cell");
    let done = ctx.next_label("dynamic_load_ref_cell_done");
    let state_reg = abi::secondary_scratch_reg(ctx.emitter);
    state_offset.emit_branch_if_attached(ctx.emitter, state_reg, &ref_cell);
    let source_ty = ctx.load_raw_local_to_result(slot)?;
    coerce_borrowed_ref_cell_local(ctx, &source_ty, result_ty)?;
    clone_raw_mixed_read(ctx, &source_ty, owned);
    ctx.emit_branch(&done);
    ctx.emitter.label(&ref_cell);
    load_reference_value(ctx, slot, result_ty, owned)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Concrete-to-Mixed boxing already owns its box; raw Mixed storage needs a detached copy.
fn clone_raw_mixed_read(ctx: &mut FunctionContext<'_>, source_ty: &PhpType, owned: bool) {
    if owned && source_ty.codegen_repr() == PhpType::Mixed {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
    }
}

/// Reads an attached reference with either borrowed projection or independent value semantics.
fn load_reference_value(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, ty: &PhpType, owned: bool,
) -> Result<()> {
    if !owned { return load_ref_cell_local_to_result_as(ctx, slot, ty).map(|_| ()); }
    let payload_ty = ctx.ref_cell_payload_type(slot)?.codegen_repr();
    let offset = ctx.local_offset(slot)?;
    let pointer = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, pointer, offset);
    super::reference_payloads::load_owned_mixed(ctx, pointer, &payload_ty)
}

/// Keeps a ref-cell read borrowed on the raw side of a conditional promotion.
/// The cell path already borrows its payload; a flow-proven heap view from an unpromoted
/// Mixed box must borrow the payload directly instead of adding a lease or string copy.
pub(super) fn coerce_borrowed_ref_cell_local(
    ctx: &mut FunctionContext<'_>,
    source_ty: &PhpType,
    result_ty: &PhpType,
) -> Result<()> {
    if source_ty.codegen_repr() == PhpType::Mixed
        && matches!(result_ty.codegen_repr(), PhpType::Str | PhpType::Array(_)
            | PhpType::AssocArray { .. } | PhpType::Object(_) | PhpType::Callable
            | PhpType::Iterable)
    {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        move_reg_to_int_result(ctx, mixed_unbox_low_payload_reg(ctx));
        return Ok(());
    }
    coerce_loaded_local_to_result_type(ctx, source_ty, result_ty)
}

/// Loads a ref-cell's physical payload before exposing the requested borrowed logical view.
pub(super) fn load_ref_cell_local_to_result_as(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    ty: &PhpType,
) -> Result<PhpType> {
    let result_ty = ty.codegen_repr();
    let payload_ty = ctx.ref_cell_payload_type(slot)?.codegen_repr();
    reject_multiword_ref_param_local(&payload_ty, "load")?;
    let offset = ctx.local_offset(slot)?;
    let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, pointer_reg, offset);
    super::reference_payloads::load_as(ctx, pointer_reg, &payload_ty, &result_ty)?;
    Ok(result_ty)
}

/// Converts a loaded local slot value to the SSA result representation requested by EIR.
pub(in crate::codegen) fn coerce_loaded_local_to_result_type(
    ctx: &mut FunctionContext<'_>,
    source_ty: &PhpType,
    result_ty: &PhpType,
) -> Result<()> {
    let box_ty = crate::types::mixed_box_php_type(source_ty);
    let source_ty = source_ty.codegen_repr();
    let result_ty = result_ty.codegen_repr();
    if crate::ir::local_load_types_share_storage(&source_ty, &result_ty) {
        return Ok(());
    }
    match (&source_ty, &result_ty) {
        // A boxed pointer is an integer-like payload and a boxed null casts to 0, which is the
        // null of a `?ptr<T>` read (a `mixed` static local later holding a pointer).
        (PhpType::Mixed, PhpType::Int | PhpType::Pointer(_)) => {
            move_int_result_to_first_arg(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            Ok(())
        }
        (PhpType::Mixed, PhpType::Bool) => {
            move_int_result_to_first_arg(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            Ok(())
        }
        (PhpType::Mixed, PhpType::Float) => {
            move_int_result_to_first_arg(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            Ok(())
        }
        (PhpType::Mixed, PhpType::Str) => {
            move_int_result_to_first_arg(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
            Ok(())
        }
        (PhpType::Mixed, PhpType::Array(_))
        | (PhpType::Mixed, PhpType::AssocArray { .. })
        | (PhpType::Mixed, PhpType::Callable)
        | (PhpType::Mixed, PhpType::Object(_)) => {
            emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
            Ok(())
        }
        (PhpType::Mixed, PhpType::Iterable) => {
            emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
            Ok(())
        }
        // A void binding holds one raw container word: zero before the first write, then the
        // container a loop iteration published. Reading it as a hash keeps that word for the
        // auto-vivifier, which reuses the existing table instead of allocating a fresh one.
        (PhpType::Void | PhpType::Never, PhpType::Array(_) | PhpType::AssocArray { .. }) => Ok(()),
        // Flow typing can prove null while the frame retains its earlier container or
        // pointer representation. Materialize PHP null instead of exposing its zero word.
        (PhpType::Mixed | PhpType::Pointer(_) | PhpType::Packed(_)
            | PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_)
            | PhpType::Iterable | PhpType::Buffer(_) | PhpType::Callable, PhpType::Void) => {
            let result = abi::int_result_reg(ctx.emitter);
            elephc_memoir::values::scalar_storage::emit_load_null_sentinel(ctx.emitter, result);
            Ok(())
        }
        (_, PhpType::TaggedScalar) => {
            coerce_loaded_value_to_tagged_scalar(ctx, &source_ty)?;
            Ok(())
        }
        // A local promoted to a `?int` parameter's tagged cell keeps that representation for
        // the whole frame, including accesses lowered BEFORE the call that proved the local
        // concrete. The payload word already is the int or bool the checker proved there (the
        // tag word is the cell's second half), so the concrete view needs no conversion.
        (PhpType::TaggedScalar, PhpType::Int | PhpType::Bool) => Ok(()),
        (PhpType::TaggedScalar, PhpType::Void | PhpType::Never) => {
            let result = abi::int_result_reg(ctx.emitter);
            elephc_memoir::values::scalar_storage::emit_load_null_sentinel(ctx.emitter, result);
            Ok(())
        }
        // A `?ptr<T>` source keeps its union, so address 0 is PHP null.
        (_, PhpType::Mixed) => {
            emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
            Ok(())
        }
        _ => Err(CodegenIrError::unsupported(format!(
            "local load from PHP type {:?} as {:?}",
            source_ty, result_ty
        ))),
    }
}
