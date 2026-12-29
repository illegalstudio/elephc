//! Purpose:
//! Lowers function static-local loads, stores, and one-time initializers for
//! the Phase 04 EIR backend.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Static locals are backed by `.comm` symbols and an initialization marker,
//!   so their values persist across function calls without using frame slots.
//! - The initializer expression runs only while the marker is clear: lowering branches
//!   on `static_local_uninitialized` around it, so a constructor or any other side effect
//!   in it happens once, as in PHP. `init_static_local` still checks the marker, because
//!   a recursive call made by the initializer can initialize the slot first; PHP keeps
//!   that innermost value and the outer one is released. Assignments retain refcounted
//!   values before publishing a second owner.
//! - Both symbols come from `crate::names::static_local_symbol()` /
//!   `static_local_init_symbol()`, which encode the (function, variable) pair injectively.
//!   Building them by string concatenation merged unrelated statics onto one cell.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::ir::{Immediate, Instruction, LocalSlot, LocalSlotId, Op, ValueId};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::{coerce_loaded_local_to_result_type, expect_local_slot, expect_operand};
use crate::codegen::{CodegenIrError, Result};

/// Resolved function static-local metadata for symbol-backed storage.
struct StaticLocalSlot {
    name: String,
    php_type: PhpType,
    symbol: String,
    init_symbol: String,
    /// Whether the symbol owns a reference cell holding the value, not the value itself.
    ref_cell: bool,
}

/// Lowers a static-local read into the current result register(s).
pub(super) fn lower_load_static_local(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let slot = resolve_static_local_slot(ctx, inst)?;
    ensure_static_local_type_supported(&slot, inst)?;
    let result = inst.result.ok_or_else(|| {
        CodegenIrError::invalid_module("load_static_local missing result value")
    })?;
    if slot.ref_cell {
        abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), &slot.symbol, 0);
        return ctx.store_int_result_value(result);
    }
    abi::emit_load_symbol_to_result(ctx.emitter, &slot.symbol, &slot.php_type);
    let result_ty = ctx.value_php_type(result)?;
    coerce_loaded_local_to_result_type(ctx, &slot.php_type, &result_ty)?;
    ctx.store_result_value(result)
}

/// Lowers a static-local assignment from one SSA operand into symbol-backed storage.
pub(super) fn lower_store_static_local(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let slot = resolve_static_local_slot(ctx, inst)?;
    ensure_static_local_type_supported(&slot, inst)?;
    ensure_static_local_value_supported(ctx, &slot, value, inst)?;
    let mut loaded_ty = ctx.load_value_to_result(value)?.codegen_repr();
    // Narrow Mixed to Int when the static local slot is Int-typed
    // (from checked integer arithmetic that may overflow to float).
    if matches!(slot.php_type.codegen_repr(), PhpType::Int)
        && matches!(loaded_ty, PhpType::Mixed)
    {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                // x0 already holds the Mixed pointer
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            }
            Arch::X86_64 => {
                // rax holds the Mixed pointer; __rt_mixed_cast_int expects rdi
                ctx.emitter.instruction("mov rdi, rax");                        // move the Mixed pointer into the first SysV argument register
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            }
        }
        // Release the original Mixed box after narrowing.
        // The value SSA still holds the Mixed pointer; reload it and decref.
        // But the narrowed int is in the result reg, so save it first.
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        ctx.load_value_to_result(value)?;
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        loaded_ty = PhpType::Int;
    }
    // A persistent Mixed slot needs a box even when this arm has a concrete scalar or object.
    // The fresh box owns its payload independently of the source SSA value, except for a string:
    // lowering acquired a copy of it for this store and never releases that copy, so the copy
    // moves into the box. Boxing would otherwise duplicate it and leak one string per store.
    if matches!(slot.php_type.codegen_repr(), PhpType::Mixed) && loaded_ty != PhpType::Mixed {
        let box_ty = if matches!(loaded_ty, PhpType::Pointer(_)) { ctx.mixed_box_type(value)? } else { loaded_ty.clone() };
        if loaded_ty == PhpType::Str && ctx.value_can_own_mixed_box_source(value)? {
            crate::codegen::emit_box_current_owned_value_as_mixed(ctx.emitter, &box_ty);
        } else {
            crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
        }
    } else if loaded_ty.is_refcounted() {
        abi::emit_incref_if_refcounted(ctx.emitter, &loaded_ty);
    }
    abi::emit_store_result_to_symbol(ctx.emitter, &slot.symbol, &slot.php_type, true);
    clear_static_local_high_word_if_needed(ctx, &slot);
    Ok(())
}

