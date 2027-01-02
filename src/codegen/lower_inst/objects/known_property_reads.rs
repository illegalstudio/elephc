//! Purpose:
//! Lowers property reads and initialization probes for known and boxed object receivers.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Reference cells, magic getters, stdClass, and dynamic-property routes stay distinct.

use super::magic_calls::{emit_boxed_magic_get, emit_guarded_magic_call, emit_stored_magic_get};
use super::*;
use crate::codegen_support::runtime::MagicGuardKind;

/// Wording of the catchable `Error` a runtime-dispatched by-reference return raises when the
/// receiver's actual class stores the property with a representation the declared result cannot
/// read. Reference PHP has no equivalent condition (its references are untyped), so this is a
/// compiler-subset diagnostic and makes no PHP-equivalence claim.
const REFERENCE_RETURN_PAYLOAD_MISMATCH_MESSAGE: &str =
    "Cannot return a reference to a property whose stored representation differs from the \
     declared by-reference result type";

/// Wording of the catchable `Error` a `Mixed`-receiver reference load raises when the receiver is
/// not an object of a class that stores the property in a shared cell.
///
/// The path used to publish a literal zero as the cell pointer instead. A zero cell is a LIVE
/// alias as far as everything downstream is concerned: the next read or write through the alias
/// dereferences it, and an arm that merely omitted an unreachable class fell here too, so the
/// unsafe answer was reachable from more than the non-object case. Raising leaves the caller with
/// no cell at all, which is the only answer that cannot be dereferenced.
const REFERENCE_WITHOUT_CELL_MESSAGE: &str =
    "Cannot take a reference to a property the receiver's runtime class does not store in a \
     shared reference cell";

/// Lowers a declared object property read for statically known object receivers.
pub(in crate::codegen::lower_inst) fn lower_prop_get(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    if let Some(Immediate::ReflectionPropertyRef { class, property }) = inst.immediate {
        let slot = resolve_physical_property_slot(ctx, object, class, property, inst)?;
        let base_reg = abi::symbol_scratch_reg(ctx.emitter);
        ctx.load_value_to_reg(object, base_reg)?;
        let read_done = emit_property_read_state_guard(
            ctx,
            &slot,
            base_reg,
            property_fetch_mode(inst),
            PropertyReadMissingResult::Instruction(inst),
        )?;
        emit_property_load(ctx, &slot, base_reg)?;
        materialize_loaded_property_result(ctx, inst, &slot.php_type)?;
        if let Some(read_done) = read_done {
            ctx.emitter.label(&read_done);
        }
        return store_if_result(ctx, inst);
    }
    let property = property_name_immediate(ctx, inst)?.to_string();
    if let Some(class_name) = extern_receiver_class(ctx, &ctx.value_php_type(object)?) {
        return lower_extern_prop_get(ctx, inst, object, &class_name, &property);
    }
    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(_)) {
        return lower_object_prop_get_with_null_guard(ctx, inst, object, &property);
    }
    lower_prop_get_nonnull(ctx, inst, object, &property)
}

/// Guards statically typed object receivers before selecting declared, dynamic,
/// stdClass, or magic-property lowering.
pub(super) fn lower_object_prop_get_with_null_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    let null_label = ctx.next_label("prop_get_null_receiver");
    let done_label = ctx.next_label("prop_get_done");
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, base_reg)?;
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        base_reg,
        scratch_reg,
        &null_label,
    );
    lower_prop_get_nonnull(ctx, inst, object, property)?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    if inst.op != Op::NullsafePropGet {
        emit_property_on_null_warning(ctx, inst, property);
    }
    // Property reads keep the legacy zero-float miss shape: their null result is never
    // re-tested for null the way a silent `??` element read is.
    super::super::arrays::emit_array_get_null_fallback(ctx, &inst.result_php_type.codegen_repr(), false);
    store_if_result(ctx, inst)?;

    ctx.emitter.label(&done_label);
    Ok(())
}

/// Selects the property representation after a statically typed object receiver
/// has been proven non-null, or for receiver shapes with their own null handling.
pub(super) fn lower_prop_get_nonnull(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    // `num` is GMP's virtual debug projection, not a declared property. PHP reads a real
    // dynamic property when one was created, otherwise warns `Undefined property` and
    // answers null. Route that name through the dynamic hash probe with its miss warning.
    if let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() {
        if class_name.eq_ignore_ascii_case("GMP") && property == "num" {
            if let Some(hash_offset) =
                dynamic_property_hash_offset_for_class(ctx, &class_name, property)?
            {
                let base_reg = abi::symbol_scratch_reg(ctx.emitter);
                ctx.load_value_to_reg(object, base_reg)?;
                emit_scope_dynamic_property_hash_probe(
                    ctx, &class_name, property, base_reg, hash_offset, true,
                )?;
                cast_loaded_mixed_pointer_to_result(
                    ctx, &inst.result_php_type.codegen_repr(),
                )?;
                store_if_result(ctx, inst)?;
                return Ok(());
            }
        }
    }
    if let Some((class_name, true)) = nullable_object_receiver_class(ctx, object)? {
        return lower_nullable_prop_get_with_warning(ctx, inst, object, &class_name, property);
    }
    if let Some(class_name) = union_object_member_class(ctx, object)? {
        return lower_union_object_prop_get(ctx, inst, object, &class_name, property);
    }
    if matches!(
        ctx.value_php_type(object)?.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return lower_mixed_prop_get(ctx, inst, object, property);
    }
    if object_is_builtin_stdclass(ctx, object)? {
        return lower_stdclass_prop_get(ctx, inst, object, property);
    }
    if let Some(class_name) = magic_get_receiver_class(ctx, object, property)? {
        // A stored dynamic entry wins over `__get`; let the runtime plan probe the hash.
        if dynamic_property_hash_offset_for_class(ctx, &class_name, property)?.is_none() {
            return lower_magic_get_prop(ctx, inst, object, &class_name, property);
        }
    }
    let mode = property_fetch_mode(inst);
    // An interface declares no properties, so a read the checker accepted on one went through a
    // narrowing (`if ($answer instanceof Shape)`): dispatch on the runtime class.
    if receiver_is_interface(ctx, object)? {
        if let Some(candidates) = narrowed_receiver_property_candidates(ctx, property, mode, inst)? {
            return lower_declared_mixed_prop_get(ctx, inst, object, property, candidates, mode);
        }
    }
    // php does not answer this name from a declared slot on the receiver's STATIC class: it is a
    // strict ancestor's private slot, which php 7.4 made invisible here, or an undeclared name the
    // class keeps in its per-instance hash. Either way the runtime class decides what happens, and
    // it can decide something of a different KIND: a subclass that redeclares the name public
    // answers from its own slot, one that declares `__get` answers the accessor, and each class
    // lays its hash out at its own offset and reports its own name.
    if let Some(plan) = dynamic_property_runtime_plan_for_object(
        ctx,
        object,
        property,
        PropertyAccessKind::DirectRead(mode),
        inst,
    )? {
        return emit_object_property_runtime_dispatch(
            ctx,
            object,
            &plan,
            "prop_get_dynamic",
            DispatchStackCleanup::NONE,
            |ctx, arm| emit_dynamic_plan_read(ctx, inst, object, property, arm, mode),
        );
    }
    // The static class has no slot or hash route for the name, but a subclass declares it: the
    // checker narrowed the receiver (`if ($answer instanceof Shape)`), so dispatch on the runtime
    // class.
    if receiver_class_lacks_property(ctx, object, property)? {
        if let Some(candidates) = narrowed_receiver_property_candidates(ctx, property, mode, inst)? {
            return lower_declared_mixed_prop_get(ctx, inst, object, property, candidates, mode);
        }
    }
    let slot = resolve_property_slot(ctx, object, property, inst)?;
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, base_reg)?;
    emit_typed_pointer_receiver_null_check(ctx, object, base_reg)?;
    let read_done = emit_property_read_state_guard(
        ctx,
        &slot,
        base_reg,
        property_fetch_mode(inst),
        PropertyReadMissingResult::Instruction(inst),
    )?;
    emit_property_load(ctx, &slot, base_reg)?;
    materialize_loaded_property_result(ctx, inst, &slot.php_type)?;
    if let Some(read_done) = read_done {
        ctx.emitter.label(&read_done);
    }
    store_if_result(ctx, inst)
}

