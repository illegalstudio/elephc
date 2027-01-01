//! Purpose:
//! Lowers globals, extern globals, constants, Mixed boxing, and invoker ref markers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;
use crate::codegen_support::emit::Emitter;

/// Returns whether `symbol`'s hash of type `ty` sits inside a boxed superglobal cell.
pub(in crate::codegen) fn symbol_holds_boxed_hash(module: &Module, symbol: &str, ty: &PhpType) -> bool {
    module.web
        && matches!(ty.codegen_repr(), PhpType::AssocArray { .. })
        && crate::superglobals::SUPERGLOBALS.iter().any(|name| {
            crate::superglobals::is_boxed_superglobal(name) && ir_global_symbol(name) == symbol
        })
}

/// Loads into `register` the address of the container word a global owns: the symbol itself,
/// or the hash word of the cell a boxed superglobal holds. Calls nothing, so it is only valid
/// after a typed load of that global in the same function has published a private cell.
pub(in crate::codegen) fn emit_global_container_address(
    emitter: &mut Emitter,
    module: &Module,
    register: &str,
    symbol: &str,
    ty: &PhpType,
) {
    if symbol_holds_boxed_hash(module, symbol, ty) {
        abi::emit_load_symbol_to_reg(emitter, register, symbol, 0);
        let step = match emitter.target.arch {
            crate::codegen::platform::Arch::AArch64 => format!("add {register}, {register}, #8"),
            crate::codegen::platform::Arch::X86_64 => format!("add {register}, 8"),
        };
        emitter.instruction(&step);                                             // step over the cell's tag to its hash word
    } else {
        abi::emit_symbol_address(emitter, register, symbol);
    }
}

/// Leaves in the result register the address of a boxed superglobal's hash word.
fn emit_superglobal_slot(ctx: &mut FunctionContext<'_>, symbol: &str) {
    let argument = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_symbol_address(ctx.emitter, argument, symbol);
    abi::emit_call_label(ctx.emitter, "__rt_superglobal_slot");
}

/// Borrows a boxed global symbol slot without promoting an uninitialized function local.
pub(super) fn lower_load_global_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    // A `static` names its frame slot; its symbol is a boxed cell like a global's.
    if matches!(inst.immediate, Some(Immediate::LocalSlot(_))) {
        let symbol = super::static_locals::static_local_value_symbol(ctx, inst)?;
        ctx.data.add_reference_cell_global(symbol.clone());
        abi::emit_symbol_address(ctx.emitter, abi::int_result_reg(ctx.emitter), &symbol);
        return store_if_result(ctx, inst);
    }
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let symbol = ir_global_symbol(&name);
    // The second word is reserved for the same persistent reference wrapper protocol as statics.
    if ctx.module.web && crate::superglobals::is_superglobal(&name) {
        ctx.data.add_comm(symbol.clone(), 16);
    } else {
        ctx.data.add_reference_cell_global(symbol.clone());
    }
    if ctx.module.web && crate::superglobals::is_boxed_superglobal(&name) {
        // The whole cell binds a boxed parameter; anything else wants the hash word inside it.
        let cell = inst.result
            .map(|result| ctx.value_php_type(result))
            .transpose()?
            .is_some_and(|ty| matches!(ty, PhpType::Pointer(Some(_))));
        emit_superglobal_slot(ctx, &symbol);
        if cell {
            abi::emit_symbol_address(ctx.emitter, abi::int_result_reg(ctx.emitter), &symbol);
        }
    } else {
        abi::emit_symbol_address(ctx.emitter, abi::int_result_reg(ctx.emitter), &symbol);
    }
    // Binding a reference to the global creates its symbol-table entry even when the value
    // stays null, so `$GLOBALS` must list it and a direct read must not warn.
    emit_global_written_marker(ctx, &name, 1);
    store_if_result(ctx, inst)
}

