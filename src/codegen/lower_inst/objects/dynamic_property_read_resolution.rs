//! Purpose:
//! Resolves runtime property names against stdClass and declared slots.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Candidate type compatibility and miss materialization remain explicit.

use super::*;

/// Loads the raw reference-cell pointer selected by a runtime property name.
pub(in crate::codegen::lower_inst) fn lower_dynamic_prop_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let property_value = expect_operand(inst, 1)?;
    // A receiver typed only `object` holds a raw object pointer of a class known at run time: it
    // takes the class ladder a boxed receiver takes, without the unbox.
    let raw_generic_object = matches!(
        ctx.value_php_type(object)?.codegen_repr(),
        PhpType::Object(ref class_name) if class_name.trim_start_matches('\\').is_empty()
    );
    if raw_generic_object
        || matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
    {
        return lower_mixed_dynamic_prop_ref_cell(ctx, inst, object, property_value, raw_generic_object);
    }
    let class_name = dynamic_property_object_class(ctx, object, inst)?;
    ensure_runtime_dynamic_property_name(ctx, property_value, inst)?;
    if crate::types::checker::builtin_stdclass::is_stdclass(&class_name) {
        // A stdClass property is an entry of its per-instance hash, made a reference in place.
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.load_value_to_reg(object, "x0")?;
                abi::emit_push_reg(ctx.emitter, "x0");
                ctx.load_string_value_to_regs(property_value, "x1", "x2")?;
                abi::emit_pop_reg(ctx.emitter, "x0");
            }
            Arch::X86_64 => {
                ctx.load_value_to_reg(object, "rdi")?;
                abi::emit_push_reg(ctx.emitter, "rdi");
                ctx.load_string_value_to_regs(property_value, "rsi", "rdx")?;
                abi::emit_pop_reg(ctx.emitter, "rdi");
            }
        }
        abi::emit_call_label(ctx.emitter, "__rt_stdclass_prop_ref_cell");
        return store_ref_cell_pointer_result(ctx, inst);
    }
    // A class with no reference property, or one the build without the interpreter never declared (a builtin
    // elephc does not model, such as `SimpleXMLElement`), has no cell to hand out: every name is
    // the miss arm's answer, `0`, which the consumer already takes as "no reference cell". The
    // refusal this replaced sent Symfony's validator `XmlFileLoader` to the interpreter and cost
    // the Symfony demo a whole second compile.
    let known_class = ctx
        .module
        .class_infos
        .contains_key(class_name.trim_start_matches('\\'));
    let slots = if known_class {
        declared_dynamic_property_slots(ctx, &class_name, inst)?
            .into_iter()
            .filter(|slot| slot.is_reference)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    // A name no declared slot matches lives in the runtime class's dynamic-property hash, when
    // it has one (`#[AllowDynamicProperties]`): php creates the entry and binds the reference to
    // it. Answering `0` there bound the alias to nothing, so writes through it were lost.
    let hash_plan = if known_class {
        dynamic_property_runtime_plan_for_class(
            ctx,
            &class_name,
            "",
            PropertyAccessKind::RuntimeWrite,
            inst,
        )?
    } else {
        None
    };
    if slots.is_empty() && hash_plan.is_none() {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        return store_ref_cell_pointer_result(ctx, inst);
    }
    let match_labels = slots
        .iter()
        .map(|slot| ctx.next_label(&format!("dyn_propref_{}", label_fragment(&slot.property))))
        .collect::<Vec<_>>();
    let miss_label = ctx.next_label("dyn_propref_miss");
    let done_label = ctx.next_label("dyn_propref_done");

    let object_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(object, object_reg)?;
    abi::emit_push_reg(ctx.emitter, object_reg);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(property_value, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);

    for (slot, label) in slots.iter().zip(match_labels.iter()) {
        emit_branch_if_dynamic_name_matches(ctx, &slot.property, label);
    }
    abi::emit_jump(ctx.emitter, &miss_label);

    for (slot, label) in slots.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        let base_reg = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_load_temporary_stack_slot(ctx.emitter, base_reg, 16);
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_load_from_address(ctx.emitter, result_reg, base_reg, slot.offset);
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&miss_label);
    match &hash_plan {
        // The receiver is stacked at offset 16 and the name at 0; each arm releases the block.
        Some(plan) => emit_property_runtime_dispatch(
            ctx,
            plan,
            "dyn_propref_hash",
            DispatchStackCleanup(32),
            |ctx, class_id, label| {
                emit_branch_if_stacked_object_class_matches(ctx, class_id, 16, label)
            },
            |ctx, arm| emit_dynamic_hash_ref_cell_arm(ctx, arm, inst),
        )?,
        None => {
            abi::emit_release_temporary_stack(ctx.emitter, 32);
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
    }
    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

/// One arm of a by-class dispatch over dynamic-property storage, for a reference to a name no
/// declared slot holds. The receiver is stacked at offset 16 and the name (pointer, length) at
/// 0; the arm releases that 32-byte block and leaves the cell (or `0`) in the result register.
pub(super) fn emit_dynamic_hash_ref_cell_arm(
    ctx: &mut FunctionContext<'_>,
    arm: &PropertyRuntimeArm,
    inst: &Instruction,
) -> Result<()> {
    if let PropertyRuntimeAction::DynamicHash { hash_offset, .. } = &arm.action {
        emit_dynamic_property_creation_deprecation(
            ctx,
            None,
            &arm.class_name,
            *hash_offset,
            16,
            0,
            inst.span.map_or(0, |span| span.line),
        )?;
        let target = ctx.emitter.target;
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 0), 16);
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), 0);
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), 8);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 3), *hash_offset as i64);
        abi::emit_call_label(ctx.emitter, "__rt_object_hash_prop_ref_cell");
        abi::emit_release_temporary_stack(ctx.emitter, 32);
    } else {
        // No per-instance storage (or a magic `__get` class): no cell, as before.
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    }
    Ok(())
}

