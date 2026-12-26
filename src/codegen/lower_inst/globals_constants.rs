//! Purpose:
//! Lowers globals, extern globals, constants, Mixed boxing, and invoker ref markers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;

/// Borrows a boxed global symbol slot without promoting an uninitialized function local.
pub(super) fn lower_load_global_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let symbol = ir_global_symbol(&name);
    // The second word is reserved for the same persistent reference wrapper protocol as statics.
    ctx.data.add_comm(symbol.clone(), 16);
    abi::emit_symbol_address(ctx.emitter, abi::int_result_reg(ctx.emitter), &symbol);
    // Binding a reference to the global creates its symbol-table entry even when the value
    // stays null, so `$GLOBALS` must list it and a direct read must not warn.
    emit_global_written_marker(ctx, &name, 1);
    store_if_result(ctx, inst)
}

/// Lowers a global storage load into the result register and SSA destination slot.
pub(super) fn lower_load_global(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?;
    let symbol = ir_global_symbol(name);
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("load_global missing result value"))?;
    let ty = ctx.value_php_type(result)?;
    ctx.data
        .add_comm(symbol.clone(), ty.codegen_repr().stack_size().max(8));
    abi::emit_load_symbol_to_result(ctx.emitter, &symbol, &ty);
    store_if_result(ctx, inst)
}

/// Lowers a global storage store from one SSA operand.
pub(super) fn lower_store_global(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let symbol = ir_global_symbol(&name);
    let value = expect_operand(inst, 0)?;
    let ty = ctx.load_value_to_result(value)?;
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
        abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &store_ty, true);
    }
    // A store defines the global even when the value is null; `$GLOBALS` and the
    // undefined-global diagnostic key off this marker, not the payload.
    emit_global_written_marker(ctx, &name, 1);
    Ok(())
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

/// Lowers a runtime `defined()` probe for a constant whose only compiled `define()` sits in
/// a position that may not run: reads the per-name define() flag the runtime guard sets when
/// the call actually executes, so a skipped branch answers false and a taken branch true.
pub(super) fn lower_constant_defined(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("constant_defined missing result value"))?;
    // Same symbol the runtime define() guard writes (scalar_metadata::lower_define), under
    // the lookup key a fetch removes one leading separator to reach. The word carries the
    // winning declaration's storage tag, not a bare 1, so normalize it to a real 0/1 bool:
    // a strict `defined('X') === true` comparison must not see the raw tag.
    let flag = ctx.data.add_request_local_word(crate::names::define_seen_symbol(
        &elephc_builtin_contract::constant_lookup_key(&name),
    ));
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result_reg, &flag, 0);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #0", result_reg));        // compare the raw flag word against zero
            ctx.emitter.instruction(&format!("cset {}, ne", result_reg));       // materialize the nonzero test as a real 0/1 bool
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {}, {}", result_reg, result_reg)); // test the raw flag word against itself
            ctx.emitter.instruction("setne al");                                // materialize the nonzero test in the low byte
            ctx.emitter.instruction(&format!("movzx {}, al", result_reg));      // widen the bool byte into the integer result register
        }
    }
    ctx.store_result_value(result)
}

/// Lowers a raw read of the runtime `define()` flag word: zero when no compiled define ran,
/// otherwise the type tag the winning declaration stored. The result is a plain `I64` (no
/// bool coercion) so fetches can dispatch on the tag.
pub(super) fn lower_constant_define_tag(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("constant_define_tag missing result value"))?;
    let flag = ctx.data.add_request_local_word(crate::names::define_seen_symbol(
        &elephc_builtin_contract::constant_lookup_key(&name),
    ));
    abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), &flag, 0);
    ctx.store_result_value(result)
}
