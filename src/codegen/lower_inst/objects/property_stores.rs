//! Purpose:
//! Emits declared and reference-property stores with balanced ownership.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Promoted by-reference parameters retain their original ref-cell aliasing.
//! - Promoted properties cannot publish an active boxed-walk entry borrow.

use super::*;

/// Rebinds a declared reference property to an existing managed reference cell.
pub(in crate::codegen::lower_inst) fn lower_bind_prop_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let source_cell = expect_operand(inst, 1)?;
    let property = property_name_immediate(ctx, inst)?.to_string();
    let slot = resolve_property_slot(ctx, object, &property, inst)?;
    if !slot.is_reference {
        return Err(CodegenIrError::unsupported(format!(
            "bind_prop_ref_cell on non-reference property {}::${}",
            slot.class_name, slot.property
        )));
    }
    let object_reg = abi::symbol_scratch_reg(ctx.emitter);
    let source_reg = abi::secondary_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, object_reg)?;
    abi::emit_push_reg(ctx.emitter, object_reg);
    ctx.load_value_to_reg(source_cell, abi::int_result_reg(ctx.emitter))?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::emit_call_label(ctx.emitter, "__rt_ref_cell_incref");
    abi::emit_pop_reg(ctx.emitter, source_reg);
    abi::emit_pop_reg(ctx.emitter, object_reg);

    abi::emit_push_reg(ctx.emitter, object_reg);
    abi::emit_push_reg(ctx.emitter, source_reg);
    abi::emit_load_from_address(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        object_reg,
        slot.offset,
    );
    abi::emit_release_local_ref_cell(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        &slot.php_type,
    );
    abi::emit_pop_reg(ctx.emitter, source_reg);
    abi::emit_pop_reg(ctx.emitter, object_reg);
    abi::emit_store_to_address(ctx.emitter, source_reg, object_reg, slot.offset);
    abi::emit_store_zero_to_address(ctx.emitter, object_reg, slot.offset + 8);
    Ok(())
}

/// Emits a declared-property store from an SSA value into the object slot.
pub(super) fn emit_property_store(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    slot: &PropertySlot,
    base_reg: &str,
) -> Result<()> {
    if slot.is_packed {
        return emit_packed_field_store(ctx, value, slot, base_reg);
    }
    if slot.is_reference {
        return emit_reference_property_write(ctx, value, slot, base_reg);
    }
    let value_ty = ctx.value_php_type(value)?;
    if is_pointer_sized_property_type(&slot.php_type)
        && is_pointer_slot_null_sentinel(ctx, value, &value_ty)?
    {
        release_previous_property_value(ctx, base_reg, &slot.release_type(), slot.offset, None);
        abi::emit_store_zero_to_address(ctx.emitter, base_reg, slot.offset);
        abi::emit_store_zero_to_address(ctx.emitter, base_reg, slot.offset + 8);
        return Ok(());
    }
    match slot.php_type.codegen_repr() {
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_push_reg(ctx.emitter, base_reg);
            load_property_store_value_to_result(ctx, value, slot)?;
            abi::emit_pop_reg(ctx.emitter, base_reg);
            release_previous_property_value(
                ctx,
                base_reg,
                &slot.php_type,
                slot.offset,
                Some(&slot.php_type),
            );
            abi::emit_store_to_address(ctx.emitter, ptr_reg, base_reg, slot.offset);
            abi::emit_store_to_address(ctx.emitter, len_reg, base_reg, slot.offset + 8);
        }
        PhpType::Float => {
            let float_reg = abi::float_result_reg(ctx.emitter);
            abi::emit_push_reg(ctx.emitter, base_reg);
            load_property_store_value_to_result(ctx, value, slot)?;
            abi::emit_pop_reg(ctx.emitter, base_reg);
            abi::emit_store_to_address(ctx.emitter, float_reg, base_reg, slot.offset);
            abi::emit_store_zero_to_address(ctx.emitter, base_reg, slot.offset + 8);
        }
        PhpType::Bool | PhpType::False | PhpType::Int | PhpType::Void | PhpType::Never => {
            let int_reg = abi::int_result_reg(ctx.emitter);
            abi::emit_push_reg(ctx.emitter, base_reg);
            load_property_store_value_to_result(ctx, value, slot)?;
            abi::emit_pop_reg(ctx.emitter, base_reg);
            if slot.php_type == PhpType::False {
                emit_false_slot_payload_guard(ctx, slot);
            }
            abi::emit_store_to_address(ctx.emitter, int_reg, base_reg, slot.offset);
            abi::emit_store_zero_to_address(ctx.emitter, base_reg, slot.offset + 8);
        }
        PhpType::TaggedScalar => {
            let int_reg = abi::int_result_reg(ctx.emitter);
            let tag_reg = crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter);
            abi::emit_push_reg(ctx.emitter, base_reg);
            load_property_store_value_to_result(ctx, value, slot)?;
            abi::emit_pop_reg(ctx.emitter, base_reg);
            abi::emit_store_to_address(ctx.emitter, int_reg, base_reg, slot.offset);
            abi::emit_store_to_address(ctx.emitter, tag_reg, base_reg, slot.offset + 8);
        }
        ty if is_pointer_sized_property_type(&ty) => {
            abi::emit_push_reg(ctx.emitter, base_reg);
            load_property_store_value_to_result(ctx, value, slot)?;
            abi::emit_pop_reg(ctx.emitter, base_reg);
            publish_pointer_property_then_release_previous(ctx, base_reg, &slot.release_type(), slot.offset);
        }
        _ => {
            return Err(CodegenIrError::unsupported(format!(
                "property store for PHP type {:?}",
                slot.php_type
            )))
        }
    }
    Ok(())
}