/// Binds a reference to the constant-named dynamic property `$object->name` of a declared class
/// with per-instance storage (`#[AllowDynamicProperties]`), publishing the cell as `inst`'s
/// result. Returns `false`, emitting nothing, when no class in the receiver's subtree has that
/// storage.
pub(super) fn lower_named_dynamic_hash_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
) -> Result<bool> {
    let Some(plan) = dynamic_property_runtime_plan_for_class(
        ctx,
        class_name,
        property,
        PropertyAccessKind::DirectWrite,
        inst,
    )?
    else {
        return Ok(false);
    };
    if !plan_has_dynamic_hash(&plan) {
        return Ok(false);
    }
    let object_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(object, object_reg)?;
    abi::emit_push_reg(ctx.emitter, object_reg);
    let (name_label, name_len) = ctx.data.add_string(property.as_bytes());
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &name_label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, name_len as i64);
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    emit_property_runtime_dispatch(
        ctx,
        &plan,
        "named_propref_hash",
        DispatchStackCleanup(32),
        |ctx, class_id, label| emit_branch_if_stacked_object_class_matches(ctx, class_id, 16, label),
        |ctx, arm| emit_dynamic_hash_ref_cell_arm(ctx, arm, inst),
    )?;
    store_ref_cell_pointer_result(ctx, inst)?;
    Ok(true)
}

/// Whether any arm of `plan` stores into a per-instance dynamic-property hash.
fn plan_has_dynamic_hash(plan: &PropertyRuntimePlan) -> bool {
    match plan {
        PropertyRuntimePlan::ByClassId(arms) => arms
            .iter()
            .any(|arm| matches!(arm.action, PropertyRuntimeAction::DynamicHash { .. })),
        other => other
            .fixed_arm()
            .is_some_and(|arm| matches!(arm.action, PropertyRuntimeAction::DynamicHash { .. })),
    }
}