/// Reports whether an object receiver's static type is an interface (which has no class layout).
fn receiver_is_interface(ctx: &FunctionContext<'_>, object: ValueId) -> Result<bool> {
    let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() else {
        return Ok(false);
    };
    let normalized = class_name.trim_start_matches('\\');
    Ok(ctx.module.interface_infos.contains_key(normalized)
        && !ctx.module.class_infos.contains_key(normalized))
}

/// Reports whether an object receiver's static class has no property slot under `property` at
/// all, its own or inherited.
fn receiver_class_lacks_property(
    ctx: &FunctionContext<'_>,
    object: ValueId,
    property: &str,
) -> Result<bool> {
    let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() else {
        return Ok(false);
    };
    Ok(ctx
        .module
        .class_infos
        .get(class_name.trim_start_matches('\\'))
        .is_some_and(|class_info| class_info.properties.iter().all(|(name, _)| name != property)))
}

/// Returns the runtime-class arms for a read on a narrowed receiver, or `None` when no class
/// declares the name or keeps it in its hash (the ordinary missing-property path then reports it).
fn narrowed_receiver_property_candidates(
    ctx: &FunctionContext<'_>,
    property: &str,
    mode: PropertyFetchMode,
    inst: &Instruction,
) -> Result<Option<Vec<MixedPropertyReadCandidate>>> {
    let candidates = declared_mixed_property_candidates(ctx, property, mode, inst)?;
    if candidates.is_empty() && mixed_class_hash_arms(ctx, property, &[])?.is_empty() {
        return Ok(None);
    }
    Ok(Some(candidates))
}

/// Resolves the reference-cell slot a statically typed receiver exposes, or emits php's refusal.
///
/// Both ref-cell loads used to call `resolve_property_slot`, which answers from the class's
/// by-name table and therefore from the PHYSICAL layout. That table still carries a strict
/// ancestor's private slot under its plain name, and it answers for a private or protected slot
/// this scope may not touch at all, so both were routes that handed a caller the ADDRESS of
/// storage php forbids it. `resolve_property_reference_arm` is the scope-aware authority.
///
/// `Ok(None)` means the refusal was emitted and the instruction is complete: the `Error` is
/// raised before any cell pointer exists, so there is nothing to publish as the result and
/// nothing on the temporary stack to release.
pub(super) fn typed_receiver_reference_slot(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property: &str,
    inst: &Instruction,
) -> Result<Option<PropertySlot>> {
    let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() else {
        return resolve_property_slot(ctx, object, property, inst).map(Some);
    };
    match resolve_property_reference_arm(ctx, &class_name, property, inst)? {
        Some(PropertyNameArm::Slot(slot)) => Ok(Some(slot)),
        Some(PropertyNameArm::Refuse { message, .. }) => {
            super::super::exceptions::emit_error(ctx, &message);
            Ok(None)
        }
        // The callers take a property the object keeps in its hash before they ask for a slot, so
        // only a class without that storage reaches this.
        Some(PropertyNameArm::ScopeDynamic)
        | Some(PropertyNameArm::MagicDeferred)
        | None => Err(CodegenIrError::unsupported(format!(
            "{} for dynamic or missing property {}::${}",
            inst.op.name(),
            class_name.trim_start_matches('\\'),
            property
        ))),
    }
}

/// Lowers `LoadPropRefCell`: loads the raw ref-cell pointer stored in a reference
/// property's slot without dereferencing it. The result (an integer-sized pointer)
/// is the cell shared by the property; callers alias a local to it (`$x = &$obj->prop`)
/// or return it by reference (`fn &() => $this->prop`).
pub(in crate::codegen::lower_inst) fn lower_load_prop_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let property = property_name_immediate(ctx, inst)?.to_string();
    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return lower_mixed_load_prop_ref_cell(ctx, inst, object, &property);
    }
    if let Some(reference) = typed_receiver_dynamic_reference(ctx, object, &property)? {
        return lower_dynamic_load_prop_ref_cell(ctx, inst, object, &reference, &property);
    }
    let Some(slot) = typed_receiver_reference_slot(ctx, object, &property, inst)? else {
        return Ok(());
    };
    if !slot.is_reference {
        return Err(CodegenIrError::unsupported(format!(
            "load_prop_ref_cell on non-reference property {}::${}",
            slot.class_name, slot.property
        )));
    }
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, base_reg)?;
    let int_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, int_reg, base_reg, slot.offset); // load the reference-cell pointer from the property slot (no deref)
    if slot.is_declared {
        emit_reference_fetch_initialization(ctx, &slot, int_reg);
    }
    promote_mixed_property_reference(ctx, &slot);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Lowers `LoadPropRefCellChecked`: the by-reference-return form of the load above, which hands
/// the caller a cell it will dereference with the callee's DECLARED result representation.
///
/// The cell pointer itself is one word whatever it aliases, so the danger is not the transfer but
/// the claim that travels with it: a caller told the cell holds a `Mixed` box while the slot
/// actually holds a raw `int` would read that integer as a pointer. The slot's ACTUAL payload
/// type is therefore checked here, before the pointer is published.
///
/// A statically typed receiver has exactly one slot, and `ir_lower::stmt::control_exit` already
/// refuses that disagreement with a source diagnostic; the check below is defence in depth for a
/// receiver type the early diagnostic could not resolve. A `Mixed` receiver is decided PER
/// CANDIDATE CLASS instead: the compatible classes keep working through the same function, and
/// only a receiver whose runtime class stores an incompatible payload raises a catchable `Error`.
pub(in crate::codegen::lower_inst) fn lower_load_prop_ref_cell_checked(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let property = property_name_immediate(ctx, inst)?.to_string();
    let expected = inst.result_php_type.clone();
    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return lower_mixed_load_prop_ref_cell_checked(ctx, inst, object, &property, &expected);
    }
    if let Some(reference) = typed_receiver_dynamic_reference(ctx, object, &property)? {
        if !PhpType::Mixed.reference_payload_compatible(&expected) {
            return Err(CodegenIrError::unsupported(format!(
                "by-reference return of the dynamic property {}::${} as {:?}",
                reference.class_name, property, expected
            )));
        }
        return lower_dynamic_load_prop_ref_cell(ctx, inst, object, &reference, &property);
    }
    let Some(slot) = typed_receiver_reference_slot(ctx, object, &property, inst)? else {
        return Ok(());
    };
    if !slot.is_reference {
        return Err(CodegenIrError::unsupported(format!(
            "load_prop_ref_cell_checked on non-reference property {}::${}",
            slot.class_name, slot.property
        )));
    }
    if !slot.php_type.reference_payload_compatible(&expected) {
        return Err(CodegenIrError::unsupported(format!(
            "by-reference return of {}::${} stores {:?}, which cannot be read as the declared \
             result {:?}",
            slot.class_name, slot.property, slot.php_type, expected
        )));
    }
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, base_reg)?;
    let int_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, int_reg, base_reg, slot.offset); // load the reference-cell pointer from the property slot (no deref)
    if slot.is_declared {
        emit_reference_fetch_initialization(ctx, &slot, int_reg);
    }
    promote_mixed_property_reference(ctx, &slot);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Lowers `BindPropertyRefCell`: rebinds a declared reference-property slot to a live cell.