/// Republishes a sorted container into the declared property that supplied it.
///
/// Direct `krsort` lowering passes an owning transient which generic builtin cleanup releases
/// after the call. The property therefore retains the final array/hash pointer, releases its old
/// physical container through heap-kind dispatch, and stores the replacement without consulting
/// the declared packed representation. Reference properties perform the same transfer through
/// their object-owned ref-cell. Boxed PHP arrays retain the Mixed cell representation on both sides.
pub(super) fn store_mutated_container_property(
    ctx: &mut FunctionContext<'_>,
    object: crate::ir::ValueId,
    slot: &PropertySlot,
    value: crate::ir::ValueId,
) -> Result<()> {
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    let target_ty = slot.php_type.codegen_repr();
    let raw_pair = matches!(&value_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
        && matches!(&target_ty, PhpType::Array(_) | PhpType::AssocArray { .. });
    let boxed_pair = value_ty == PhpType::Mixed && target_ty == PhpType::Mixed;
    if !raw_pair && !boxed_pair {
        return Err(CodegenIrError::unsupported(format!(
            "mutated container store for {}::${} from PHP type {:?} to {:?}",
            slot.class_name, slot.property, value_ty, slot.php_type
        )));
    }

    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    let value_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(object, base_reg)?;
    abi::emit_push_reg(ctx.emitter, base_reg);
    ctx.load_value_to_reg(value, value_reg)?;
    abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
    abi::emit_pop_reg(ctx.emitter, base_reg);
    if slot.is_reference {
        let pointer_reg = reference_pointer_reg(ctx, base_reg);
        abi::emit_load_from_address(ctx.emitter, pointer_reg, base_reg, slot.offset);
        publish_reference_cell_result_then_release_previous(
            ctx,
            pointer_reg,
            &slot.php_type,
            &value_ty,
        )?;
    } else {
        release_previous_property_value(ctx, base_reg, &slot.release_type(), slot.offset, Some(&value_ty));
        abi::emit_store_to_address(ctx.emitter, value_reg, base_reg, slot.offset);
    }
    Ok(())
}

/// Publishes a container mutated IN PLACE through a borrowed property read.
///
/// The mutation consumed the property's own reference: an in-place write kept it, a
/// copy-on-write split or a growth released the old container and returned one reference to
/// the new one. Either way the slot's reference now IS the returned pointer, so it is stored
/// as-is -- retaining it or releasing the previous occupant would count that reference twice.
/// Only a non-reference declared slot comes here; see `lower_hash_set`.
pub(super) fn store_in_place_container_property(
    ctx: &mut FunctionContext<'_>,
    object: crate::ir::ValueId,
    slot: &PropertySlot,
    value: crate::ir::ValueId,
) -> Result<()> {
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    let value_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(object, base_reg)?;
    abi::emit_push_reg(ctx.emitter, base_reg);
    ctx.load_value_to_reg(value, value_reg)?;
    abi::emit_pop_reg(ctx.emitter, base_reg);
    abi::emit_store_to_address(ctx.emitter, value_reg, base_reg, slot.offset);
    abi::emit_store_zero_to_address(ctx.emitter, base_reg, slot.offset + 8);
    Ok(())
}

/// Emits a promoted constructor-property bind by storing the parameter ref-cell address.
pub(super) fn emit_reference_property_bind(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    slot: &PropertySlot,
    base_reg: &str,
) -> Result<()> {
    abi::emit_push_reg(ctx.emitter, base_reg);
    super::super::materialize_local_ref_arg_address(ctx, value)?;
    abi::emit_pop_reg(ctx.emitter, base_reg);
    emit_reference_property_bind_pointer(ctx, slot, base_reg)
}

/// Binds one reference-property slot to the managed cell pointer in the integer result register.
///
/// `base_reg` holds the receiver. The new cell is retained for the property and the displaced
/// cell is released, so an existing alias keeps its own storage instead of being written through.
pub(super) fn emit_reference_property_bind_pointer(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    base_reg: &str,
) -> Result<()> {
    let pointer_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, pointer_reg);
    abi::emit_push_reg(ctx.emitter, base_reg);
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_is_unmanaged_borrow");
    let safe = ctx.next_label("reference_property_bind_safe");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &safe);
    abi::emit_pop_reg(ctx.emitter, base_reg);
    abi::emit_pop_reg(ctx.emitter, pointer_reg);
    abi::emit_call_label(ctx.emitter, "__rt_unmanaged_reference_escape_error");
    ctx.emitter.label(&safe);
    abi::emit_pop_reg(ctx.emitter, base_reg);
    abi::emit_pop_reg(ctx.emitter, pointer_reg);
    let owns_cell = ctx.module.class_infos.get(&slot.class_name)
        .is_some_and(|class| class.property_slot_owns_reference((slot.offset - 8) / 16));
    if owns_cell {
        abi::emit_push_reg(ctx.emitter, base_reg);
        abi::emit_call_label(ctx.emitter, "__rt_reference_cell_retain_mixed");
        abi::emit_pop_reg(ctx.emitter, base_reg);
        let previous = reference_pointer_reg(ctx, base_reg);
        abi::emit_load_from_address(ctx.emitter, previous, base_reg, slot.offset);
        abi::emit_store_to_address(ctx.emitter, pointer_reg, base_reg, slot.offset);
        abi::emit_store_zero_to_address(ctx.emitter, base_reg, slot.offset + 8);
        abi::emit_reg_move(ctx.emitter, pointer_reg, previous);
        abi::emit_call_label(ctx.emitter, "__rt_reference_cell_release");
        return Ok(());
    }
    abi::emit_store_to_address(ctx.emitter, pointer_reg, base_reg, slot.offset);
    abi::emit_store_zero_to_address(ctx.emitter, base_reg, slot.offset + 8);
    Ok(())
}