/// Loads the reference cell `$object->$name` selects when the receiver is a boxed `Mixed`
/// (`$r = &$object->$name` with an untyped `$object`, Symfony's `PropertyAccessor`).
///
/// The checker promoted every property this scope can see to a boxed reference cell, so the
/// dispatch is a class-id ladder over the classes owning a visible reference slot, each arm a
/// name ladder over its own slots. A non-object receiver, another class or another name is the
/// miss answer `0`, as for a typed receiver.
fn lower_mixed_dynamic_prop_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property_value: ValueId,
    raw_object: bool,
) -> Result<()> {
    ensure_runtime_dynamic_property_name(ctx, property_value, inst)?;
    let mut owners = Vec::new();
    let class_names = ctx.module.class_infos.keys().cloned().collect::<Vec<_>>();
    for class_name in class_names {
        if crate::types::checker::builtin_stdclass::is_stdclass(&class_name) {
            continue;
        }
        let Some(info) = ctx.module.class_infos.get(&class_name) else {
            continue;
        };
        let class_id = info.class_id;
        let names = info
            .properties
            .iter()
            .filter(|(name, _)| info.reference_properties.contains(name))
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        let mut slots = Vec::new();
        for name in names {
            if let Some(PropertyNameArm::Slot(slot)) =
                resolve_property_reference_arm(ctx, &class_name, &name, inst)?
            {
                if slot.is_reference && slot.php_type.codegen_repr() == PhpType::Mixed {
                    slots.push(slot);
                }
            }
        }
        if !slots.is_empty() {
            owners.push((class_id, slots));
        }
    }
    owners.sort_by_key(|(class_id, _)| *class_id);
    // A stdClass receiver binds an entry of its property hash (`__rt_stdclass_prop_ref_cell`).
    let stdclass_id = ctx
        .module
        .class_infos
        .iter()
        .find(|(name, _)| crate::types::checker::builtin_stdclass::is_stdclass(name))
        .map(|(_, info)| info.class_id);

    let int_reg = abi::int_result_reg(ctx.emitter);
    if owners.is_empty() && stdclass_id.is_none() {
        abi::emit_load_int_immediate(ctx.emitter, int_reg, 0);
        return store_ref_cell_pointer_result(ctx, inst);
    }
    let not_object_label = ctx.next_label("mixed_dyn_propref_not_object");
    let miss_label = ctx.next_label("mixed_dyn_propref_miss");
    let done_label = ctx.next_label("mixed_dyn_propref_done");
    let class_labels = owners
        .iter()
        .map(|(class_id, _)| ctx.next_label(&format!("mixed_dyn_propref_class_{class_id}")))
        .collect::<Vec<_>>();

    ctx.load_value_to_reg(object, int_reg)?;
    if raw_object {
        abi::emit_branch_if_int_result_zero(ctx.emitter, &not_object_label);
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        super::mixed_property_reads::emit_mixed_object_payload_or_null(ctx, &not_object_label);
    }
    abi::emit_push_reg(ctx.emitter, int_reg);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(property_value, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 16);
    let mut class_ids = owners.iter().map(|(class_id, _)| *class_id).collect::<Vec<_>>();
    let mut dispatch_labels = class_labels.clone();
    let stdclass_label = stdclass_id.map(|class_id| {
        let label = ctx.next_label("mixed_dyn_propref_stdclass");
        class_ids.push(class_id);
        dispatch_labels.push(label.clone());
        label
    });
    super::mixed_property_reads::emit_mixed_property_class_dispatch(
        ctx,
        &class_ids,
        &dispatch_labels,
        &miss_label,
        &miss_label,
    );
    if let Some(label) = &stdclass_label {
        ctx.emitter.label(label);
        let (object_reg, ptr_reg, len_reg) = match ctx.emitter.target.arch {
            Arch::AArch64 => ("x0", "x1", "x2"),
            Arch::X86_64 => ("rdi", "rsi", "rdx"),
        };
        abi::emit_load_temporary_stack_slot(ctx.emitter, object_reg, 16);
        abi::emit_load_temporary_stack_slot(ctx.emitter, ptr_reg, 0);
        abi::emit_load_temporary_stack_slot(ctx.emitter, len_reg, 8);
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        abi::emit_call_label(ctx.emitter, "__rt_stdclass_prop_ref_cell");
        abi::emit_jump(ctx.emitter, &done_label);
    }

    for ((_, slots), class_label) in owners.iter().zip(class_labels.iter()) {
        ctx.emitter.label(class_label);
        let slot_labels = slots
            .iter()
            .map(|slot| ctx.next_label(&format!("mixed_dyn_propref_{}", label_fragment(&slot.property))))
            .collect::<Vec<_>>();
        for (slot, label) in slots.iter().zip(slot_labels.iter()) {
            emit_branch_if_dynamic_name_matches(ctx, &slot.property, label);
        }
        abi::emit_jump(ctx.emitter, &miss_label);
        for (slot, label) in slots.iter().zip(slot_labels.iter()) {
            ctx.emitter.label(label);
            let base_reg = abi::symbol_scratch_reg(ctx.emitter);
            abi::emit_load_temporary_stack_slot(ctx.emitter, base_reg, 16);
            abi::emit_load_from_address(ctx.emitter, int_reg, base_reg, slot.offset); // load the matched slot's reference-cell pointer
            abi::emit_release_temporary_stack(ctx.emitter, 32);
            abi::emit_jump(ctx.emitter, &done_label);
        }
    }

    ctx.emitter.label(&miss_label);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    ctx.emitter.label(&not_object_label);
    // Never a zero cell pointer: the alias would dereference it (see the message's doc). A
    // `stdClass` or undeclared name lands here too -- per-instance hash references are not
    // supported yet.
    super::super::exceptions::emit_error(ctx, super::known_property_reads::REFERENCE_WITHOUT_CELL_MESSAGE);
    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Lowers a runtime-name dynamic property read from a statically known `stdClass`.
pub(super) fn lower_runtime_dynamic_stdclass_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property_value: ValueId,
) -> Result<()> {
    ensure_runtime_dynamic_property_name(ctx, property_value, inst)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(object, "x0")?;
            ctx.load_string_value_to_regs(property_value, "x1", "x2")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(object, "rdi")?;
            ctx.load_string_value_to_regs(property_value, "rsi", "rdx")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_get");
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Lowers a runtime string dynamic property read by dispatching across declared slots.
pub(super) fn lower_runtime_dynamic_declared_prop_get(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    inst: &Instruction,
) -> Result<()> {
    let class_name = dynamic_property_object_class(ctx, object, inst)?;
    ensure_runtime_dynamic_property_name(ctx, property_value, inst)?;
    ensure_dynamic_property_miss_supported(inst)?;
    let mode = property_fetch_mode(inst);
    let plans = declared_dynamic_property_read_plans(ctx, &class_name, mode, inst)?;
    ensure_dynamic_property_plan_results_supported(&plans, inst)?;
    let match_labels = plans
        .iter()
        .map(|(property, _)| ctx.next_label(&format!("dyn_prop_{}", label_fragment(property))))
        .collect::<Vec<_>>();
    let miss_label = ctx.next_label("dyn_prop_miss");
    let done_label = ctx.next_label("dyn_prop_done");

    let object_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(object, object_reg)?;
    abi::emit_push_reg(ctx.emitter, object_reg);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(property_value, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);

    for ((property, _), label) in plans.iter().zip(match_labels.iter()) {
        emit_branch_if_dynamic_name_matches(ctx, property, label);
    }
    abi::emit_jump(ctx.emitter, &miss_label);

    for ((property, plan), label) in plans.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        // The receiver is read out of the temporary block first and the block is released BEFORE
        // the per-runtime-class dispatch, so every arm of both ladders reaches `done` with the
        // same stack pointer and the class-id probes read the receiver from the register.
        let base_reg = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_load_temporary_stack_slot(ctx.emitter, base_reg, 16);
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        emit_property_runtime_dispatch(
            ctx,
            plan,
            &format!("dyn_prop_{}", label_fragment(property)),
            DispatchStackCleanup::NONE,
            |ctx, class_id, label| {
                emit_branch_if_object_reg_class_matches(ctx, base_reg, class_id, label)
            },
            |ctx, arm| emit_runtime_name_plan_read(ctx, &class_name, property, arm, base_reg, mode),
        )?;
        cast_owned_property_cell_to_result(ctx, &inst.result_php_type.codegen_repr())?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&miss_label);
    // A name no declared slot answers goes to `__get`/`__isset` on a class that has them, as php
    // does: the receiver's class and every subclass that carries an accessor get one arm that asks
    // the per-instance hash first and the accessor on a miss. The arm hands back an owned Mixed.
    let magic_arms = runtime_magic_read_arms(ctx, mode)?
        .into_iter()
        .filter(|arm| super::property_compatibility::class_extends_class(ctx, &arm.magic.class_name, &class_name))
        .collect::<Vec<_>>();
    if !magic_arms.is_empty() {
        let magic_labels = magic_arms
            .iter()
            .map(|arm| ctx.next_label(&format!("dyn_prop_magic_{}", label_fragment(&arm.magic.class_name))))
            .collect::<Vec<_>>();
        let rest_label = ctx.next_label("dyn_prop_miss_plain");
        for (arm, label) in magic_arms.iter().zip(magic_labels.iter()) {
            emit_branch_if_stacked_object_class_matches(ctx, arm.magic.class_id, 16, label);
        }
        abi::emit_jump(ctx.emitter, &rest_label);
        for (arm, label) in magic_arms.iter().zip(magic_labels.iter()) {
            ctx.emitter.label(label);
            emit_runtime_magic_property_arm(ctx, &arm.magic, arm.hash_offset, 16, 0, 32)?;
            cast_owned_property_cell_to_result(ctx, &inst.result_php_type.codegen_repr())?;
            abi::emit_jump(ctx.emitter, &done_label);
        }
        ctx.emitter.label(&rest_label);
    }
    // A class with per-instance hash storage keeps undeclared names there, so the ladder's miss
    // arm has to probe it before answering null: `$o->{$name}` must see exactly what the clone
    // override applicator, or a literal-name write, stored under the same key.
    match dynamic_property_runtime_plan_for_class(
        ctx,
        &class_name,
        "",
        PropertyAccessKind::RuntimeHashMiss,
        inst,
    )? {
        // The receiver is still stacked at offset 16 here, so the ladder probes it there rather
        // than materializing it again, and each arm releases the site's 32-byte block itself.
        Some(plan) => emit_property_runtime_dispatch(
            ctx,
            &plan,
            "dyn_prop_get_hash",
            DispatchStackCleanup(32),
            |ctx, class_id, label| {
                emit_branch_if_stacked_object_class_matches(ctx, class_id, 16, label)
            },
            |ctx, arm| match &arm.action {
                PropertyRuntimeAction::DynamicHash { hash_offset, .. } => {
                    lower_runtime_allow_dynamic_prop_get(ctx, inst, *hash_offset, 16, 0, 32)
                }
                _ => {
                    abi::emit_release_temporary_stack(ctx.emitter, 32);
                    emit_dynamic_property_miss_result(ctx, inst);
                    Ok(())
                }
            },
        )?,
        None => {
            abi::emit_release_temporary_stack(ctx.emitter, 32);
            emit_dynamic_property_miss_result(ctx, inst);
        }
    }
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Casts the owned Mixed cell a runtime-name property arm produced to the read's result type.
///
/// Every arm of the declared-name ladder hands back a cell it owns (a boxed slot value, a retained
/// Mixed slot, a boxed null). The cast borrows it, so a scalar result (`int`, the only one the
/// declared ladder supports for a class whose properties are all typed) must retire the cell
/// afterwards: a class with one untyped property reads as `mixed`, which passes the cell on,
/// and only the typed result leaked it. The result register is kept across the release.
fn cast_owned_property_cell_to_result(
    ctx: &mut FunctionContext<'_>,
    result_ty: &PhpType,
) -> Result<()> {
    let scalar = matches!(result_ty, PhpType::Int | PhpType::Bool | PhpType::Pointer(_));
    let result_reg = abi::int_result_reg(ctx.emitter);
    if scalar {
        abi::emit_push_reg(ctx.emitter, result_reg);
    }
    cast_loaded_mixed_pointer_to_result(ctx, result_ty)?;
    if scalar {
        abi::emit_push_reg(ctx.emitter, result_reg);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 16);
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        abi::emit_pop_reg(ctx.emitter, result_reg);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    }
    Ok(())
}