///
/// The old cell is detached and released instead of being written through, so an existing
/// alias keeps its own storage exactly as PHP's `$object->property =& $local` does.
pub(in crate::codegen::lower_inst) fn lower_bind_property_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let cell = expect_operand(inst, 1)?;
    let property = property_name_immediate(ctx, inst)?.to_string();
    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return lower_mixed_bind_property_ref_cell(ctx, inst, object, cell, &property);
    }
    let Some(slot) = typed_receiver_reference_slot(ctx, object, &property, inst)? else {
        return Ok(());
    };
    if !slot.is_reference {
        return Err(CodegenIrError::unsupported(format!(
            "bind_property_ref_cell on non-reference property {}::${}",
            slot.class_name, slot.property
        )));
    }
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    let pointer_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(cell, pointer_reg)?;
    abi::emit_push_reg(ctx.emitter, pointer_reg);
    ctx.load_value_to_reg(object, base_reg)?;
    abi::emit_pop_reg(ctx.emitter, pointer_reg);
    super::property_stores::emit_reference_property_bind_pointer(ctx, &slot, base_reg)
}

/// Lowers the guarded by-reference-return cell load for a receiver whose class is only known at
/// run time (a closure's `Closure::bind`-supplied `$this`, or a `mixed` parameter).
///
/// The class-id ladder is the same one the unguarded `Mixed` form uses, so every declared
/// reference-property owner still gets its own arm and dispatch stays a compile-time-known
/// comparison chain. What differs is the arm BODY: a class whose slot payload cannot be read as
/// the declared result jumps to one shared throw site instead of loading its cell. That keeps the
/// decision per candidate: a program that calls the same by-reference function with a compatible
/// class and with an incompatible one gets the reference for the first and a catchable `Error`
/// for the second, which a blanket static refusal of `Mixed` receivers could not express.
fn lower_mixed_load_prop_ref_cell_checked(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
    expected: &PhpType,
) -> Result<()> {
    let candidates = declared_mixed_reference_property_candidates(ctx, property, inst)?;
    let dispatch = mixed_reference_dispatch_candidates(&candidates);
    let dynamic = dynamic_references(ctx, property, &dispatch)?;
    if candidates.is_empty() && dynamic.is_empty() {
        return Err(CodegenIrError::unsupported(format!(
            "load_prop_ref_cell_checked on Mixed receiver for property ${} with no \
             reference-property class",
            property
        )));
    }
    let line = inst.span.map_or(0, |span| span.reported_line());
    let done_label = ctx.next_label("mixed_propref_checked_done");
    let null_label = ctx.next_label("mixed_propref_checked_null");
    let mismatch_label = ctx.next_label("mixed_propref_checked_mismatch");
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "mixed_propref_checked_{}",
                label_fragment(&candidate.candidate.slot.class_name)
            ))
        })
        .collect::<Vec<_>>();

    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_mixed_object_payload_or_null(ctx, &null_label);
    // A class without this reference property and without a hash for it has no matching cell.
    let (dynamic_labels, arm_ids, arm_labels) =
        reference_dispatch_arms(ctx, &dispatch, &match_labels, &dynamic);
    emit_mixed_property_class_dispatch(
        ctx,
        &arm_ids,
        &arm_labels,
        &null_label,
        &null_label,
    );

    let int_reg = abi::int_result_reg(ctx.emitter);
    let mut any_mismatch = false;
    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        // php refuses the access from this scope, so no cell is published at all. The arm exists
        // precisely so this runtime class cannot fall into the shared no-cell path.
        if let Some(message) = &candidate.refusal {
            let message = message.clone();
            super::super::exceptions::emit_error(ctx, &message);
            continue;
        }
        let slot = &candidate.candidate.slot;
        if slot.php_type.reference_payload_compatible(expected) {
            abi::emit_load_from_address(ctx.emitter, int_reg, int_reg, slot.offset); // load the reference-cell pointer from the matched class's property slot
            if slot.is_declared {
                emit_reference_fetch_initialization(ctx, slot, int_reg);
            }
            promote_mixed_property_reference(ctx, slot);
        } else {
            any_mismatch = true;
            abi::emit_jump(ctx.emitter, &mismatch_label);
        }
        abi::emit_jump(ctx.emitter, &done_label);
    }

    for (reference, label) in dynamic.iter().zip(&dynamic_labels) {
        ctx.emitter.label(label);
        if PhpType::Mixed.reference_payload_compatible(expected) {
            emit_dynamic_reference_cell(ctx, reference, property, line)?;
            abi::emit_jump(ctx.emitter, &done_label);
        } else {
            any_mismatch = true;
            abi::emit_jump(ctx.emitter, &mismatch_label);
        }
    }

    if any_mismatch {
        ctx.emitter.label(&mismatch_label);
        // No pointer has been published yet, so the throw leaves the caller with no cell at all
        // rather than with one it would read through the wrong representation.
        super::super::exceptions::emit_error(ctx, REFERENCE_RETURN_PAYLOAD_MISMATCH_MESSAGE);
    }

    ctx.emitter.label(&null_label);
    // NEVER a zero cell pointer: see `REFERENCE_WITHOUT_CELL_MESSAGE`.
    super::super::exceptions::emit_error(ctx, REFERENCE_WITHOUT_CELL_MESSAGE);

    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Returns the hash an object of a statically known class keeps `property` in, or `None` when the
/// class has a slot this scope sees or forbids.
fn typed_receiver_dynamic_reference(
    ctx: &FunctionContext<'_>,
    object: ValueId,
    property: &str,
) -> Result<Option<MixedClassHashArm>> {
    let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() else {
        return Ok(None);
    };
    dynamic_reference(ctx, &class_name, property)
}

/// Loads the cell of a dynamic property of a receiver whose class is known.
fn lower_dynamic_load_prop_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    reference: &MixedClassHashArm,
    property: &str,
) -> Result<()> {
    let line = inst.span.map_or(0, |span| span.reported_line());
    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    emit_dynamic_reference_cell(ctx, reference, property, line)?;
    store_ref_cell_pointer_result(ctx, inst)
}

/// Returns a label per dynamic arm, then the class ids and labels of every arm of the dispatch.
fn reference_dispatch_arms(
    ctx: &mut FunctionContext<'_>,
    declared_ids: &[u64],
    declared_labels: &[String],
    dynamic: &[MixedClassHashArm],
) -> (Vec<String>, Vec<u64>, Vec<String>) {
    let labels: Vec<String> = dynamic
        .iter()
        .map(|arm| ctx.next_label(&format!("mixed_propref_dynamic_{}", label_fragment(&arm.class_name))))
        .collect();
    let ids = declared_ids.iter().copied().chain(dynamic.iter().map(|arm| arm.class_id)).collect();
    let all = declared_labels.iter().chain(&labels).cloned().collect();
    (labels, ids, all)
}