/// Returns true for the constructor-promotion bind pattern `$this->x = $x`.
pub(super) fn is_promoted_reference_property_bind(
    ctx: &FunctionContext<'_>,
    object: ValueId,
    value: ValueId,
    slot: &PropertySlot,
) -> Result<bool> {
    if !slot.is_reference
        || !ctx.function.name.rsplit_once("::")
            .is_some_and(|(_, method)| method.eq_ignore_ascii_case("__construct"))
        || !ctx.module.class_infos.get(&slot.class_name)
            .is_some_and(|class| class.promoted_properties.contains(&slot.property))
    {
        return Ok(false);
    }
    let Some(object_source) = loaded_local_source(ctx, object)? else {
        return Ok(false);
    };
    if !local_slot_name_is(ctx, object_source.slot, "this") {
        return Ok(false);
    }
    let Some(value_source) = loaded_local_source(ctx, value)? else {
        return Ok(false);
    };
    if !local_slot_name_is(ctx, value_source.slot, &slot.property) {
        return Ok(false);
    }
    Ok(value_source.is_ref_cell && local_slot_is_by_ref_param(ctx, value_source.slot))
}

/// Returns whether `object` is a load of the method receiver `$this`, which is never null.
pub(super) fn object_is_this_receiver(ctx: &FunctionContext<'_>, object: ValueId) -> Result<bool> {
    Ok(loaded_local_source(ctx, object)?
        .is_some_and(|source| !source.is_ref_cell && local_slot_name_is(ctx, source.slot, "this")))
}