/// Lowers the "initializer has not run yet" test of a static local: 1 while its marker is
/// clear, 0 once `init_static_local` has set it.
pub(super) fn lower_static_local_uninitialized(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let slot = resolve_static_local_slot(ctx, inst)?;
    let result = inst.result.ok_or_else(|| {
        CodegenIrError::invalid_module("static_local_uninitialized missing result value")
    })?;
    let unset_label = ctx.next_label("static_local_unset");
    let done_label = ctx.next_label("static_local_test_done");
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result_reg, &slot.init_symbol, 0);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &unset_label);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&unset_label);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 1);
    ctx.emitter.label(&done_label);
    ctx.store_result_value(result)
}

/// Lowers a static-local declaration initializer guarded by the per-slot marker.
pub(super) fn lower_init_static_local(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let slot = resolve_static_local_slot(ctx, inst)?;
    ensure_static_local_type_supported(&slot, inst)?;
    if slot.ref_cell {
        return init_static_ref_cell(ctx, value, &slot);
    }
    ensure_static_local_value_supported(ctx, &slot, value, inst)?;
    let initialized_label = ctx.next_label("static_local_initialized");
    let done_label = ctx.next_label("static_local_init_done");
    abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), &slot.init_symbol, 0);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &initialized_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, abi::int_result_reg(ctx.emitter), &slot.init_symbol, 0);
    let mut loaded_ty = ctx.load_value_to_result(value)?.codegen_repr();
    // Narrow Mixed to Int when the static local slot is Int-typed.
    if matches!(slot.php_type.codegen_repr(), PhpType::Int)
        && matches!(loaded_ty, PhpType::Mixed)
    {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov rdi, rax");                        // move the Mixed pointer into the first SysV argument register
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            }
        }
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        ctx.load_value_to_result(value)?;
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        loaded_ty = PhpType::Int;
    }
    // Box Int/Float/Bool/Void as Mixed when the static local slot is Mixed-typed. A pointer
    // word boxes by its declared type, so a null `?ptr<T>` initializer is PHP null.
    if matches!(slot.php_type.codegen_repr(), PhpType::Mixed)
        && !matches!(loaded_ty, PhpType::Mixed)
    {
        let box_ty = if matches!(loaded_ty, PhpType::Pointer(_)) {
            ctx.mixed_box_type(value)?
        } else {
            loaded_ty.clone()
        };
        crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
    }
    let store_ty = slot.php_type.codegen_repr();
    abi::emit_store_result_to_symbol(ctx.emitter, &slot.symbol, &store_ty, false);
    clear_static_local_high_word_if_needed(ctx, &slot);
    abi::emit_jump(ctx.emitter, &done_label);
    // Lowering only evaluates the initializer while the marker is clear, but a recursive call
    // made BY the initializer can set it first. PHP keeps that innermost value, so this one,
    // owned by nobody else, is released.
    ctx.emitter.label(&initialized_label);
    super::ownership::release_value_if_owned(ctx, value)?;
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Retains a freshly promoted reference cell in its static symbol. A recursive initializer may
/// have published a cell first; PHP keeps that one, and the frame still owns this one.
fn init_static_ref_cell(
    ctx: &mut FunctionContext<'_>,
    cell: ValueId,
    slot: &StaticLocalSlot,
) -> Result<()> {
    let done = ctx.next_label("static_ref_cell_init_done");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, &slot.init_symbol, 0);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &done);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, &slot.init_symbol, 0);
    ctx.load_value_to_reg(cell, result)?;
    abi::emit_store_reg_to_symbol(ctx.emitter, result, &slot.symbol, 0);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    ctx.emitter.label(&done);
    Ok(())
}

/// Resolves a local-slot immediate into static-local symbol metadata.
fn resolve_static_local_slot(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<StaticLocalSlot> {
    let slot = expect_local_slot(inst)?;
    let local = local_slot(ctx, slot)?;
    let name = local.name.clone().ok_or_else(|| {
        CodegenIrError::invalid_module(format!("{} static local is missing a source name", inst.op.name()))
    })?;
    let php_type = local.php_type.codegen_repr();
    let ref_cell = local.kind == crate::ir::LocalKind::StaticRefCell;
    let symbol = crate::names::static_local_symbol(&ctx.function.name, &name);
    let init_symbol = crate::names::static_local_init_symbol(&ctx.function.name, &name);
    ctx.data.add_comm(symbol.clone(), 16);
    ctx.data.add_comm(init_symbol.clone(), 8);
    // Record this static so the `--web` `__rt_web_reset` routine can release and
    // zero it between requests. Deduped by symbol inside the recorder, so the
    // repeated resolves on every load/store/init of this static cost nothing.
    ctx.data.record_static_local(crate::codegen::data_section::StaticLocalRecord {
        symbol: symbol.clone(),
        init_symbol: init_symbol.clone(),
        php_type: php_type.clone(),
        ref_cell,
    });
    Ok(StaticLocalSlot {
        name,
        php_type,
        symbol,
        init_symbol,
        ref_cell,
    })
}

/// Returns the EIR local slot metadata for one static-local instruction.
fn local_slot<'a>(
    ctx: &'a FunctionContext<'_>,
    slot: LocalSlotId,
) -> Result<&'a LocalSlot> {
    ctx.function
        .locals
        .get(slot.as_raw() as usize)
        .ok_or_else(|| CodegenIrError::missing_entry("local slot", slot.as_raw()))
}