/// Binds a live cell that holds a boxed value to the property of a receiver whose class is only
/// known at run time.
///
/// A class whose slot stores another representation cannot share that cell, so it raises the
/// `Error` a reference load raises for it.
fn lower_mixed_bind_property_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    cell: ValueId,
    property: &str,
) -> Result<()> {
    let candidates = declared_mixed_reference_property_candidates(ctx, property, inst)?;
    let dispatch = mixed_reference_dispatch_candidates(&candidates);
    let dynamic = dynamic_references(ctx, property, &dispatch)?;
    let line = inst.span.map_or(0, |span| span.reported_line());
    let done_label = ctx.next_label("mixed_propbind_done");
    let null_label = ctx.next_label("mixed_propbind_null");
    let match_labels: Vec<String> =
        candidates.iter().map(|_| ctx.next_label("mixed_propbind_slot")).collect();
    let (dynamic_labels, arm_ids, arm_labels) =
        reference_dispatch_arms(ctx, &dispatch, &match_labels, &dynamic);

    let result_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(object, result_reg)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_mixed_object_payload_or_null(ctx, &null_label);
    emit_mixed_property_class_dispatch(ctx, &arm_ids, &arm_labels, &null_label, &null_label);
    for (candidate, label) in candidates.iter().zip(&match_labels) {
        ctx.emitter.label(label);
        let slot = &candidate.candidate.slot;
        if let Some(message) = &candidate.refusal {
            super::super::exceptions::emit_error(ctx, message);
        } else if !slot.php_type.reference_payload_compatible(&PhpType::Mixed) {
            super::super::exceptions::emit_error(ctx, REFERENCE_RETURN_PAYLOAD_MISMATCH_MESSAGE);
        } else {
            let base_reg = abi::symbol_scratch_reg(ctx.emitter);
            abi::emit_push_reg(ctx.emitter, result_reg);
            ctx.load_value_to_reg(cell, result_reg)?;
            abi::emit_pop_reg(ctx.emitter, base_reg);
            super::property_stores::emit_reference_property_bind_pointer(ctx, slot, base_reg)?;
            abi::emit_jump(ctx.emitter, &done_label);
        }
    }
    for (reference, label) in dynamic.iter().zip(&dynamic_labels) {
        ctx.emitter.label(label);
        let base_reg = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_push_reg(ctx.emitter, result_reg);
        ctx.load_value_to_reg(cell, result_reg)?;
        abi::emit_pop_reg(ctx.emitter, base_reg);
        abi::emit_push_reg(ctx.emitter, result_reg);
        abi::emit_reg_move(ctx.emitter, result_reg, base_reg);
        emit_dynamic_reference_bind(ctx, reference, property, line)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }
    ctx.emitter.label(&null_label);
    super::super::exceptions::emit_error(ctx, REFERENCE_WITHOUT_CELL_MESSAGE);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Projects the reference arms onto the class-id dispatch shape the shared ladder expects.
fn mixed_reference_dispatch_candidates(candidates: &[MixedReferenceCandidate]) -> Vec<u64> {
    candidates
        .iter()
        .map(|candidate| candidate.candidate.class_id)
        .collect()
}

/// Stores the materialized reference-cell pointer (in the integer result register) into the
/// instruction's result value as a single machine word.
///
/// The cell pointer is one pointer-sized word whatever element type it aliases, so it must
/// not go through the type-driven result store (which would split a `Str`/`Float` result and
/// drop the pointer). Shared by both the typed-object and `Mixed`-receiver `LoadPropRefCell`
/// lowerings.
pub(super) fn store_ref_cell_pointer_result(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if let Some(result) = inst.result {
        ctx.store_int_result_value(result)?;
    }
    Ok(())
}

/// Gives an owned Mixed property's native and eval aliases one persistent value identity.
fn promote_mixed_property_reference(ctx: &mut FunctionContext<'_>, slot: &PropertySlot) {
    if slot.php_type == PhpType::Mixed
        && ctx.module.class_infos.get(&slot.class_name)
            .is_some_and(|class| class.property_slot_owns_reference((slot.offset - 8) / 16))
    {
        abi::emit_call_label(ctx.emitter, "__rt_reference_cell_promote_mixed");
    }
}

/// Lowers `LoadPropRefCell` when the receiver is a `Mixed` object (e.g. a closure's `$this`
/// bound via `Closure::bind`). Unboxes the receiver, dispatches on its runtime class id, and
/// loads the reference-cell pointer from the matching class's property slot — the raw cell
/// pointer, not its dereferenced value.
pub(super) fn lower_mixed_load_prop_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    let candidates = declared_mixed_reference_property_candidates(ctx, property, inst)?;
    let dispatch = mixed_reference_dispatch_candidates(&candidates);
    let dynamic = dynamic_references(ctx, property, &dispatch)?;
    if candidates.is_empty() && dynamic.is_empty() {
        return Err(CodegenIrError::unsupported(format!(
            "load_prop_ref_cell on Mixed receiver for property ${} with no reference-property class",
            property
        )));
    }
    let line = inst.span.map_or(0, |span| span.reported_line());
    let done_label = ctx.next_label("mixed_propref_done");
    let null_label = ctx.next_label("mixed_propref_null");
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "mixed_propref_{}",
                label_fragment(&candidate.candidate.slot.class_name)
            ))
        })
        .collect::<Vec<_>>();

    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_mixed_object_payload_or_null(ctx, &null_label);
    // A class without this reference property and without a hash for it has no matching cell.
    let (dynamic_labels, arm_ids, arm_labels) =
        reference_dispatch_arms(ctx, &dispatch, &match_labels, &dynamic);
    emit_mixed_property_class_dispatch(
        ctx,
        &arm_ids,
        &arm_labels,
        &null_label,
        &null_label,
    );

    let int_reg = abi::int_result_reg(ctx.emitter);
    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        // php refuses the access from this scope, so no cell is published at all.
        if let Some(message) = &candidate.refusal {
            let message = message.clone();
            super::super::exceptions::emit_error(ctx, &message);
            continue;
        }
        abi::emit_load_from_address(ctx.emitter, int_reg, int_reg, candidate.candidate.slot.offset); // load the reference-cell pointer from the matched class's property slot
        if candidate.candidate.slot.is_declared {
            emit_reference_fetch_initialization(ctx, &candidate.candidate.slot, int_reg);
        }
        promote_mixed_property_reference(ctx, &candidate.candidate.slot);
        abi::emit_jump(ctx.emitter, &done_label);
    }
    for (reference, label) in dynamic.iter().zip(&dynamic_labels) {
        ctx.emitter.label(label);
        emit_dynamic_reference_cell(ctx, reference, property, line)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&null_label);
    // NEVER a zero cell pointer: see `REFERENCE_WITHOUT_CELL_MESSAGE`.
    super::super::exceptions::emit_error(ctx, REFERENCE_WITHOUT_CELL_MESSAGE);

    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Lowers a declared object-property initialization probe.