/// Raises PHP's catchable `Error` when the object receiver of a property write is null.
///
/// A receiver can be null at run time even where its static type is a class: an element read
/// that misses its container answers the null sentinel with the element's declared type, so
/// `$objects[5]->count = 2` reaches the store with that sentinel in `base_reg`. Writing through
/// it dereferenced the sentinel and crashed; PHP throws `Error` with `message` instead.
/// `$this` is never null and is not checked.
pub(super) fn emit_null_write_receiver_error(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    base_reg: &str,
    message: &str,
) -> Result<()> {
    if object_is_this_receiver(ctx, object)? {
        return Ok(());
    }
    let null_label = ctx.next_label("prop_write_null_receiver");
    let ok_label = ctx.next_label("prop_write_receiver_ok");
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        base_reg,
        scratch_reg,
        &null_label,
    );
    abi::emit_jump(ctx.emitter, &ok_label);
    ctx.emitter.label(&null_label);
    super::super::exceptions::emit_error(ctx, message);
    ctx.emitter.label(&ok_label);
    Ok(())
}

/// Describes an SSA value that was produced by loading an addressable local slot.
struct LoadedLocalSource {
    slot: LocalSlotId,
    is_ref_cell: bool,
}

/// Resolves a loaded SSA value back to its source local slot when possible.
fn loaded_local_source(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<LoadedLocalSource>> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    let is_ref_cell = match inst_ref.op {
        Op::LoadLocal => false,
        Op::LoadRefCell | Op::LoadRefCellValue => true,
        _ => return Ok(None),
    };
    let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "loaded local value has no local slot immediate",
        ));
    };
    Ok(Some(LoadedLocalSource { slot, is_ref_cell }))
}

/// Returns true when a local slot has the requested PHP source name.
pub(super) fn local_slot_name_is(ctx: &FunctionContext<'_>, slot: LocalSlotId, expected: &str) -> bool {
    ctx.function
        .locals
        .get(slot.as_raw() as usize)
        .and_then(|local| local.name.as_deref())
        .is_some_and(|name| name == expected)
}

/// Returns true when a local slot is the storage slot for a by-reference parameter.
pub(super) fn local_slot_is_by_ref_param(ctx: &FunctionContext<'_>, slot: LocalSlotId) -> bool {
    ctx.function
        .params
        .get(slot.as_raw() as usize)
        .is_some_and(|param| param.by_ref)
}