/// Verifies that this backend slice knows how to represent the static-local type.
fn ensure_static_local_type_supported(slot: &StaticLocalSlot, inst: &Instruction) -> Result<()> {
    let ty = slot.php_type.codegen_repr();
    // A `?ptr<T>` static local is one pointer word (null is address 0).
    if matches!(
        ty,
        PhpType::Bool | PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Void | PhpType::Pointer(_)
    ) || ty.is_refcounted()
    {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
            "{} for static local ${} with PHP type {:?}",
            inst.op.name(),
            slot.name,
            slot.php_type
    )))
}

/// Verifies the assigned value already has the static-local storage representation.
fn ensure_static_local_value_supported(
    ctx: &FunctionContext<'_>,
    slot: &StaticLocalSlot,
    value: ValueId,
    inst: &Instruction,
) -> Result<()> {
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    let slot_ty = slot.php_type.codegen_repr();
    if static_local_value_type_matches(&value_ty, &slot_ty) {
        return Ok(());
    }
    if inst.op == Op::StoreStaticLocal
        && matches!((&value_ty, &slot_ty), (PhpType::Str, PhpType::Mixed))
        && static_local_starts_boxed(ctx, expect_local_slot(inst)?)?
    {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} assigning PHP type {:?} to static local ${} with PHP type {:?}",
        inst.op.name(),
        value_ty,
        slot.name,
        slot.php_type
    )))
}

/// Returns true when a static local is boxed from its initializer on (`static $s;`, `= null`,
/// `= []`), rather than widened to Mixed by a later store.
///
/// The checker boxes a static from the start when a store does not fit its initializer. A store
/// it did not see coming would leave reads typed after the initializer, so it stays a compile
/// error instead of becoming a wrong value.
fn static_local_starts_boxed(ctx: &FunctionContext<'_>, slot: LocalSlotId) -> Result<bool> {
    for inst in &ctx.function.instructions {
        if inst.op != Op::InitStaticLocal || inst.immediate != Some(Immediate::LocalSlot(slot)) {
            continue;
        }
        let initializer = ctx.value_php_type(expect_operand(inst, 0)?)?.codegen_repr();
        if !matches!(initializer, PhpType::Mixed | PhpType::Void) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Returns true when a stored value can use the static-local symbol layout.
fn static_local_value_type_matches(value_ty: &PhpType, slot_ty: &PhpType) -> bool {
    if value_ty == slot_ty {
        return true;
    }
    // PHP coercive mode: Mixed (from checked arithmetic) can be narrowed to Int,
    // and scalars, objects and arrays can be boxed into a Mixed slot.
    if matches!(slot_ty, PhpType::Int) && matches!(value_ty, PhpType::Mixed) {
        return true;
    }
    if matches!(slot_ty, PhpType::Mixed)
        && matches!(
            value_ty,
            PhpType::Int
                | PhpType::Bool
                | PhpType::Void
                | PhpType::Float
                | PhpType::TaggedScalar
                | PhpType::Pointer(_)
                | PhpType::Object(_)
                | PhpType::Array(_)
                | PhpType::AssocArray { .. }
        )
    {
        return true;
    }
    // Any pointer fits a pointer slot once the checker accepted the assignment.
    if matches!((value_ty, slot_ty), (PhpType::Pointer(_), PhpType::Pointer(_))) {
        return true;
    }
    matches!(
        (value_ty, slot_ty),
        (PhpType::Array(value_elem), PhpType::Array(_))
            if matches!(value_elem.codegen_repr(), PhpType::Never | PhpType::Void)
    )
}

/// Clears the unused second word for non-string static-local storage.
fn clear_static_local_high_word_if_needed(ctx: &mut FunctionContext<'_>, slot: &StaticLocalSlot) {
    if !matches!(slot.php_type.codegen_repr(), PhpType::Str | PhpType::TaggedScalar) {
        abi::emit_store_zero_to_symbol(ctx.emitter, &slot.symbol, 8);
    }
}