pub(in crate::codegen::lower_inst) fn lower_prop_initialized(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let property = property_name_immediate(ctx, inst)?.to_string();
    if let Some((class_name, true)) = nullable_object_receiver_class(ctx, object)? {
        return lower_boxed_prop_initialized(ctx, inst, object, &class_name, &property);
    }
    if let Some(class_name) = union_object_member_class(ctx, object)? {
        return lower_boxed_prop_initialized(ctx, inst, object, &class_name, &property);
    }
    let slot = resolve_property_slot(ctx, object, &property, inst)?;
    if !slot.is_declared && !slot_supports_untyped_unset_marker(&slot) {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        return store_if_result(ctx, inst);
    }
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, base_reg)?;
    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(_))
        && !object_is_this_receiver(ctx, object)?
    {
        // A class-typed receiver can still be the null sentinel of a missed element read.
        // There is no slot to inspect then, so the probe answers false without dereferencing
        // the sentinel, exactly as the boxed nullable probe answers for a non-object: `isset`,
        // `empty` and `??` stay silent, and a store goes on to meet the null receiver itself.
        let null_label = ctx.next_label("prop_initialized_null_receiver");
        let done_label = ctx.next_label("prop_initialized_done");
        let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
        crate::codegen::sentinels::emit_branch_if_null_container(
            ctx.emitter,
            base_reg,
            scratch_reg,
            &null_label,
        );
        emit_typed_property_initialized_bool(ctx, &slot, base_reg);
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(&null_label);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        ctx.emitter.label(&done_label);
        return store_if_result(ctx, inst);
    }
    emit_typed_property_initialized_bool(ctx, &slot, base_reg);
    store_if_result(ctx, inst)
}

/// Probes a property through a boxed union carrying one known object class.
///
/// Nullable and factory-style `C|false` receivers have boxed `Mixed` storage. Unbox and verify
/// the object tag before inspecting its slot; scalar and null arms answer false without touching
/// a payload as an object pointer. Readonly writes need this probe even before an instanceof
/// narrowing, so they can distinguish permitted initialization from an initialized overwrite.
///
/// The probe and the read that follows it consume the SAME unboxed value, so nothing can
/// re-null the receiver between them: the initialized branch is only ever entered with the
/// object this instruction just proved present.
fn lower_boxed_prop_initialized(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
) -> Result<()> {
    let slot = resolve_property_slot_for_class(ctx, class_name, property, inst)?;
    let null_label = ctx.next_label("prop_initialized_non_object_receiver");
    let done_label = ctx.next_label("prop_initialized_done");
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_mixed_object_payload_or_null(ctx, &null_label);
    abi::emit_reg_move(ctx.emitter, base_reg, abi::int_result_reg(ctx.emitter));
    if !slot.is_declared && !slot_supports_untyped_unset_marker(&slot) {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    } else {
        emit_typed_property_initialized_bool(ctx, &slot, base_reg);
    }
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0); // a non-object receiver has no slot to be initialized

    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Returns whether a class answers `property` from `__get` instead of a declared slot.
pub(super) fn class_routes_to_magic_get(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    property: &str,
) -> bool {
    let normalized = class_name.trim_start_matches('\\');
    let Some(class_info) = ctx.module.class_infos.get(normalized) else {
        return false;
    };
    // A slot this SCOPE does not resolve the name to is not a declaration for this decision.
    // php 7.4 removed shadow properties, so a strict ancestor's private name is not in this
    // class's by-name table at all and php answers it from `__get`, measured on php 8.5.10 from
    // the child scope and from global scope alike. This is the read half of the pair
    // `magic_set_receiver_has_method` decides for a write: routing the write to `__set` while the
    // read kept answering null would report a value php never stores.
    if class_info
        .properties
        .iter()
        .any(|(name, _)| name == property)
        && !property_name_is_scope_dynamic(ctx, normalized, property)
    {
        return false;
    }
    class_info.methods.contains_key(&php_symbol_key("__get"))
}

/// Returns the receiver class when an undeclared property should route through `__get`.
pub(super) fn magic_get_receiver_class(
    ctx: &FunctionContext<'_>,
    object: ValueId,
    property: &str,
) -> Result<Option<String>> {
    let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() else {
        return Ok(None);
    };
    let normalized = class_name.trim_start_matches('\\');
    if class_routes_to_magic_get(ctx, normalized, property) {
        return Ok(Some(normalized.to_string()));
    }
    Ok(None)
}

/// Lowers a missing declared-property read by calling the class `__get` method.
pub(super) fn lower_magic_get_prop(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
) -> Result<()> {
    let target = resolve_method_call_target(ctx, class_name, "__get", 2)?;
    if target.ref_params.first().copied().unwrap_or(false) {
        return Err(CodegenIrError::unsupported(format!(
            "magic __get by-reference name parameter on {}",
            class_name
        )));
    }
    emit_magic_get_args(ctx, object, property)?;
    emit_stored_magic_get(ctx, inst, &target)
}

/// Lowers a magic property read whose receiver pointer is already in a register.
///
/// Nullable and single-object-union receivers unbox before resolving the accessor, so the
/// `$this` pointer is no longer available as a value. The declared-slot arms of those readers
/// take the same shape; without this entry point a class that serves a name only through
/// `__get` (php's virtual internal properties) cannot be read from a `?T` receiver.
pub(super) fn lower_magic_get_prop_from_reg(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    class_name: &str,
    property: &str,
    object_reg: &str,
) -> Result<()> {
    let target = resolve_method_call_target(ctx, class_name, "__get", 2)?;
    if target.ref_params.first().copied().unwrap_or(false) {
        return Err(CodegenIrError::unsupported(format!(
            "magic __get by-reference name parameter on {}",
            class_name
        )));
    }
    emit_magic_get_args_from_reg(ctx, object_reg, property);
    emit_stored_magic_get(ctx, inst, &target)
}

/// Loads `$this` from a register and the static property name into ABI registers for `__get`.
pub(super) fn emit_magic_get_args_from_reg(
    ctx: &mut FunctionContext<'_>,
    object_reg: &str,
    property: &str,
) {
    let (label, len) = ctx.data.add_string(property.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            if object_reg != "x0" {
                ctx.emitter.instruction(&format!("mov x0, {object_reg}"));      // pass the unboxed receiver as $this
            }
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        }
        Arch::X86_64 => {
            if object_reg != "rdi" {
                ctx.emitter.instruction(&format!("mov rdi, {object_reg}"));     // pass the unboxed receiver as $this
            }
            abi::emit_symbol_address(ctx.emitter, "rsi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);
        }
    }
}

/// Loads `$this` and the static property name into ABI registers for `__get`.
pub(super) fn emit_magic_get_args(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property: &str,
) -> Result<()> {
    let (label, len) = ctx.data.add_string(property.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(object, "x0")?;
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(object, "rdi")?;
            abi::emit_symbol_address(ctx.emitter, "rsi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);
        }
    }
    Ok(())
}