/// Emits an assignment through a reference property's stored ref-cell pointer.
pub(super) fn emit_reference_property_write(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    slot: &PropertySlot,
    base_reg: &str,
) -> Result<()> {
    abi::emit_push_reg(ctx.emitter, base_reg);
    load_property_store_value_to_result(ctx, value, slot)?;
    abi::emit_pop_reg(ctx.emitter, base_reg);
    if slot.php_type == PhpType::False {
        // The reference path skips the declared-path scalar arm where the payload guard lives,
        // so a `false`-declared reference slot enforces it here: the loaded value is already in
        // the integer-result register (bool payload 0/1), and a mixed source was already
        // refused by the false-slot guard above.
        emit_false_slot_payload_guard(ctx, slot);
    }
    let pointer_reg = reference_pointer_reg(ctx, base_reg);
    abi::emit_load_from_address(ctx.emitter, pointer_reg, base_reg, slot.offset);
    // A slot boxed under a typed declaration already judged and converted the value against the
    // declared type in `load_property_store_value_to_result`, so the cell guard has nothing to add.
    if matches!(slot.php_type.codegen_repr(), PhpType::Mixed) && slot.boxed_declared.is_none() {
        // A reference property that aliases a typed property's own cell (`$this->r = &$x` over a
        // `?int` parameter bound to `int $n`) writes a boxed value into a cell that holds the
        // typed property's representation. php checks the write against every type source of the
        // reference, so the guard sees the boxed source first: it is a no-op unless the cell
        // carries a typed-property rule, and raises php's TypeError for a source the rule refuses
        // (`null` into an `int` property) instead of storing it as raw payload.
        let result = abi::int_result_reg(ctx.emitter);
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_push_reg(ctx.emitter, pointer_reg);
        abi::emit_push_reg(ctx.emitter, base_reg);
        abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), result);
        abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), pointer_reg);
        abi::emit_call_label(ctx.emitter, "__rt_property_reference_store_guard");
        abi::emit_pop_reg(ctx.emitter, base_reg);
        abi::emit_pop_reg(ctx.emitter, pointer_reg);
        abi::emit_pop_reg(ctx.emitter, result);
    }
    publish_reference_cell_result_then_release_previous(
        ctx,
        pointer_reg,
        &slot.php_type,
        &slot.php_type,
    )
}

/// Publishes a reference-property replacement before retiring the old pointee.
///
/// The incoming result and cell address are saved while the old pointer is snapshotted. The new
/// value becomes visible to every alias before cleanup runs user code, and the old owner is then
/// retired through the exception-preserving cleanup boundary.
pub(super) fn publish_reference_cell_result_then_release_previous(
    ctx: &mut FunctionContext<'_>,
    pointer_reg: &str,
    prop_ty: &PhpType,
    incoming_result_ty: &PhpType,
) -> Result<()> {
    let prop_ty = prop_ty.codegen_repr();
    if prop_ty == PhpType::Mixed {
        let done = ctx.next_label("mixed_property_reference_store_slot");
        let scratch = if ctx.emitter.target.arch == Arch::AArch64 { "x12" } else { "r8" };
        let marker = if ctx.emitter.target.arch == Arch::AArch64 { "x13" } else { "rcx" };
        crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot(
            ctx.emitter, pointer_reg, scratch, marker, &done,
        );
    }
    let releases_value =
        matches!(prop_ty, PhpType::Str | PhpType::Callable) || prop_ty.is_refcounted();
    if !releases_value {
        return store_current_result_to_reference_cell(ctx, pointer_reg, &prop_ty);
    }
    abi::emit_push_result_value(ctx.emitter, &incoming_result_ty.codegen_repr());
    abi::emit_push_reg(ctx.emitter, pointer_reg);
    abi::emit_load_from_address(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        pointer_reg,
        0,
    );
    let old_reg = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, old_reg, abi::int_result_reg(ctx.emitter));
    abi::emit_pop_reg(ctx.emitter, pointer_reg);
    restore_property_store_result(ctx, &incoming_result_ty.codegen_repr());
    store_current_result_to_reference_cell(ctx, pointer_reg, &prop_ty)?;
    abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), old_reg);
    if prop_ty == PhpType::Str {
        abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    } else {
        // A declared Array or AssocArray slot can contain either packed or hash storage after
        // by-reference promotion and key sorting. Retire that physical owner through heap-kind
        // dispatch while preserving a destructor exception just like the typed cleanup helper.
        if matches!(prop_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
            abi::emit_unary_cleanup_preserving_exception(
                ctx.emitter,
                "__rt_decref_any",
                abi::int_result_reg(ctx.emitter),
            );
        } else {
            abi::emit_decref_preserving_exception(ctx.emitter, &prop_ty);
        }
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, "__rt_throw_current");
    }
    Ok(())
}