/// Lowers a global storage load into the result register and SSA destination slot.
pub(super) fn lower_load_global(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let symbol = ir_global_symbol(&name);
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("load_global missing result value"))?;
    let ty = ctx.value_php_type(result)?;
    let referenced = ty.codegen_repr() == PhpType::Mixed
        && ctx.shared.global_has_reference(ctx.module, &name);
    if ctx.module.web
        && crate::superglobals::is_boxed_superglobal(&name)
        && matches!(ty.codegen_repr(), PhpType::AssocArray { .. })
    {
        ctx.data.add_comm(symbol.clone(), 16);
        emit_superglobal_slot(ctx, &symbol);
        let reg = abi::int_result_reg(ctx.emitter);
        abi::emit_load_from_address(ctx.emitter, reg, reg, 0);
        return store_if_result(ctx, inst);
    }
    ctx.data.add_comm(
        symbol.clone(),
        if referenced { 16 } else { ty.codegen_repr().stack_size().max(8) },
    );
    abi::emit_load_symbol_to_result(ctx.emitter, &symbol, &ty);
    if referenced {
        // A by-value use must see the current value: retaining the persistent wrapper itself
        // would make the copy another alias of the global.
        abi::emit_call_label(ctx.emitter, "__rt_mixed_deref");
    }
    store_if_result(ctx, inst)
}

/// Lowers a global storage store from one SSA operand.
pub(super) fn lower_store_global(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let symbol = ir_global_symbol(&name);
    let value = expect_operand(inst, 0)?;
    let ty = ctx.load_value_to_result(value)?;
    if ctx.module.web
        && crate::superglobals::is_boxed_superglobal(&name)
        && matches!(ty.codegen_repr(), PhpType::AssocArray { .. })
    {
        ctx.data.add_comm(symbol.clone(), 16);
        let release_previous = !global_store_publishes_consumed_container(ctx, value);
        let result = abi::int_result_reg(ctx.emitter);
        abi::emit_push_reg(ctx.emitter, result);
        emit_superglobal_slot(ctx, &symbol);
        let slot = abi::symbol_scratch_reg(ctx.emitter);
        let previous = abi::secondary_scratch_reg(ctx.emitter);
        ctx.emitter.instruction(&format!("mov {slot}, {result}"));              // keep the hash word's address
        abi::emit_pop_reg(ctx.emitter, result);
        abi::emit_load_from_address(ctx.emitter, previous, slot, 0);
        abi::emit_store_to_address(ctx.emitter, result, slot, 0);
        if release_previous {
            ctx.emitter.instruction(&format!("mov {result}, {previous}"));      // release the replaced hash
            abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
        }
        emit_global_written_marker(ctx, &name, 1);
        return Ok(());
    }
    let store_ty = if ctx.module.web && crate::superglobals::is_superglobal(&name) {
        ty.codegen_repr()
    } else {
        let source_ty = ty.codegen_repr();
        if source_ty != PhpType::Mixed {
            // The declared type for a `?ptr<T>`, so address 0 boxes as PHP null.
            let box_ty = ctx.mixed_box_type(value)?;
            if ctx.value_can_transfer_ownership_to_consumer(value)?
                || global_store_owns_persisted_string(ctx, value, &source_ty)
            {
                emit_box_current_owned_value_as_mixed(ctx.emitter, &box_ty);
            } else {
                emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
            }
        }
        PhpType::Mixed
    };
    let referenced = store_ty == PhpType::Mixed
        && ctx.shared.global_has_reference(ctx.module, &name);
    ctx.data.add_comm(symbol.clone(), if referenced { 16 } else { store_ty.codegen_repr().stack_size().max(8) });
    if referenced {
        let prefix = ctx.next_label("global_reference_publish");
        crate::codegen_support::runtime::reference_cells::publish_mixed_symbol(
            ctx.emitter, &symbol, true, None, &prefix,
        );
    } else {
        let release_previous = store_ty == PhpType::Mixed
            || !global_store_publishes_consumed_container(ctx, value);
        abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &store_ty, release_previous);
    }
    // A store defines the global even when the value is null; `$GLOBALS` and the
    // undefined-global diagnostic key off this marker, not the payload.
    emit_global_written_marker(ctx, &name, 1);
    Ok(())
}