/// Lowers a named property read from a statically known stdClass receiver.
pub(super) fn lower_stdclass_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    emit_stdclass_get_call(ctx, object, property)?;
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Calls the stdClass runtime getter for an object receiver and static property name.
pub(super) fn emit_stdclass_get_call(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property: &str,
) -> Result<()> {
    let (label, len) = ctx.data.add_string(property.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(object, "x0")?;
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(object, "rdi")?;
            abi::emit_symbol_address(ctx.emitter, "rsi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_get");
    Ok(())
}

/// Reads a name php resolves to a DYNAMIC property on a statically known class.
///
/// php 7.4 removed shadow properties: a strict ancestor's private slot lives under a mangled key,
/// so outside the class that declared it the plain name belongs to the per-instance hash and the
/// private slot keeps its own value. A class that reserves no hash can never hold such an entry,
/// so the name is simply php `null`.
///
/// Both the class and the name are compile-time constants here, so a READ's `Undefined property`
/// warning is one static line. A PROBE stays silent: `isset()`, `empty()` and `??` never report
/// it. The result is left in the instruction's result representation for the caller's shared
/// `store_if_result`.
pub(super) fn emit_scope_dynamic_property_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    class_name: &str,
    property: &str,
    object_reg: &str,
    mode: PropertyFetchMode,
) -> Result<()> {
    let warn_on_miss = mode.is_read() && property_name_is_scope_dynamic(ctx, class_name, property);
    match dynamic_property_hash_offset_for_class(ctx, class_name, property)? {
        Some(hash_offset) => emit_scope_dynamic_property_hash_probe(
            ctx, class_name, property, object_reg, hash_offset, warn_on_miss,
        )?,
        None => {
            if warn_on_miss {
                emit_undefined_property_warning(ctx, class_name, property);
            }
            emit_boxed_null(ctx);
        }
    }
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())
}

/// The probe half of the read above, leaving the answer as a BOXED Mixed pointer.
///
/// A ladder whose arms converge on one shared `cast_loaded_mixed_pointer_to_result` needs the
/// boxed pointer, not the already-cast result: casting inside the arm and again at the
/// convergence point would read the cast value as a cell pointer.
///
/// `class_name` and `hash_offset` both come from the caller because both have to describe the
/// RUNTIME class. A ladder arm supplies its own; a caller that has already proven the runtime
/// class is the static one supplies that one.
pub(super) fn emit_scope_dynamic_property_hash_probe(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    property: &str,
    object_reg: &str,
    hash_offset: usize,
    warn_on_miss: bool,
) -> Result<()> {
    let target = ctx.emitter.target;
    let miss_label = ctx.next_label("scope_dynamic_prop_miss");
    let done_label = ctx.next_label("scope_dynamic_prop_done");
    emit_scope_dynamic_property_hash_lookup(
        ctx,
        property,
        object_reg,
        hash_offset,
        &miss_label,
    );
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // return the boxed Mixed cell stored in the hash entry
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // return the boxed Mixed cell stored in the hash entry
        }
    }
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&miss_label);
    if warn_on_miss {
        emit_undefined_property_warning(ctx, class_name, property);
    }
    emit_boxed_null(ctx);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Looks up one literal name in a receiver's per-instance dynamic-property hash.
///
/// The receiver register survives the call. A missing entry jumps to `miss_label`; a present one
/// falls through with the stored boxed Mixed cell in the hash getter's payload register.
fn emit_scope_dynamic_property_hash_lookup(
    ctx: &mut FunctionContext<'_>,
    property: &str,
    object_reg: &str,
    hash_offset: usize,
    miss_label: &str,
) {
    let target = ctx.emitter.target;
    let (label, key_len) = ctx.data.add_string(property.as_bytes());
    abi::emit_load_from_address(
        ctx.emitter,
        abi::int_arg_reg_name(target, 0),
        object_reg,
        hash_offset,
    );
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 1), &label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), key_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    abi::emit_branch_if_int_result_zero(ctx.emitter, miss_label);
}

/// Converts an `__isset()` return value into PHP truthiness in the integer result register.
///
/// PHP coerces the accessor's return value to bool; an unannotated `__isset()` may return an
/// int, float, string, array, or object. Boxing routes every representation through the shared
/// Mixed truthiness helper, and the temporary owns the boxed cell so it is released afterwards.
pub(super) fn emit_magic_isset_result_bool(
    ctx: &mut FunctionContext<'_>,
    target: &super::super::MethodCallTarget,
) {
    // A by-reference accessor is already converted from its reference cell to a plain bool
    // and released by `preserve_and_release_reference_bool`.
    if target.by_ref_return {
        return;
    }
    super::mixed_property_reads::box_magic_result(ctx, target);
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
    abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), 8);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), 8);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Answers `isset()` where a class keeps dynamic properties in a hash and declares `__isset`.
///
/// PHP answers a real hash entry first and only consults `__isset` for a name the hash does not
/// hold. The accessor's answer is a presence bit, never the value itself: `false` means the name
/// is unset, so the result is PHP null and the caller's nullness test answers false. A true answer
/// boxes PHP `true`, which the caller reads as present. A by-reference `__isset` result is
/// dereferenced and its transferred cell retired before the bit is tested.
pub(super) fn emit_hash_or_magic_isset_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
    hash_offset: Option<usize>,
) -> Result<()> {
    let target = resolve_method_call_target(ctx, class_name, "__isset", 2)?;
    let done_label = ctx.next_label("hash_magic_isset_done");
    let magic_label = ctx.next_label("hash_magic_isset_magic");
    if let Some(hash_offset) = hash_offset {
        let object_reg = abi::symbol_scratch_reg(ctx.emitter);
        ctx.load_value_to_reg(object, object_reg)?;
        emit_scope_dynamic_property_hash_lookup(
            ctx,
            property,
            object_reg,
            hash_offset,
            &magic_label,
        );
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x0, x1");                          // return the boxed Mixed cell stored in the hash entry
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov rax, rdi");                        // return the boxed Mixed cell stored in the hash entry
            }
        }
        abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        abi::emit_jump(ctx.emitter, &done_label);
    } else {
        abi::emit_jump(ctx.emitter, &magic_label);
    }

    ctx.emitter.label(&magic_label);
    emit_magic_get_args(ctx, object, property)?;
    emit_guarded_magic_call(ctx, &target, MagicGuardKind::Isset, None)?;
    if target.by_ref_return {
        super::runtime_magic_reads::preserve_and_release_reference_bool(ctx);
    }
    emit_magic_isset_result_bool(ctx, &target);
    let absent_label = ctx.next_label("hash_magic_isset_absent");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &absent_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&absent_label);
    emit_boxed_null(ctx);
    ctx.emitter.label(&done_label);
    cast_owned_dynamic_property_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Answers `empty()` where a class keeps dynamic properties in a hash and declares `__isset`.