/// Returns the normalized class name for object receivers supported by dynamic property dispatch.
pub(super) fn dynamic_property_object_class(
    ctx: &FunctionContext<'_>,
    object: ValueId,
    inst: &Instruction,
) -> Result<String> {
    let object_ty = ctx.value_php_type(object)?;
    let PhpType::Object(class_name) = object_ty else {
        return Err(CodegenIrError::unsupported(format!(
            "{} for runtime dynamic receiver PHP type {:?}",
            inst.op.name(),
            object_ty
        )));
    };
    Ok(class_name.trim_start_matches('\\').to_string())
}

/// Verifies that the dynamic property name is already materialized as a string.
pub(super) fn ensure_runtime_dynamic_property_name(
    ctx: &FunctionContext<'_>,
    property_value: ValueId,
    inst: &Instruction,
) -> Result<()> {
    let property_ty = ctx.value_php_type(property_value)?;
    if property_ty == PhpType::Str {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} with runtime property name PHP type {:?}",
        inst.op.name(),
        property_ty
    )))
}

/// Resolves the per-RUNTIME-CLASS plan every candidate property name takes on a runtime-name read.
///
/// EVERY matched name gets a plan, not only the ones the static class answers dynamically. The
/// static class only bounds the runtime class, and php's answer can change KIND under that bound
/// in both directions: a subclass can redeclare a strict ancestor's private name as its own
/// public property, and it can WIDEN a `protected` the static class refuses into a `public` slot.
/// Resolving the static class's arm and emitting it directly therefore refused, or read the wrong
/// storage, for a receiver whose runtime class php answers from a slot of its own.
///
/// The candidate names are the union over the runtime subtree, so a name only a subclass declares
/// is in the ladder at all.
pub(super) fn declared_dynamic_property_read_plans(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    mode: PropertyFetchMode,
    inst: &Instruction,
) -> Result<Vec<(String, PropertyRuntimePlan)>> {
    let normalized = class_name.trim_start_matches('\\');
    let property_names = runtime_name_candidate_properties(ctx, normalized)?;
    let mut plans = Vec::with_capacity(property_names.len());
    for property in property_names {
        let plan = resolve_property_runtime_plan(
            ctx,
            normalized,
            &property,
            PropertyAccessKind::RuntimeRead(mode),
            inst,
        )?;
        plans.push((property, plan));
    }
    Ok(plans)
}