/// Recognizes the container a write fetch returned after consuming the symbol's own reference.
///
/// The fetch grows or separates the hash the symbol holds and hands back the pointer to publish,
/// often the same one. Only a request superglobal keeps that raw hash in its symbol; any other
/// global publishes a fresh box and still retires the previous one.
fn global_store_publishes_consumed_container(ctx: &FunctionContext<'_>, value: ValueId) -> bool {
    let Some(value_ref) = ctx.function.value(value) else { return false; };
    let ValueDef::Instruction { inst, .. } = value_ref.def else { return false; };
    let Some(producer) = ctx.function.instruction(inst) else { return false; };
    producer.op == Op::RuntimeCall
        && matches!(
            producer.immediate,
            Some(Immediate::RuntimeCall(
                crate::ir::RuntimeCallTarget::ArrayFetchForWrite
                    | crate::ir::RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed
            ))
        )
        && matches!(value_ref.php_type.codegen_repr(), PhpType::AssocArray { .. })
}

/// Recognizes an owned string whose sole payload owner must move into the global box.
fn global_store_owns_persisted_string(ctx: &FunctionContext<'_>, value: ValueId, ty: &PhpType) -> bool {
    if ty != &PhpType::Str { return false; }
    let Some(value_ref) = ctx.function.value(value) else { return false; };
    let ValueDef::Instruction { inst, .. } = value_ref.def else { return false; };
    let Some(producer) = ctx.function.instruction(inst) else { return false; };
    (matches!(producer.op, Op::Acquire | Op::StrPersist)
        || (producer.op == Op::RuntimeCall
            && producer.immediate == Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::ExecutablePath))))
        && !ctx.function.instructions.iter().any(|inst| {
            inst.op == Op::Release && inst.operands.first().copied() == Some(value)
        })
}

/// Lowers a C extern global load into the EIR result slot.
pub(super) fn lower_extern_global_load(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("extern_global_load missing result value"))?;
    let ty = ctx.value_php_type(result)?;
    let symbol = ctx.emitter.target.extern_symbol(name);
    match ty.codegen_repr() {
        PhpType::Bool
        | PhpType::Int
        | PhpType::Resource(_)
        | PhpType::Pointer(_)
        | PhpType::Buffer(_)
        | PhpType::Packed(_)
        | PhpType::Callable => {
            abi::emit_load_extern_symbol_to_reg(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                &symbol,
                0,
            );
        }
        PhpType::Float => {
            abi::emit_load_extern_symbol_to_reg(
                ctx.emitter,
                abi::float_result_reg(ctx.emitter),
                &symbol,
                0,
            );
        }
        PhpType::Str => {
            abi::emit_load_extern_symbol_to_reg(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                &symbol,
                0,
            );
            abi::emit_call_label(ctx.emitter, "__rt_cstr_to_str");
        }
        other => {
            ctx.emitter.comment(&format!(
                "WARNING: unsupported extern global load for ${} with PHP type {:?}",
                name, other
            ));
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers a C extern global store from one SSA operand.
pub(super) fn lower_extern_global_store(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let value = expect_operand(inst, 0)?;
    let ty = ctx.load_value_to_result(value)?.codegen_repr();
    let symbol = ctx.emitter.target.extern_symbol(&name);
    match ty {
        PhpType::Bool
        | PhpType::Int
        | PhpType::Resource(_)
        | PhpType::Pointer(_)
        | PhpType::Buffer(_)
        | PhpType::Packed(_)
        | PhpType::Callable => {
            abi::emit_store_reg_to_extern_symbol(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                &symbol,
                0,
            );
        }
        PhpType::Float => {
            abi::emit_store_reg_to_extern_symbol(
                ctx.emitter,
                abi::float_result_reg(ctx.emitter),
                &symbol,
                0,
            );
        }
        PhpType::Str => {
            abi::emit_call_label(ctx.emitter, "__rt_str_to_cstr");
            abi::emit_store_reg_to_extern_symbol(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                &symbol,
                0,
            );
        }
        other => {
            ctx.emitter.comment(&format!(
                "WARNING: unsupported extern global store for ${} with PHP type {:?}",
                name, other
            ));
        }
    }
    Ok(())
}

/// Lowers an integer constant into the canonical integer result register and slot.
pub(super) fn lower_const_i64(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_i64(inst)?;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), value);
    store_if_result(ctx, inst)
}