///
/// A stored entry wins, including a stored `null` or `0`: `empty()` tests that value and never
/// runs user code. On a miss, `__isset` decides; only a true answer reads `__get`, whose value
/// `empty()` then tests. A class without `__get` answers null after a true `__isset`, matching
/// PHP's empty-overloaded-property rule.
pub(super) fn emit_hash_or_magic_empty_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
    hash_offset: Option<usize>,
) -> Result<()> {
    let isset = resolve_method_call_target(ctx, class_name, "__isset", 2)?;
    let get = ctx
        .module
        .class_infos
        .get(class_name.trim_start_matches('\\'))
        .is_some_and(|info| info.methods.contains_key(&php_symbol_key("__get")))
        .then(|| resolve_method_call_target(ctx, class_name, "__get", 2))
        .transpose()?;
    let done_label = ctx.next_label("hash_magic_empty_done");
    let magic_label = ctx.next_label("hash_magic_empty_magic");
    if let Some(hash_offset) = hash_offset {
        let object_reg = abi::symbol_scratch_reg(ctx.emitter);
        ctx.load_value_to_reg(object, object_reg)?;
        emit_scope_dynamic_property_hash_lookup(
            ctx,
            property,
            object_reg,
            hash_offset,
            &magic_label,
        );
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x0, x1");                          // return the boxed Mixed cell stored in the hash entry
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov rax, rdi");                        // return the boxed Mixed cell stored in the hash entry
            }
        }
        abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        abi::emit_jump(ctx.emitter, &done_label);
    } else {
        abi::emit_jump(ctx.emitter, &magic_label);
    }

    ctx.emitter.label(&magic_label);
    emit_magic_get_args(ctx, object, property)?;
    emit_guarded_magic_call(ctx, &isset, MagicGuardKind::Isset, None)?;
    if isset.by_ref_return {
        super::runtime_magic_reads::preserve_and_release_reference_bool(ctx);
    }
    emit_magic_isset_result_bool(ctx, &isset);
    let absent_label = ctx.next_label("hash_magic_empty_absent");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &absent_label);
    match &get {
        Some(get) => {
            emit_magic_get_args(ctx, object, property)?;
            emit_boxed_magic_get(ctx, get, None)?;
        }
        None => emit_boxed_null(ctx),
    }
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&absent_label);
    emit_boxed_null(ctx);
    ctx.emitter.label(&done_label);
    cast_owned_dynamic_property_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Answers a value read where a class keeps dynamic properties in a hash and declares `__get`.
///
/// A stored entry wins; a miss calls `__get`. `??` also reaches this action, so a stored `0`
/// answers `0` instead of falling through to the default.
pub(super) fn emit_hash_or_magic_get_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
    hash_offset: Option<usize>,
) -> Result<()> {
    let Some(hash_offset) = hash_offset else {
        return lower_magic_get_prop(ctx, inst, object, class_name, property);
    };
    let magic_label = ctx.next_label("hash_magic_read_magic");
    let done_label = ctx.next_label("hash_magic_read_done");
    let object_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, object_reg)?;
    emit_scope_dynamic_property_hash_lookup(
        ctx,
        property,
        object_reg,
        hash_offset,
        &magic_label,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // return the boxed Mixed cell stored in the hash entry
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // return the boxed Mixed cell stored in the hash entry
        }
    }
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    cast_owned_dynamic_property_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&magic_label);
    lower_magic_get_prop(ctx, inst, object, class_name, property)?;
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Emits a `Refuse` read arm that first lets an eval-declared child answer from its own storage.
///
/// A class an opaque `eval()` subclasses shares its class id with that child, so the ladder's arm
/// for `Base` also runs for a runtime `EvalChild extends Base`. When `Base` declares `private $p`,
/// php answers `$child->p` from the CHILD's own property table outside `Base`'s scope — the
/// private slot is mangled away and the plain name is a dynamic property there — while an actual
/// `Base` instance still raises `Cannot access private property Base::$p`. The eval bridge already
/// separates the two through `__elephc_eval_dynamic_object_has_separate_property`; this arm asks
/// it the same question before raising, and reads the eval-reserved hash the bridge writes.
///
/// Only a PRIVATE refusal is separable: an ancestor's `protected` stays refused on the child too.
/// Every other case raises exactly as before.
pub(super) fn emit_refused_read_or_eval_child_property(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    message: &str,
    object_reg: &str,
    mode: PropertyFetchMode,
    done_label: &str,
) -> Result<()> {
    let class_name = slot.class_name.trim_start_matches('\\');
    let separable = matches!(
        resolve_property_name_in_current_scope(ctx, class_name, &slot.property),
        crate::types::PropertyNameResolution::Inaccessible(Visibility::Private)
    );
    let hash_offset = ctx
        .module
        .class_infos
        .get(class_name)
        .filter(|class_info| class_info.eval_property_storage)
        .map(|class_info| dynamic_property_hash_offset(class_info.properties.len()));
    let (Some(hash_offset), true) = (hash_offset, separable) else {
        super::super::exceptions::emit_error(ctx, message);
        return Ok(());
    };
    let target = ctx.emitter.target;
    let refuse_label = ctx.next_label("refused_prop_native_receiver");
    let (name_label, name_len) = ctx.data.add_string(slot.property.as_bytes());
    abi::emit_push_reg(ctx.emitter, object_reg);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), object_reg);
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 1), &name_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), name_len as i64);
    let callback = target.extern_symbol("__elephc_eval_dynamic_object_has_separate_property");
    abi::emit_call_label(ctx.emitter, &callback);
    // The receiver comes back into a scratch first: `object_reg` is the result register on both
    // targets, and popping straight into it would overwrite the callback's answer before the test.
    let receiver_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, receiver_reg);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &refuse_label);
    abi::emit_reg_move(ctx.emitter, object_reg, receiver_reg);
    emit_scope_dynamic_property_hash_probe(
        ctx,
        class_name,
        &slot.property,
        object_reg,
        hash_offset,
        mode.is_read(),
    )?;
    abi::emit_jump(ctx.emitter, done_label);
    ctx.emitter.label(&refuse_label);
    super::super::exceptions::emit_error(ctx, message);
    Ok(())
}

/// Retains a typed value just loaded from a slot when the instruction owns its result, as it does
/// when the static class answers the name with `__get()`. Boxed results are already retained.
fn retain_owned_slot_result(ctx: &mut FunctionContext<'_>, inst: &Instruction) {
    let owned = inst
        .result
        .and_then(|result| ctx.function.value(result))
        .is_some_and(|value| value.ownership == crate::ir::Ownership::Owned);
    if !owned {
        return;
    }
    match inst.result_php_type.codegen_repr() {
        PhpType::Mixed => {}
        PhpType::Str => abi::emit_call_label(ctx.emitter, "__rt_str_persist"),
        ty => abi::emit_incref_if_refcounted(ctx.emitter, &ty),
    }
}