/// Verifies the EIR result type can receive every slot any arm of any plan can load.
pub(super) fn ensure_dynamic_property_plan_results_supported(
    plans: &[(String, PropertyRuntimePlan)],
    inst: &Instruction,
) -> Result<()> {
    let slots = plans
        .iter()
        .flat_map(|(_, plan)| plan.arms())
        .filter_map(|arm| match &arm.action {
            PropertyRuntimeAction::Slot(slot) => Some(slot.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    ensure_dynamic_property_slot_results_supported(&slots, inst)
}

/// Collects declared-property candidates readable from a boxed Mixed receiver.
///
/// A name php refuses on one of those classes keeps its arm, because the ladder dispatches on the
/// receiver's runtime class id and name, but the arm raises instead of reading. A silent probe
/// drops the arm so the name lands in the miss path and answers `null`.
pub(super) fn declared_mixed_property_get_candidates(
    ctx: &FunctionContext<'_>,
    mode: PropertyFetchMode,
    known_name: Option<&str>,
    inst: &Instruction,
    only: Option<&crate::fast_hash::FastSet<(String, String)>>,
) -> Result<Vec<MixedPropertyReadCandidate>> {
    let mut candidates = Vec::new();
    let mut sorted_classes = ctx.module.class_infos.iter().collect::<Vec<_>>();
    sorted_classes.sort_by_key(|(_, class_info)| class_info.class_id);
    for (class_name, class_info) in sorted_classes {
        if crate::types::checker::builtin_stdclass::is_stdclass(class_name) {
            continue;
        }
        for (property, _) in &class_info.properties {
            if only.is_some_and(|only| !only.contains(&(class_name.clone(), property.clone()))) {
                continue;
            }
            if known_name.is_some_and(|name| name != property) {
                continue;
            }
            let (slot, kind) =
                match resolve_property_read_arm(ctx, class_name, property, mode, inst) {
                    Ok(Some(PropertyNameArm::Slot(slot))) => (slot, MixedPropertyReadKind::Slot),
                    Ok(Some(PropertyNameArm::Refuse { message, .. })) => {
                        let Ok(slot) =
                            resolve_property_slot_for_class(ctx, class_name, property, inst)
                        else {
                            continue;
                        };
                        (slot, MixedPropertyReadKind::Refuse(message))
                    }
                    // The arm exists so the class id and name still dispatch here, but it answers
                    // from the per-instance hash and warns on a READ miss instead of reading the
                    // slot. Dropping it sent the name to the shared miss arm, which is silent.
                    Ok(Some(PropertyNameArm::ScopeDynamic)) => {
                        let Ok(slot) =
                            resolve_property_slot_for_class(ctx, class_name, property, inst)
                        else {
                            continue;
                        };
                        (slot, MixedPropertyReadKind::ScopeDynamic)
                    }
                    Ok(Some(PropertyNameArm::MagicDeferred)) => {
                        let Ok(slot) =
                            resolve_property_slot_for_class(ctx, class_name, property, inst)
                        else {
                            continue;
                        };
                        (slot, MixedPropertyReadKind::MagicDeferred)
                    }
                    // A scoped helper lists the pairs its scope resolves differently; one whose
                    // scoped answer is "no arm" (a silent probe of an unreachable name) still
                    // needs an entry, or the global helper's arm for it would read the slot.
                    Ok(None) if only.is_some() => {
                        let Ok(slot) =
                            resolve_property_slot_for_class(ctx, class_name, property, inst)
                        else {
                            continue;
                        };
                        (slot, MixedPropertyReadKind::MagicDeferred)
                    }
                    _ => continue,
                };
            candidates.push(MixedPropertyReadCandidate {
                candidate: MixedPropertyCandidate {
                    class_id: class_info.class_id,
                    slot,
                },
                kind,
            });
        }
    }
    candidates.sort_by(|left, right| {
        left.candidate
            .class_id
            .cmp(&right.candidate.class_id)
            .then_with(|| {
                left.candidate
                    .slot
                    .property
                    .cmp(&right.candidate.slot.property)
            })
    });
    Ok(candidates)
}


/// Verifies that the EIR result type can receive every declared property candidate.
pub(super) fn ensure_dynamic_property_slot_results_supported(
    slots: &[PropertySlot],
    inst: &Instruction,
) -> Result<()> {
    let result_ty = inst.result_php_type.codegen_repr();
    if result_ty == PhpType::Mixed {
        return Ok(());
    }
    for slot in slots {
        let slot_ty = slot.php_type.codegen_repr();
        let can_tag_nullable_int = result_ty == PhpType::TaggedScalar && slot_ty == PhpType::Int;
        if slot_ty != result_ty && !can_tag_nullable_int {
            return Err(CodegenIrError::unsupported(format!(
                "{} with declared property {}::${} PHP type {:?} and result PHP type {:?}",
                inst.op.name(),
                slot.class_name,
                slot.property,
                slot.php_type,
                result_ty
            )));
        }
    }
    Ok(())
}

/// Verifies that a runtime miss can be materialized in the EIR result register shape.
///
/// A `?ptr<T>` result has a null of its own (address 0); a plain `ptr` result does not.
/// Buffer probes keep their element layout and use the raw missing-handle sentinel.
pub(super) fn ensure_dynamic_property_miss_supported(inst: &Instruction) -> Result<()> {
    if crate::types::is_nullable_pointer_type(&inst.result_php_type) {
        return Ok(());
    }
    match inst.result_php_type.codegen_repr() {
        PhpType::Mixed | PhpType::TaggedScalar | PhpType::Bool | PhpType::Int
        | PhpType::Buffer(_) => Ok(()),
        // An array result misses as the null CONTAINER sentinel `emit_dynamic_property_miss_result`
        // already produces for every non-Mixed type, which array readers and the nested-append
        // vivify step treat as the empty/absent array. Refusing it made
        // `$this->{$kind . 'Configurators'}[$name][] = $callable` uncompilable, and a program that
        // links the eval bridge then routed the statement through an eval fragment whose barrier
        // froze the method's other locals at their pre-loop types.
        PhpType::Array(_) | PhpType::AssocArray { .. } => Ok(()),
        ty => Err(CodegenIrError::unsupported(format!(
            "{} runtime miss for result PHP type {:?}",
            inst.op.name(),
            ty
        ))),
    }
}

/// Converts a just-loaded property payload into the EIR result representation.
pub(super) fn materialize_loaded_property_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    source_ty: &PhpType,
) -> Result<()> {
    // A `?ptr<T>` slot keeps its union, so address 0 is PHP null.
    let box_ty = crate::types::mixed_box_php_type(source_ty);
    let source_ty = source_ty.codegen_repr();
    match inst.result_php_type.codegen_repr() {
        PhpType::Mixed if source_ty == PhpType::Mixed => {
            abi::emit_incref_if_refcounted(ctx.emitter, &source_ty);
            Ok(())
        }
        PhpType::Mixed => {
            emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
            Ok(())
        }
        PhpType::TaggedScalar if source_ty != PhpType::TaggedScalar => {
            super::super::coerce_loaded_value_to_tagged_scalar(ctx, &source_ty)?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Emits a PHP null value for a dynamic property lookup that matched no declared slot.
pub(super) fn emit_dynamic_property_miss_result(ctx: &mut FunctionContext<'_>, inst: &Instruction) {
    if crate::types::is_nullable_pointer_type(&inst.result_php_type)
        || matches!(*inst.result_php_type, PhpType::Buffer(_))
    {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        return;
    }
    match inst.result_php_type.codegen_repr() {
        PhpType::Mixed => emit_boxed_null(ctx),
        PhpType::TaggedScalar => {
            crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
        }
        _ => abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            RUNTIME_NULL_SENTINEL,
        ),
    }
}

/// Emits a runtime string comparison branch against one declared property name.
pub(super) fn emit_branch_if_dynamic_name_matches(
    ctx: &mut FunctionContext<'_>,
    property: &str,
    target_label: &str,
) {
    let (label, len) = ctx.data.add_string(property.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", 8);
            abi::emit_symbol_address(ctx.emitter, "x3", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x4", len as i64);
            ctx.emitter.instruction("bl __rt_str_eq");                          // compare the runtime property name against this declared property
            ctx.emitter
                .instruction(&format!("cbnz x0, {}", target_label)); // dispatch to the declared property slot when the names match
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 8);
            abi::emit_symbol_address(ctx.emitter, "rdx", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rcx", len as i64);
            ctx.emitter.instruction("call __rt_str_eq");                        // compare the runtime property name against this declared property
            ctx.emitter.instruction("test rax, rax");                           // check whether the runtime string comparison matched
            ctx.emitter.instruction(&format!("jne {}", target_label));          // dispatch to the declared property slot when the names match
        }
    }
}

/// Converts arbitrary names into assembly-label-safe fragments.
pub(super) fn label_fragment(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect()
}

/// Emits one runtime-class arm of a RUNTIME-name read whose name php answers dynamically.
///
/// The receiver is already in `base_reg` and the site's temporary block is already released, so
/// every arm here only has to produce the instruction's own result and store it.
fn emit_runtime_name_plan_read(
    ctx: &mut FunctionContext<'_>,
    static_class: &str,
    property: &str,
    arm: &PropertyRuntimeArm,
    base_reg: &str,
    mode: PropertyFetchMode,
) -> Result<()> {
    match &arm.action {
        // This runtime class declares the name, so php reads its own slot. The static class made
        // the name invisible; the subclass that redeclared it did not.
        PropertyRuntimeAction::Slot(slot) => {
            let read_done = emit_property_read_state_guard(
                ctx,
                slot,
                base_reg,
                mode,
                PropertyReadMissingResult::Boxed,
            )?;
            emit_property_load(ctx, slot, base_reg)?;
            box_mixed_property_candidate_result(ctx, &slot.php_type);
            if let Some(read_done) = read_done {
                ctx.emitter.label(&read_done);
            }
            Ok(())
        }
        PropertyRuntimeAction::DynamicHash {
            hash_offset,
            warns_on_miss,
        } => emit_scope_dynamic_property_hash_probe(
            ctx,
            &arm.class_name,
            property,
            base_reg,
            *hash_offset,
            mode.is_read() && *warns_on_miss,
        ),
        PropertyRuntimeAction::DynamicMissing { warns_on_miss } => {
            if mode.is_read() && *warns_on_miss {
                emit_undefined_property_warning(ctx, &arm.class_name, property);
            }
            emit_boxed_null(ctx);
            Ok(())
        }
        // The runtime class can still hold the name in its dynamic-property hash: a sibling
        // subclass may have put it in the candidate-name ladder even though this class does not
        // declare it. Probe before answering, so a stored entry is never lost to the accessor
        // fallback (which a RUNTIME name cannot reach in this phase).
        PropertyRuntimeAction::MagicDeferred
        | PropertyRuntimeAction::MagicRead { .. } => {
            let _ = static_class;
            let hash_offset = match &arm.action {
                PropertyRuntimeAction::MagicRead { hash_offset } => *hash_offset,
                _ => dynamic_property_hash_offset_for_class(ctx, &arm.class_name, property)?,
            };
            match hash_offset {
                Some(hash_offset) => emit_scope_dynamic_property_hash_probe(
                    ctx,
                    &arm.class_name,
                    property,
                    base_reg,
                    hash_offset,
                    false,
                ),
                None => {
                    // The accessor has no runtime-name call site here; php null is the safe
                    // answer and never exposes the slot.
                    emit_boxed_null(ctx);
                    Ok(())
                }
            }
        }
        PropertyRuntimeAction::MagicIsset { .. }
        | PropertyRuntimeAction::MagicEmpty { .. }
        | PropertyRuntimeAction::MagicProbe { .. } => {
            let _ = static_class;
            emit_boxed_null(ctx);
            Ok(())
        }
        PropertyRuntimeAction::RefuseRuntimeName { .. } => Err(CodegenIrError::invalid_module(
            "dynamic property read resolved to a runtime-name refusal",
        )),
        PropertyRuntimeAction::Refuse { .. } => Err(CodegenIrError::invalid_module(
            "property dispatch handed a refusal arm to its action emitter",
        )),
    }
}

/// Resolves all declared property slots that a runtime dynamic property read may match.
pub(super) fn declared_dynamic_property_slots(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    inst: &Instruction,
) -> Result<Vec<PropertySlot>> {
    let normalized = class_name.trim_start_matches('\\');
    let property_names = {
        let class_info =
            ctx.module.class_infos.get(normalized).ok_or_else(|| {
                CodegenIrError::unsupported(format!("unknown class {}", normalized))
            })?;
        class_info
            .properties
            .iter()
            .map(|(property, _)| property.clone())
            .collect::<Vec<_>>()
    };
    property_names
        .iter()
        .map(|property| resolve_property_slot_for_class(ctx, normalized, property, inst))
        .collect()
}