/// Checks a `null` written through a `?int`-shaped reference against the cell's type source.
///
/// A `?T` reference parameter bound to a `T` property shares the property's own cell, whose
/// payload has no representation for `null`. php checks the write against every type source of
/// the reference and throws `Cannot assign null to reference held by property C::$p of type T`;
/// the boxed null goes through the same guard a Mixed write does, which is a no-op for a cell
/// without a typed-property rule. Payload and tag registers and the cell pointer survive.
fn emit_tagged_null_reference_guard(ctx: &mut FunctionContext<'_>, pointer_reg: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    let tag = crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter);
    let skip = ctx.next_label("tagged_null_guard_skip");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #8", tag));               // is the written value null?
            ctx.emitter.instruction(&format!("b.ne {}", skip));                 // only null has no representation in a typed cell
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, 8", tag));                // is the written value null?
            ctx.emitter.instruction(&format!("jne {}", skip));                  // only null has no representation in a typed cell
        }
    }
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_push_reg(ctx.emitter, tag);
    abi::emit_push_reg(ctx.emitter, pointer_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #8");                              // runtime tag 8 = null
            ctx.emitter.instruction("mov x1, #0");                              // no low payload word
            ctx.emitter.instruction("mov x2, #0");                              // no high payload word
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, 8");                              // runtime tag 8 = null
            ctx.emitter.instruction("xor edi, edi");                            // no low payload word
            ctx.emitter.instruction("xor esi, esi");                            // no high payload word
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), result);
    abi::emit_load_from_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), if ctx.emitter.target.arch == Arch::AArch64 { "sp" } else { "rsp" }, 16);
    abi::emit_call_label(ctx.emitter, "__rt_property_reference_store_guard");
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, pointer_reg);
    abi::emit_pop_reg(ctx.emitter, tag);
    abi::emit_pop_reg(ctx.emitter, result);
    ctx.emitter.label(&skip);
}

/// Stores the current result registers into a reference cell.
pub(super) fn store_current_result_to_reference_cell(
    ctx: &mut FunctionContext<'_>,
    pointer_reg: &str,
    prop_ty: &PhpType,
) -> Result<()> {
    match prop_ty.codegen_repr() {
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_store_to_address(ctx.emitter, ptr_reg, pointer_reg, 0);
            abi::emit_store_to_address(ctx.emitter, len_reg, pointer_reg, 8);
        }
        PhpType::Float => {
            abi::emit_store_to_address(
                ctx.emitter,
                abi::float_result_reg(ctx.emitter),
                pointer_reg,
                0,
            );
        }
        PhpType::TaggedScalar => {
            emit_tagged_null_reference_guard(ctx, pointer_reg);
            abi::emit_store_to_address(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                pointer_reg,
                0,
            );
            abi::emit_store_to_address(
                ctx.emitter,
                crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter),
                pointer_reg,
                8,
            );
        }
        ty if is_pointer_sized_property_type(&ty)
            || matches!(
                ty,
                PhpType::Bool | PhpType::Int | PhpType::Void | PhpType::Never
            ) =>
        {
            abi::emit_store_to_address(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                pointer_reg,
                0,
            );
        }
        ty => {
            return Err(CodegenIrError::unsupported(format!(
                "reference property store for PHP type {:?}",
                ty
            )))
        }
    }
    Ok(())
}

/// Returns a scratch register that can hold a reference-cell pointer beside the object base.
pub(super) fn reference_pointer_reg(ctx: &FunctionContext<'_>, base_reg: &str) -> &'static str {
    let symbol_reg = abi::symbol_scratch_reg(ctx.emitter);
    if base_reg == symbol_reg {
        abi::secondary_scratch_reg(ctx.emitter)
    } else {
        symbol_reg
    }
}

/// Releases the old value in a declared property slot before overwriting it.
pub(super) fn release_previous_property_value(
    ctx: &mut FunctionContext<'_>,
    base_reg: &str,
    prop_ty: &PhpType,
    offset: usize,
    preserve_result_ty: Option<&PhpType>,
) {
    let prop_ty = prop_ty.codegen_repr();
    let releases_value =
        matches!(prop_ty, PhpType::Str | PhpType::Callable) || prop_ty.is_refcounted();
    if !releases_value {
        return;
    }
    if let Some(result_ty) = preserve_result_ty {
        abi::emit_push_result_value(ctx.emitter, &result_ty.codegen_repr());
    }
    abi::emit_push_reg(ctx.emitter, base_reg);
    abi::emit_load_from_address(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        base_reg,
        offset,
    );
    match prop_ty {
        PhpType::Str => abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe"),
        PhpType::Callable => callable_descriptor::emit_release_current_descriptor(ctx.emitter),
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            abi::emit_call_label(ctx.emitter, "__rt_decref_any");
        }
        ty => abi::emit_decref_if_refcounted(ctx.emitter, &ty),
    }
    abi::emit_pop_reg(ctx.emitter, base_reg);
    if let Some(result_ty) = preserve_result_ty {
        restore_property_store_result(ctx, &result_ty.codegen_repr());
    }
}