/// Emits one runtime-class arm of a read whose name php answers dynamically on the static class.
///
/// Every arm publishes the instruction's own result representation and stores it, so the arms
/// converge AFTER the store and nothing has to agree on an intermediate register shape. The
/// `Refuse` arm never reaches here: the dispatcher raises it.
pub(super) fn emit_dynamic_plan_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
    arm: &PropertyRuntimeArm,
    mode: PropertyFetchMode,
) -> Result<()> {
    match &arm.action {
        // This runtime class DECLARES the name, so php reads its slot and nothing is dynamic
        // about the access at all. Reaching a slot here is the polymorphic case, not an escape:
        // the arm only runs when the receiver's runtime class id matched this class.
        PropertyRuntimeAction::Slot(slot) => {
            let base_reg = abi::symbol_scratch_reg(ctx.emitter);
            ctx.load_value_to_reg(object, base_reg)?;
            let read_done = emit_property_read_state_guard(
                ctx,
                slot,
                base_reg,
                property_fetch_mode(inst),
                PropertyReadMissingResult::Instruction(inst),
            )?;
            emit_property_load(ctx, slot, base_reg)?;
            materialize_loaded_property_result(ctx, inst, &slot.php_type)?;
            retain_owned_slot_result(ctx, inst);
            if let Some(read_done) = read_done {
                ctx.emitter.label(&read_done);
            }
            store_if_result(ctx, inst)
        }
        PropertyRuntimeAction::DynamicHash {
            hash_offset,
            warns_on_miss,
        } => {
            let base_reg = abi::symbol_scratch_reg(ctx.emitter);
            ctx.load_value_to_reg(object, base_reg)?;
            emit_scope_dynamic_property_hash_probe(
                ctx,
                &arm.class_name,
                property,
                base_reg,
                *hash_offset,
                mode.is_read() && *warns_on_miss,
            )?;
            cast_owned_dynamic_property_result(ctx, &inst.result_php_type.codegen_repr())?;
            store_if_result(ctx, inst)
        }
        // No hash on this runtime class, so the entry can never exist: php warns on a value read
        // and answers null, and stays silent for a probe.
        PropertyRuntimeAction::DynamicMissing { warns_on_miss } => {
            if mode.is_read() && *warns_on_miss {
                emit_undefined_property_warning(ctx, &arm.class_name, property);
            }
            emit_boxed_null(ctx);
            cast_owned_dynamic_property_result(ctx, &inst.result_php_type.codegen_repr())?;
            store_if_result(ctx, inst)
        }
        // php calls `__get` on this runtime class and the name is a constant here, so the arm
        // makes the real call. `lower_magic_get_prop` is the same lowering a receiver whose STATIC
        // class declares the accessor already takes, so the two agree by construction.
        // A probe on a class with both a dynamic hash and `__isset`: an existing entry wins,
        // a missing one is the accessor's answer.
        PropertyRuntimeAction::MagicRead { hash_offset } => emit_hash_or_magic_get_read(
            ctx,
            inst,
            object,
            &arm.class_name,
            property,
            *hash_offset,
        ),
        PropertyRuntimeAction::MagicIsset { hash_offset } => emit_hash_or_magic_isset_read(
            ctx,
            inst,
            object,
            &arm.class_name,
            property,
            *hash_offset,
        ),
        PropertyRuntimeAction::MagicEmpty { hash_offset } => emit_hash_or_magic_empty_read(
            ctx,
            inst,
            object,
            &arm.class_name,
            property,
            *hash_offset,
        ),
        PropertyRuntimeAction::MagicProbe { hash_offset } => emit_hash_or_magic_probe_read(
            ctx,
            inst,
            object,
            &arm.class_name,
            property,
            *hash_offset,
        ),
        // A silent probe would consult `__isset`, which has no codegen call site in this phase. It
        // answers php null rather than a slot so that the deferral can only lose a value, never
        // expose storage.
        PropertyRuntimeAction::MagicDeferred => {
            emit_dynamic_property_miss_result(ctx, inst);
            store_if_result(ctx, inst)
        }
        PropertyRuntimeAction::RefuseRuntimeName { .. } => Err(CodegenIrError::invalid_module(
            "property read resolved to a runtime-name refusal",
        )),
        PropertyRuntimeAction::Refuse { .. } => Err(CodegenIrError::invalid_module(
            "property dispatch handed a refusal arm to its action emitter",
        )),
    }
}

/// Answers a literal `??` probe from the hash, then `__isset` and `__get` in php's order.
///
/// The boxed receiver's accessor arm already implements that order and leaves an owned Mixed
/// cell. A class whose accessors that arm cannot call keeps the hash-then-getter lowering.
fn emit_hash_or_magic_probe_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
    hash_offset: Option<usize>,
) -> Result<()> {
    let mode = PropertyFetchMode::Probe;
    // Without a callable accessor arm (a getter whose result cannot be boxed, or a by-reference
    // name), keep the previous hash-then-getter lowering rather than answering null.
    let Some(magic) = magic_property_arm(ctx, class_name, mode)? else {
        if !class_declares_method(ctx, class_name, "__get") {
            emit_dynamic_property_miss_result(ctx, inst);
            return store_if_result(ctx, inst);
        }
        return emit_hash_or_magic_get_read(ctx, inst, object, class_name, property, hash_offset);
    };
    let done = ctx.next_label("hash_magic_probe_done");
    match hash_offset {
        Some(hash_offset) => {
            let base_reg = abi::symbol_scratch_reg(ctx.emitter);
            ctx.load_value_to_reg(object, base_reg)?;
            emit_hash_property_read(ctx, inst, class_name, property, base_reg, hash_offset, mode, &done)?;
        }
        None => {
            ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
            emit_magic_property_arm(ctx, inst, &magic, property, &done)?;
        }
    }
    ctx.emitter.label(&done);
    cast_owned_dynamic_property_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Converts a dispatch's owned Mixed cell into the concrete result and retires the cell owner.
///
/// Managed payload casts retain or copy their value before the enclosing cell is released, so
/// the result never borrows from the retired cell.
fn cast_owned_dynamic_property_result(ctx: &mut FunctionContext<'_>, ty: &PhpType) -> Result<()> {
    if matches!(ty, PhpType::Mixed | PhpType::Union(_) | PhpType::Buffer(_)) {
        return cast_loaded_mixed_pointer_to_result(ctx, ty);
    }
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    cast_loaded_mixed_pointer_to_result(ctx, ty)?;
    abi::emit_push_result_value(ctx.emitter, ty);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
    abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    match ty {
        PhpType::Float => abi::emit_pop_float_reg(ctx.emitter, abi::float_result_reg(ctx.emitter)),
        PhpType::Str => {
            let (pointer, length) = abi::string_result_regs(ctx.emitter);
            abi::emit_pop_reg_pair(ctx.emitter, pointer, length);
        }
        PhpType::TaggedScalar => {
            let tag = crate::codegen_support::sentinels::tagged_scalar_tag_reg(ctx.emitter);
            abi::emit_pop_reg_pair(ctx.emitter, result, tag);
        }
        _ => abi::emit_pop_reg(ctx.emitter, result),
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Reads a RUNTIME-name undeclared property from the receiver's dynamic-property hash.
///
/// The static-name sibling interns the key in the data pool; a name known only at run time takes
/// its pointer/length pair from the caller's temporary stack frame, the same frame the declared
/// slot ladder staged the receiver and the name in. The block is released here.
///
/// Without this the ladder's MISS arm answered PHP `null` for every undeclared runtime name, so
/// `$o->{$name}` could not see what `$o->{"literal"}` had just stored in the very same hash.
///
/// The result is left in the instruction's result representation for the caller's SHARED
/// `store_if_result`, exactly like the declared-slot arms it sits next to.
pub(super) fn lower_runtime_allow_dynamic_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    hash_offset: usize,
    receiver_offset: usize,
    name_offset: usize,
    frame_bytes: usize,
) -> Result<()> {
    let target = ctx.emitter.target;
    let miss_label = ctx.next_label("runtime_dynamic_prop_hash_miss");
    let done_label = ctx.next_label("runtime_dynamic_prop_hash_done");
    let object_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, object_reg, receiver_offset);
    abi::emit_load_from_address(
        ctx.emitter,
        abi::int_arg_reg_name(target, 0),
        object_reg,
        hash_offset,
    );
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), name_offset);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_arg_reg_name(target, 2),
        name_offset + 8,
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    // Released before the found test so the branch reads freshly computed flags on every target.
    abi::emit_release_temporary_stack(ctx.emitter, frame_bytes);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &miss_label);
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // return the boxed Mixed cell stored in the hash entry
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // return the boxed Mixed cell stored in the hash entry
        }
    }
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&miss_label);
    emit_boxed_null(ctx);
    ctx.emitter.label(&done_label);
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())
}