/// Lowers a boolean constant into the canonical integer result register and slot.
pub(super) fn lower_const_bool(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = i64::from(expect_bool(inst)?);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), value);
    store_if_result(ctx, inst)
}

/// Lowers a null constant to the selected one-word or tagged-scalar representation.
pub(super) fn lower_const_null(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.result_php_type.codegen_repr() == PhpType::TaggedScalar {
        crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
    } else {
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            0x7fff_ffff_ffff_fffe,
        );
    }
    store_if_result(ctx, inst)
}

/// Lowers explicit Mixed boxing for scalar, string, object, and existing Mixed operands.
pub(super) fn lower_mixed_box(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if let Some(cell) = inst.result.and_then(|value| ctx.numeric_cell_offsets.get(&value).copied()) {
        return super::arithmetic::stack_cell::lower_box(ctx, inst, cell);
    }
    let value = expect_operand(inst, 0)?;
    let source_ty = ctx.load_value_to_result(value)?;
    let raw_source_ty = ctx.raw_value_php_type(value)?;
    let box_ty = mixed_box_payload_type(source_ty, raw_source_ty);
    box_loaded_value_as_mixed(ctx, value, &box_ty);
    store_if_result(ctx, inst)
}

/// Produces an owned Mixed cell whose storage is independent from the assignment source.
///
/// Lowering initially inserts `MixedClone` for a boxed result, but optimization may narrow its
/// producer to a scalar constant. The final SSA storage type is authoritative: clone an existing
/// Mixed cell, otherwise box the current scalar, string, heap payload, or tagged nullable value.
pub(super) fn lower_mixed_clone(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    // A proven numeric clone owns a frame cell; it copies the tag and payload there.
    if let Some(cell) = inst.result.and_then(|value| ctx.numeric_cell_offsets.get(&value).copied()) {
        return super::arithmetic::stack_cell::lower_clone(ctx, inst, cell);
    }
    let value = expect_operand(inst, 0)?;
    let source_ir_type = ctx.value_ir_type(value)?;
    if matches!(
        source_ir_type,
        crate::ir::IrType::Heap(crate::ir::IrHeapKind::Mixed | crate::ir::IrHeapKind::Union)
    ) {
        load_value_to_first_int_arg(ctx, value)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
    } else {
        let source_ty = ctx.load_value_to_result(value)?;
        let raw_source_ty = ctx.raw_value_php_type(value)?;
        let box_ty = mixed_box_payload_type(source_ty, raw_source_ty);
        box_loaded_value_as_mixed(ctx, value, &box_ty);
    }
    store_if_result(ctx, inst)
}

/// Boxes a loaded value while keeping borrowed string-offset bytes outside managed heap headers.
pub(in crate::codegen::lower_inst) fn box_loaded_value_as_mixed(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    box_ty: &PhpType,
) {
    let staged = if box_ty.codegen_repr() == PhpType::Str {
        let (pointer_reg, length_reg) = abi::string_result_regs(ctx.emitter);
        super::ownership::stage_string_byte_view(ctx, value, pointer_reg, length_reg)
    } else {
        false
    };
    emit_box_current_value_as_mixed(ctx.emitter, box_ty);
    super::ownership::release_string_byte_stage(ctx, staged);
}