/// Stores the pointer in the result register into a declared slot, then releases what it held.
///
/// The release can run a destructor, and php's destructor already sees the replacement: one
/// that reads the property (`$holder->items[0]` while `$holder->items = [...]` frees the old
/// array's last object) read the slot while its old payload was being freed. `base_reg` and the
/// result register come back unchanged.
fn publish_pointer_property_then_release_previous(
    ctx: &mut FunctionContext<'_>,
    base_reg: &str,
    prop_ty: &PhpType,
    offset: usize,
) {
    let int_reg = abi::int_result_reg(ctx.emitter);
    let previous_reg = if base_reg == abi::secondary_scratch_reg(ctx.emitter) {
        abi::tertiary_scratch_reg(ctx.emitter)
    } else {
        abi::secondary_scratch_reg(ctx.emitter)
    };
    abi::emit_load_from_address(ctx.emitter, previous_reg, base_reg, offset);
    abi::emit_store_to_address(ctx.emitter, int_reg, base_reg, offset);
    abi::emit_store_zero_to_address(ctx.emitter, base_reg, offset + 8);
    let prop_ty = prop_ty.codegen_repr();
    if !(matches!(prop_ty, PhpType::Callable) || prop_ty.is_refcounted()) {
        return;
    }
    abi::emit_push_reg(ctx.emitter, base_reg);
    abi::emit_push_reg(ctx.emitter, int_reg);
    abi::emit_reg_move(ctx.emitter, int_reg, previous_reg);
    match prop_ty {
        PhpType::Callable => callable_descriptor::emit_release_current_descriptor(ctx.emitter),
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            abi::emit_call_label(ctx.emitter, "__rt_decref_any");
        }
        ty => abi::emit_decref_if_refcounted(ctx.emitter, &ty),
    }
    abi::emit_pop_reg(ctx.emitter, int_reg);
    abi::emit_pop_reg(ctx.emitter, base_reg);
}

/// Restores a property-store result value saved around previous-slot release.
pub(super) fn restore_property_store_result(ctx: &mut FunctionContext<'_>, result_ty: &PhpType) {
    match result_ty.codegen_repr() {
        PhpType::Float => {
            abi::emit_pop_float_reg(ctx.emitter, abi::float_result_reg(ctx.emitter));
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
        }
        // Inline tagged storage is a PAIR. Popping one register for it would leave the tag
        // word holding the payload and read every saved null back as a value.
        PhpType::TaggedScalar => {
            let tag_reg = crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter);
            abi::emit_pop_reg_pair(ctx.emitter, abi::int_result_reg(ctx.emitter), tag_reg);
        }
        PhpType::Void | PhpType::Never => {}
        _ => {
            abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        }
    }
}

/// Rejects a non-false payload at a `false`-declared slot with php's catchable `TypeError`.
///
/// `value_php_type()` erases the `False` marker to `Bool` on the way to the store, so the value's
/// own type cannot carry the false-only constraint — the payload check at the store is what keeps
/// `true` out of a `false` slot, exactly as php does (`Cannot assign true to property … of type
/// false`). The value is already materialized in the integer-result register at the call.
pub(super) fn emit_false_slot_payload_guard(ctx: &mut FunctionContext<'_>, slot: &PropertySlot) {
    let ok_label = ctx.next_label("false_slot_ok");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &ok_label);
    super::super::exceptions::emit_type_error(
        ctx,
        &format!(
            "Cannot assign true to property {}::${} of type false",
            slot.class_name, slot.property
        ),
    );
    ctx.emitter.label(&ok_label);
}