/// Selects the runtime boxing strategy without losing erased array-layout metadata.
fn mixed_box_payload_type(source_ty: PhpType, raw_source_ty: PhpType) -> PhpType {
    if matches!(
        &source_ty,
        PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed
    ) {
        // `Array<Mixed>` is the raw ABI used for PHP arrays whose runtime storage may already
        // be associative. Reuse the iterable boxer so the owned Mixed cell records tag 4 or 5
        // from the payload's heap kind instead of stamping every value as indexed storage.
        PhpType::Iterable
    } else if matches!(raw_source_ty, PhpType::Resource(_))
        || crate::types::is_nullable_pointer_type(&raw_source_ty)
    {
        // A resource keeps its tag, and a `?ptr<T>` its null member (address 0 boxes as null).
        raw_source_ty
    } else {
        source_ty
    }
}

/// Lowers an invoker-only by-reference argument marker for descriptor calls.
pub(super) fn lower_invoker_ref_arg(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let source_ty = ctx.local_php_type(slot)?.codegen_repr();
    let ref_cell_reg = abi::secondary_scratch_reg(ctx.emitter);
    let marker_tag_reg = abi::tertiary_scratch_reg(ctx.emitter);
    let source_tag_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.materialize_local_storage_address(slot, ref_cell_reg)?;
    abi::emit_load_int_immediate(
        ctx.emitter,
        marker_tag_reg,
        callable_invoker_args::INVOKER_ARG_REF_CELL_TAG,
    );
    abi::emit_load_int_immediate(
        ctx.emitter,
        source_tag_reg,
        if matches!(source_ty, PhpType::TaggedScalar) {
            callable_invoker_args::INVOKER_ARG_TAGGED_SCALAR_SOURCE
        } else { crate::codegen::runtime_value_tag(&source_ty) as i64 },
    );
    ctx.emitter.comment("cufa_invoker_ref_cell");
    emit_box_runtime_payload_as_mixed(ctx.emitter, marker_tag_reg, ref_cell_reg, source_tag_reg);
    store_if_result(ctx, inst)
}

/// Returns the marker symbol for one program global.
fn global_written_symbol(name: &str) -> String {
    crate::names::ir_global_written_symbol(name)
}

/// Emits a write of `value` to a program global's written marker.
fn emit_global_written_marker(ctx: &mut FunctionContext<'_>, name: &str, value: i64) {
    let marker = global_written_symbol(name);
    ctx.data.add_comm(marker.clone(), 8);
    abi::emit_store_imm_to_symbol(ctx.emitter, &marker, 0, value);
}

/// Lowers the `global_written` probe into the result register.
pub(super) fn lower_global_written(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("global_written missing result value"))?;
    let marker = global_written_symbol(&name);
    ctx.data.add_comm(marker.clone(), 8);
    abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), &marker, 0);
    ctx.store_result_value(result)
}

/// Lowers the `mark_global_written` marker set used by a `global` declaration.
pub(super) fn lower_mark_global_written(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    emit_global_written_marker(ctx, &name, 1);
    Ok(())
}

/// Lowers the `clear_global_written` marker reset after an unset.
pub(super) fn lower_clear_global_written(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    emit_global_written_marker(ctx, &name, 0);
    Ok(())
}

/// Detaches a program global from its PHP reference set ahead of the null store of an `unset`.
///
/// Stores publish through a persistent wrapper, so without this the null would reach every
/// alias. Only the symbol's share is dropped: other owners keep the wrapper and its value.
/// The symbol is cleared first, because releasing the last share can run a destructor.
pub(super) fn lower_detach_global_reference(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    if !ctx.shared.global_has_reference(ctx.module, &name) {
        return Ok(());
    }
    let symbol = ir_global_symbol(&name);
    ctx.data.add_comm(symbol.clone(), 16);
    let result = abi::int_result_reg(ctx.emitter);
    let done = ctx.next_label("global_reference_detached");
    abi::emit_load_symbol_to_reg(ctx.emitter, result, &symbol, 0);
    abi::emit_call_label(ctx.emitter, "__rt_reference_is");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, &symbol, 0);
    abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 0);
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    ctx.emitter.label(&done);
    Ok(())
}
