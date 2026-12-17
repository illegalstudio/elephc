//! Purpose:
//! Lowers property reads from boxed Mixed and union receivers.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Runtime class dispatch produces owned Mixed results and preserves null warnings.

use super::*;
use crate::codegen::lower_inst::method_call_types::MethodCallTarget;

/// Lowers a property read from a raw object whose static type is polymorphic.
///
/// Interface or abstract-parent typing identifies the contract but not the concrete object layout.
/// Dispatch by runtime class id across every AOT implementation that owns the requested property,
/// then read that implementation's authoritative slot.
pub(super) fn lower_polymorphic_object_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    target_name: &str,
    property: &str,
) -> Result<()> {
    let object_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(object, object_reg)?;
    lower_polymorphic_object_prop_get_from_loaded_object(ctx, inst, Some(object), target_name, property)
}

/// Dispatches a property read after the raw object payload has been loaded into the result register.
///
/// `object` is the raw (non-null) receiver value when the caller has one: a miss then asks the
/// eval context owning the object, if any, before answering php's undefined-property null.
fn lower_polymorphic_object_prop_get_from_loaded_object(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: Option<ValueId>,
    target_name: &str,
    property: &str,
) -> Result<()> {
    let candidates = polymorphic_property_candidates(ctx, target_name, property, inst)?;
    // No candidate is a valid answer: the classes declaring the name were pruned, so every live
    // object takes the miss arm, which is php's `Undefined property`.
    let miss_label = ctx.next_label("interface_prop_miss");
    let done_label = ctx.next_label("interface_prop_done");
    let stdclass_label = target_name
        .trim_start_matches('\\')
        .is_empty()
        .then(|| ctx.next_label("generic_object_stdclass_prop"));
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "interface_prop_{}",
                label_fragment(&candidate.slot.class_name)
            ))
        })
        .collect::<Vec<_>>();

    emit_raw_object_property_class_dispatch(
        ctx,
        &candidates,
        &match_labels,
        stdclass_label.as_deref(),
        &miss_label,
    );

    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        let base_reg = abi::int_result_reg(ctx.emitter);
        let read_done = if candidate.slot.is_declared {
            emit_property_read_state_guard(
                ctx,
                &candidate.slot,
                base_reg,
                PropertyFetchMode::Read,
                PropertyReadMissingResult::Instruction(inst),
            )?
        } else {
            None
        };
        emit_property_load(ctx, &candidate.slot, base_reg)?;
        materialize_loaded_property_result(ctx, inst, &candidate.slot.php_type)?;
        if let Some(read_done) = read_done {
            ctx.emitter.label(&read_done);
        }
        store_if_result(ctx, inst)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    if let Some(stdclass_label) = stdclass_label {
        ctx.emitter.label(&stdclass_label);
        emit_stdclass_read_from_loaded_object(ctx, property, property_fetch_mode(inst))?;
        cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
        store_if_result(ctx, inst)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&miss_label);
    if let Some(object) = object.filter(|_| {
        eval_owner_fallback_available(ctx) && inst.result_php_type.codegen_repr() == PhpType::Mixed
    }) {
        // An object of an eval-declared class implementing the interface matches no compiled arm:
        // its properties live in its owning eval context, which answers before the miss does.
        let native_miss_label = ctx.next_label("interface_prop_native_miss");
        let owner_done_label = ctx.next_label("interface_prop_eval_owner_done");
        builtins::lower_eval_owner_mixed_property_get(
            ctx,
            object,
            property,
            &native_miss_label,
            &owner_done_label,
        )?;
        ctx.emitter.label(&owner_done_label);
        store_if_result(ctx, inst)?;
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(&native_miss_label);
        // The bridge call clobbered the result register: reload the object for the warning below.
        let object_reg = abi::int_result_reg(ctx.emitter);
        ctx.load_value_to_reg(object, object_reg)?;
    }
    // The dispatch kept the object in the result register: php names its run-time class.
    if property_fetch_mode(inst).is_read() {
        emit_undefined_property_warning_for_loaded_object(ctx, property);
    }
    emit_dynamic_property_miss_result(ctx, inst);
    store_if_result(ctx, inst)?;
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Collects concrete property slots for classes satisfying one interface or parent-class target.
fn polymorphic_property_candidates(
    ctx: &FunctionContext<'_>,
    target_name: &str,
    property: &str,
    inst: &Instruction,
) -> Result<Vec<MixedPropertyCandidate>> {
    let normalized_target = target_name.trim_start_matches('\\');
    let target_key = php_symbol_key(normalized_target);
    let target_is_any_object = normalized_target.is_empty();
    let target_is_interface = ctx
        .module
        .interface_infos
        .keys()
        .any(|candidate| php_symbol_key(candidate.trim_start_matches('\\')) == target_key);
    let mut candidates = Vec::new();
    for (class_name, class_info) in classes_that_may_declare(ctx, property) {
        let satisfies_target = if target_is_any_object {
            true
        } else if target_is_interface {
            object_type_implements_interface(ctx, class_name, target_name)
        } else {
            php_symbol_key(class_name.trim_start_matches('\\')) == target_key
                || class_extends_class(ctx, class_name, target_name)
        };
        let backing = property;
        if !satisfies_target
            || !class_info
                .properties
                .iter()
                .any(|(name, _)| name == backing)
        {
            continue;
        }
        let slot = resolve_property_slot_for_class(ctx, class_name, property, inst)?;
        if target_is_any_object
            && !generic_property_candidate_matches_result(ctx, &slot.php_type, &inst.result_php_type)
        {
            continue;
        }
        candidates.push(MixedPropertyCandidate {
            class_id: class_info.class_id,
            slot,
        });
    }
    candidates.sort_by_key(|candidate| candidate.class_id);
    Ok(candidates)
}

/// Returns whether one concrete property slot can materialize the generic EIR result shape.
fn generic_property_candidate_matches_result(
    ctx: &FunctionContext<'_>,
    source: &PhpType,
    result: &PhpType,
) -> bool {
    let source = source.codegen_repr();
    let result = result.codegen_repr();
    if result == PhpType::Mixed || source == result {
        return true;
    }
    match (&source, &result) {
        (PhpType::Object(source_name), PhpType::Object(result_name)) => {
            source_name.trim_start_matches('\\').is_empty()
                || object_type_is_a(ctx, source_name, result_name)
        }
        _ => false,
    }
}

/// Emits class-id branches for a raw interface object already loaded in the result register.
fn emit_raw_object_property_class_dispatch(
    ctx: &mut FunctionContext<'_>,
    candidates: &[MixedPropertyCandidate],
    match_labels: &[String],
    stdclass_label: Option<&str>,
    miss_label: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the concrete class id behind the interface value
            for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
                abi::emit_load_int_immediate(ctx.emitter, "x10", candidate.class_id as i64);
                ctx.emitter.instruction("cmp x9, x10");                         // compare against one AOT interface implementor
                ctx.emitter.instruction(&format!("b.eq {}", label));            // read that implementor's declared property slot
            }
            if let Some(stdclass_label) = stdclass_label {
                emit_branch_to_stdclass_candidate(ctx, "x9", "x10", stdclass_label);
            }
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r11, QWORD PTR [rax]");                // load the concrete class id behind the interface value
            for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
                abi::emit_load_int_immediate(ctx.emitter, "r10", candidate.class_id as i64);
                ctx.emitter.instruction("cmp r11, r10");                        // compare against one AOT interface implementor
                ctx.emitter.instruction(&format!("je {}", label));              // read that implementor's declared property slot
            }
            if let Some(stdclass_label) = stdclass_label {
                emit_branch_to_stdclass_candidate(ctx, "r11", "r10", stdclass_label);
            }
        }
    }
    abi::emit_jump(ctx.emitter, miss_label);
}

/// Lowers a declared-property read from a boxed union that may hold one known object class.
pub(super) fn lower_union_object_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
) -> Result<()> {
    if super::known_property_reads::class_routes_to_magic_get(ctx, class_name, property) {
        return lower_union_magic_get(ctx, inst, object, class_name, property);
    }
    if ctx.module.class_infos.get(class_name).is_some_and(|info| info.visible_property(property).is_none()) {
        return lower_mixed_prop_get(ctx, inst, object, property);
    }
    let slot = resolve_property_slot_for_class(ctx, class_name, property, inst)?;
    let object_label = ctx.next_label("union_prop_object");
    let done_label = ctx.next_label("union_prop_done");
    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_mixed_unboxed_object(ctx, &object_label);
    emit_dynamic_property_miss_result(ctx, inst);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&object_label);
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    move_mixed_unboxed_object_payload(ctx, base_reg);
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
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Lowers a single-object union receiver whose property is answered by `__get`.
///
/// The union arm unboxes through the shared Mixed helper, so the accessor receives the
/// unboxed object pointer rather than the boxed cell the declared-slot reads expect.
fn lower_union_magic_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
) -> Result<()> {
    let object_label = ctx.next_label("union_magic_object");
    let done_label = ctx.next_label("union_magic_done");
    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_mixed_unboxed_object(ctx, &object_label);
    emit_dynamic_property_miss_result(ctx, inst);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&object_label);
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    move_mixed_unboxed_object_payload(ctx, base_reg);
    super::known_property_reads::lower_magic_get_prop_from_reg(
        ctx, inst, class_name, property, base_reg,
    )?;
    ctx.emitter.label(&done_label);
    // The miss arm produced a boxed null in the result register; the success arm stored its
    // call result directly. Publish the merge value so the miss path is observable.
    store_if_result(ctx, inst)
}

/// Lowers a nullable receiver whose property is answered by `__get`.
fn lower_nullable_magic_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
) -> Result<()> {
    let null_label = ctx.next_label("nullable_magic_null");
    let done_label = ctx.next_label("nullable_magic_done");
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    emit_nullable_receiver_object_payload(ctx, object, &null_label, base_reg)?;
    super::known_property_reads::lower_magic_get_prop_from_reg(
        ctx, inst, class_name, property, base_reg,
    )?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    if inst.op != Op::NullsafePropGet && !super::property_resolution::is_compound_self_read(inst) {
        emit_property_on_null_warning(ctx, property);
    }
    emit_dynamic_property_miss_result(ctx, inst);

    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

#[cfg(test)]
thread_local! {
    /// Whole-program searches for the arms of a `$mixed->name` read.
    pub(crate) static MIXED_READ_SEARCHES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Lowers `$mixed->property` through the shared stdClass-aware runtime helper.
pub(super) fn lower_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    let Some(done) = super::packed_ref_access::emit_packed_ref_prop_get_arm(ctx, inst, object, property)?
    else {
        return lower_mixed_prop_get_unpacked(ctx, inst, object, property);
    };
    lower_mixed_prop_get_unpacked(ctx, inst, object, property)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// The Mixed-receiver read for every receiver that is not a reference to a packed record.
fn lower_mixed_prop_get_unpacked(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    if builtins::has_eval_context(ctx) {
        return builtins::lower_eval_property_get(ctx, inst, object, property);
    }
    if let Some(label) = crate::codegen::shared_literal_property_read::helper_label(ctx, inst, property) {
        crate::codegen::shared_literal_property_read::emit_call(ctx, object, &label)?;
        return store_if_result(ctx, inst);
    }
    // A later site of a name reaches the helper its first site asked for, without searching the
    // whole program for arms it will not emit.
    if super::outlined_dynamic_property::try_lower_outlined_named_mixed_prop_get(
        ctx, inst, object, property, None,
    )? {
        return Ok(());
    }
    let mode = property_fetch_mode(inst);
    #[cfg(test)]
    MIXED_READ_SEARCHES.with(|searches| searches.set(searches.get() + 1));
    let candidates = declared_mixed_property_candidates(ctx, property, mode, inst)?;
    // A user class may answer this name exclusively from its per-instance property hash. Such
    // a class contributes no declared candidate, but still needs the class-id ladder below. A
    // direct fallback to the stdClass-shaped helper would lose that class altogether.
    let hash_arms = read_hash_arms_without_magic(ctx, mixed_class_hash_arms(ctx, property, &[])?, mode);
    let hash_arm_count = hash_arms.len();
    let has_hash_arms = hash_arm_count > 0;
    // A class that declares `__get` but no such property answers from the accessor, so it needs
    // an arm of its own even though it contributes no declared candidate.
    let magic_groups = mixed_magic_get_groups(ctx, property, mode, &candidates, &hash_arms)?;
    if super::outlined_dynamic_property::try_lower_outlined_named_mixed_prop_get(
        ctx,
        inst,
        object,
        property,
        Some(candidates.len() + hash_arm_count + magic_groups.len()),
    )? {
        return Ok(());
    }
    // A value read with no candidate class still needs the ladder: its miss arm names the run-time
    // class in php's `Undefined property` warning, which the shared stdClass helper never prints.
    if !candidates.is_empty() || has_hash_arms || !magic_groups.is_empty() || mode.is_read() {
        return lower_declared_mixed_prop_get(ctx, inst, object, property, candidates, mode);
    }
    lower_runtime_mixed_prop_get(ctx, inst, object, property)
}

/// Lowers a `Mixed` receiver by dispatching known user classes before stdClass fallback.
pub(super) fn lower_declared_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
    candidates: Vec<MixedPropertyReadCandidate>,
    mode: PropertyFetchMode,
) -> Result<()> {
    let null_label = ctx.next_label("mixed_prop_null");
    let miss_label = ctx.next_label("mixed_prop_miss");
    let done_label = ctx.next_label("mixed_prop_done");
    let stdclass_label = ctx.next_label("mixed_prop_stdclass");
    let mut match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "mixed_prop_{}",
                label_fragment(&candidate.candidate.slot.class_name)
            ))
        })
        .collect::<Vec<_>>();
    let arm_owner = super::dynamic_property_read_entry::shared_slot_arm_owners(ctx, &candidates);
    for (index, owner) in arm_owner.iter().enumerate() {
        match_labels[index] = match_labels[*owner].clone();
    }
    let mut dispatch = candidates
        .iter()
        .map(|candidate| candidate.candidate.class_id)
        .collect::<Vec<_>>();
    // A class that keeps this name in its own per-instance hash gets an arm too, even though it
    // declares no slot for it. Without one an `#[\AllowDynamicProperties]` user class fell into
    // the miss path, which understands `stdClass` alone, and could not read back what a write
    // through the same Mixed receiver had just stored in its hash.
    let hash_arms =
        read_hash_arms_without_magic(ctx, mixed_class_hash_arms(ctx, property, &dispatch)?, mode);
    // Most of those arms differ only by their class's hash offset, which `_class_dyn_hash_rows`
    // already records: they are answered by ONE row lookup at the miss label instead of one arm
    // each. Every named-read helper of the Symfony demo carried ~3 300 such arms (40 M
    // instructions, an eighth of the program).
    let (hash_arms, table_routed) = split_table_routed_read_hash_arms(ctx, hash_arms, property);
    for arm in &hash_arms {
        match_labels.push(ctx.next_label(&format!(
            "mixed_prop_hash_{}",
            label_fragment(&arm.class_name)
        )));
        dispatch.push(arm.class_id);
    }
    // Classes answering from `__get` alone: one label per accessor implementation, matched by
    // every class id that inherits it.
    let magic_groups = mixed_magic_get_groups(ctx, property, mode, &candidates, &hash_arms)?;
    let magic_labels = magic_groups
        .iter()
        .map(|group| ctx.next_label(&format!("mixed_prop_magic_{}", label_fragment(&group.class_name))))
        .collect::<Vec<_>>();
    for (group, label) in magic_groups.iter().zip(magic_labels.iter()) {
        for class_id in &group.class_ids {
            match_labels.push(label.clone());
            dispatch.push(*class_id);
        }
    }

    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(_)) {
        // A narrowed object receiver (non-null, already guarded) is the raw object pointer the
        // class-id ladder reads.
        ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    } else {
        ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        emit_mixed_object_payload_or_null(ctx, &null_label);
    }
    emit_mixed_property_class_dispatch(
        ctx,
        &dispatch,
        &match_labels,
        &stdclass_label,
        &miss_label,
    );

    for (index, (candidate, label)) in candidates.iter().zip(match_labels.iter()).enumerate() {
        if arm_owner[index] != index {
            continue;
        }
        ctx.emitter.label(label);
        // Only `Slot` touches storage. php refuses the read from this scope, or answers an
        // accessor this compiler cannot dispatch for a runtime name yet; either way the private
        // slot stays unread. Only a value read raises: the probes answer null in silence.
        match &candidate.kind {
            MixedPropertyReadKind::Refuse(message) => {
                let base_reg = abi::int_result_reg(ctx.emitter);
                emit_refused_read_or_eval_child_property(
                    ctx, &candidate.candidate.slot, message, base_reg, mode, &done_label,
                )?;
                continue;
            }
            // php makes this name invisible on this class, so it answers from the per-instance
            // hash and a value read that finds nothing warns `Undefined property`. Answering a
            // flat null here instead made a Mixed receiver unable to read back what a Mixed
            // receiver had just written under the same name.
            MixedPropertyReadKind::ScopeDynamic => {
                // The arm already matched the receiver's runtime class id, so this class IS the
                // runtime class and its own hash offset and name are the exact ones php uses.
                let class_name = candidate.candidate.slot.class_name.clone();
                let property = candidate.candidate.slot.property.clone();
                let base_reg = abi::int_result_reg(ctx.emitter);
                // The arm matched a class that resolves the name to a strict ancestor's private
                // slot. An absent entry can still reach this runtime class's magic accessor.
                let warn_on_miss = mode.is_read();
                match dynamic_property_hash_offset_for_class(ctx, &class_name, &property)? {
                    Some(hash_offset) => emit_hash_property_read(
                        ctx, &class_name, &property, base_reg, hash_offset, mode, &done_label,
                    )?,
                    None => {
                        if warn_on_miss {
                            emit_undefined_property_warning(ctx, &class_name, &property);
                        }
                        emit_boxed_null(ctx);
                    }
                }
                abi::emit_jump(ctx.emitter, &done_label);
                continue;
            }
            // The class declares an accessor php consults before it reports anything, and the
            // declared slot is not this scope's to read. A value read and `??` ask `__get`;
            // `isset()` would ask `__isset`, which still answers null here.
            MixedPropertyReadKind::MagicDeferred => {
                let class_name = class_name_for_id(ctx, candidate.candidate.class_id);
                emit_mixed_magic_get_arm(ctx, class_name.as_deref(), property, mode, &done_label)?;
                continue;
            }
            MixedPropertyReadKind::Slot => {}
        }
        // The arm may serve a whole subtree, so it names the declaring class, as php does.
        let mut shared_slot = candidate.candidate.slot.clone();
        shared_slot.class_name = super::runtime_property_writes::message_class_for_slot(ctx, &shared_slot);
        let slot = &shared_slot;
        let base_reg = abi::int_result_reg(ctx.emitter);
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
        abi::emit_jump(ctx.emitter, &done_label);
    }

    // The class-only hash arms, in the same order their labels were appended above. Each answers
    // from THIS class's hash at THIS class's offset. A missing entry uses that class's magic
    // accessors before falling back to an undefined-property warning or a quiet probe.
    for (arm, label) in hash_arms.iter().zip(match_labels.iter().skip(candidates.len())) {
        ctx.emitter.label(label);
        let base_reg = abi::int_result_reg(ctx.emitter);
        emit_hash_property_read(
            ctx,
            &arm.class_name,
            property,
            base_reg,
            arm.hash_offset,
            mode,
            &done_label,
        )?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    for (group, label) in magic_groups.iter().zip(magic_labels.iter()) {
        ctx.emitter.label(label);
        // php reads the object's dynamic-property table first and asks `__get` only on a miss
        // (`__get` itself usually stores the answer there: `$this->$name = ...`). The row lookup
        // answers every class of the group from its own hash offset; a class without an
        // addressable hash, or a table without the name, falls through to the accessor.
        // `isset()` asks the table first as well: a name the object holds (a stored null or false
        // included) is a real entry, so `__isset` is only the answer for an absent one.
        if magic_calls_get(mode) || magic_isset_alone(mode) {
            emit_table_dynamic_hash_read(ctx, property, &[], &done_label);
        }
        emit_mixed_magic_get_arm(ctx, Some(&group.class_name), property, mode, &done_label)?;
    }

    ctx.emitter.label(&stdclass_label);
    if eval_owner_fallback_available(ctx) {
        // An object of an eval-declared class is CARRIED by a stdClass runtime object, so it
        // reaches this label too -- and the hash behind it knows none of the class's own
        // properties or its `__get()`. Ask the owning eval context first, exactly as the
        // no-candidate path does; only a genuine stdClass falls through to its hash. A name some
        // compiled class happens to declare (`name`, `type`...) is what sent a magic-property
        // read like `$column->name` here and made it answer null.
        let native_stdclass_label = ctx.next_label("mixed_prop_stdclass_native");
        builtins::lower_eval_owner_mixed_property_get(
            ctx,
            object,
            property,
            &native_stdclass_label,
            &done_label,
        )?;
        ctx.emitter.label(&native_stdclass_label);
        ctx.load_value_to_result(object)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        emit_mixed_object_payload_or_null(ctx, &null_label);
    }
    emit_stdclass_read_from_loaded_object(ctx, property, mode)?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&miss_label);
    if !table_routed.is_empty() {
        let outside = table_addressable_classes_not_routed(ctx, &table_routed, &dispatch);
        emit_table_dynamic_hash_read(ctx, property, &outside, &done_label);
    }
    if eval_owner_fallback_available(ctx) {
        // A class no compiled candidate matched may be an eval-declared subclass whose own
        // properties live in its owning eval context.
        let native_miss_label = ctx.next_label("mixed_prop_native_miss");
        builtins::lower_eval_owner_mixed_property_get(
            ctx,
            object,
            property,
            &native_miss_label,
            &done_label,
        )?;
        ctx.emitter.label(&native_miss_label);
        ctx.load_value_to_result(object)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        emit_mixed_object_payload_or_null(ctx, &null_label);
    }
    if mode.is_read() {
        emit_undefined_property_warning_for_loaded_object(ctx, property);
    }
    emit_boxed_null(ctx);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    if mode.is_read() && inst.op != Op::NullsafePropGet && !super::property_resolution::is_compound_self_read(inst) {
        emit_non_object_read_warning(ctx, object, property)?;
    }
    emit_boxed_null(ctx);

    ctx.emitter.label(&done_label);
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Emits php's `Attempt to read property "p" on <type>` for a `Mixed` receiver that holds no
/// object, naming the type of the value the receiver holds.
fn emit_non_object_read_warning(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property: &str,
) -> Result<()> {
    ctx.load_value_to_result(object)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_non_object_read_warning_for_unboxed_tag(ctx, WarnedName::Literal(property));
    Ok(())
}

/// Where the property name of a non-object read warning comes from.
pub(super) enum WarnedName<'a> {
    /// A name known at compile time.
    Literal(&'a str),
    /// A name parked on the temporary stack at this offset as a pointer then a length.
    Stacked(usize),
}

/// Warns for the receiver whose `__rt_mixed_unbox` tag is in the result register, silently
/// skipping the tags php has no wording for.
pub(super) fn emit_non_object_read_warning_for_unboxed_tag(
    ctx: &mut FunctionContext<'_>,
    name: WarnedName<'_>,
) {
    let end_label = ctx.next_label("mixed_prop_nonobject_warned");
    let tag_reg = abi::int_result_reg(ctx.emitter);
    let arms: [(&[i64], &str); 6] = [
        (&[0], "int"),
        (&[1], "string"),
        (&[2], "float"),
        (&[3], "bool"),
        (&[4, 5], "array"),
        (&[8], "null"),
    ];
    for (tags, type_name) in arms.iter() {
        let skip = ctx.next_label("mixed_prop_nonobject_next");
        let hit = ctx.next_label("mixed_prop_nonobject_hit");
        for tag in tags.iter() {
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cmp {}, #{}", tag_reg, tag)); // compare the unboxed receiver tag
                    ctx.emitter.instruction(&format!("b.eq {}", hit));          // this tag names the receiver's type
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("cmp {}, {}", tag_reg, tag)); // compare the unboxed receiver tag
                    ctx.emitter.instruction(&format!("je {}", hit));            // this tag names the receiver's type
                }
            }
        }
        abi::emit_jump(ctx.emitter, &skip);
        ctx.emitter.label(&hit);
        match &name {
            WarnedName::Literal(property) => emit_static_property_warning(
                ctx,
                &format!("Warning: Attempt to read property \"{}\" on {}\n", property, type_name),
            ),
            WarnedName::Stacked(offset) => {
                emit_property_warning_fragment(ctx, b"Warning: Attempt to read property \"", false);
                let (ptr_arg, len_arg) = match ctx.emitter.target.arch {
                    Arch::AArch64 => ("x1", "x2"),
                    Arch::X86_64 => ("rdi", "rsi"),
                };
                abi::emit_load_temporary_stack_slot(ctx.emitter, ptr_arg, *offset);
                abi::emit_load_temporary_stack_slot(ctx.emitter, len_arg, *offset + 8);
                abi::emit_call_label(ctx.emitter, "__rt_diag_warning_fragment");
                emit_property_warning_fragment(
                    ctx,
                    format!("\" on {}\n", type_name).as_bytes(),
                    true,
                );
            }
        }
        abi::emit_jump(ctx.emitter, &end_label);
        ctx.emitter.label(&skip);
    }
    ctx.emitter.label(&end_label);
}

/// Whether a probe asks `__isset` alone and never `__get`: php's `isset()` (`Isset`, and the
/// older `Probe` spelling of the same silent existence test).
pub(super) fn magic_isset_alone(mode: PropertyFetchMode) -> bool {
    matches!(mode, PropertyFetchMode::Probe | PropertyFetchMode::Isset)
}

/// Whether a read in this mode may end in a `__get` call: a value read, `??`, and `empty()`
/// (which asks `__isset` first and skips `__get` when the class has none).
pub(super) fn magic_calls_get(mode: PropertyFetchMode) -> bool {
    matches!(
        mode,
        PropertyFetchMode::Read | PropertyFetchMode::Coalesce | PropertyFetchMode::Empty
    )
}

/// Classes that share one `__get` implementation and answer the read through it.
pub(super) struct MixedMagicGetGroup {
    /// Every runtime class id that inherits the accessor.
    class_ids: Vec<u64>,
    /// One member of the group, used to resolve the accessor call target.
    class_name: String,
}

/// Returns the name of the class with this runtime id, when the module has one.
fn class_name_for_id(ctx: &FunctionContext<'_>, class_id: u64) -> Option<String> {
    ctx.module
        .class_infos
        .iter()
        .find(|(_, info)| info.class_id == class_id)
        .map(|(name, _)| name.clone())
}

/// Reads a real dynamic entry first, then uses magic accessors only when that key is absent.
pub(super) fn emit_hash_property_read(
    ctx: &mut FunctionContext<'_>, class: &str, property: &str, object_reg: &str,
    hash_offset: usize, mode: PropertyFetchMode, done_label: &str,
) -> Result<()> {
    let Some(magic) = magic_property_arm(ctx, class, mode)? else {
        return emit_scope_dynamic_property_hash_probe(
            ctx, class, property, object_reg, hash_offset, mode.is_read(),
        );
    };
    let target = ctx.emitter.target;
    let found = ctx.next_label("mixed_prop_hash_found");
    let (name, len) = ctx.data.add_string(property.as_bytes());
    abi::emit_push_reg(ctx.emitter, object_reg);
    abi::emit_load_from_address(ctx.emitter, abi::int_arg_reg_name(target, 0), object_reg, hash_offset);
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 1), &name);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    emit_branch_if_hash_entry_found(ctx, &found);
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    emit_magic_property_arm(ctx, &magic, property, done_label)?;
    abi::emit_jump(ctx.emitter, done_label);
    ctx.emitter.label(&found);
    let payload = if target.arch == Arch::AArch64 { "x1" } else { "rdi" };
    abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), payload);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// One class of a `Mixed` ladder that answers a name from its magic accessors.
pub(super) struct MixedMagicArm {
    pub(super) class_id: u64,
    pub(super) class_name: String,
    /// `__get`, when the class has one whose result boxes without dropping an owner.
    pub(super) get: Option<MethodCallTarget>,
    /// `__isset`, consulted first by a probe, when it returns a plain bool.
    pub(super) isset: Option<MethodCallTarget>,
    /// An `isset()` probe: `__isset` answers alone.
    pub(super) isset_only: bool,
    /// An `isset()` or `empty()` probe on a class without `__isset`: php reports the name absent
    /// and never calls `__get`.
    pub(super) absent_without_isset: bool,
}

/// Whether a magic accessor's result can become the ladder's owned Mixed cell: an owned Mixed
/// box is passed through, a scalar is boxed by value, and a string, array or object result (the
/// caller owns a method's return value) moves into the box with its owner.
fn magic_result_boxes_cleanly(ty: &PhpType) -> bool {
    matches!(
        ty.codegen_repr(),
        PhpType::Mixed
            | PhpType::Int
            | PhpType::Bool
            | PhpType::Float
            | PhpType::TaggedScalar
            | PhpType::Str
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Object(_)
    )
}

/// Converts the getter's physical return ABI into one owned Mixed value snapshot.
pub(super) fn box_magic_result(ctx: &mut FunctionContext<'_>, getter: &MethodCallTarget) {
    if getter.by_ref_return {
        crate::codegen::runtime_callable_invoker::reference_return::emit_boxed_reference_return(
            ctx.emitter, &getter.return_ty,
        );
        return;
    }
    let owned = ctx.next_label("magic_return_owned");
    let done = ctx.next_label("magic_return_boxed");
    if matches!(getter.return_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        crate::codegen_support::abi::emit_branch_if_php_return_owned(ctx.emitter, &owned);
        abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        ctx.emitter.label(&owned);
    } else {
        crate::codegen_support::emit_box_current_php_return_as_mixed(
            ctx.emitter, &getter.return_ty, &owned, &done,
        );
    }
}

/// Retires the reference cell a `&__isset()` transferred, keeping its raw bool in the result
/// register so the probe branches on the value, not on the cell address.
fn retire_reference_isset_cell(ctx: &mut FunctionContext<'_>, isset: &MethodCallTarget) {
    if !isset.by_ref_return || !matches!(isset.return_ty.codegen_repr(), PhpType::Bool | PhpType::Int) {
        return;
    }
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_load_from_address(ctx.emitter, result, result, 0);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_owner");
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_release");
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Leaves `__isset`'s answer as a 0/1 bool in the integer result register.
///
/// A `bool` return (or a by-reference bool cell, already unwrapped by the caller) is used as is;
/// any other boxable return, which an `__isset` without a declared return type may produce, is
/// boxed and converted with php's truthiness so a `1`, `"x"` or non-empty array still counts.
pub(super) fn emit_magic_isset_answer(ctx: &mut FunctionContext<'_>, isset: &MethodCallTarget) {
    if isset.by_ref_return || isset.return_ty.codegen_repr() == PhpType::Bool {
        return;
    }
    super::known_property_reads::emit_magic_isset_result_bool(ctx, isset);
}

/// The magic accessors class `class_name` answers a `mode` read through, or `None` when it has
/// none this ladder can call.
pub(super) fn magic_property_arm(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    mode: PropertyFetchMode,
) -> Result<Option<MixedMagicArm>> {
    let Some(class_info) = ctx.module.class_infos.get(class_name) else {
        return Ok(None);
    };
    let class_id = class_info.class_id;
    let has_get = class_info.methods.contains_key(&php_symbol_key("__get"));
    let has_isset = class_info.methods.contains_key(&php_symbol_key("__isset"));
    let get = if has_get {
        let target = resolve_method_call_target(ctx, class_name, "__get", 2)?;
        (magic_result_boxes_cleanly(&target.return_ty) && !target.ref_params.first().copied().unwrap_or(false))
            .then_some(target)
    } else {
        None
    };
    let isset = if has_isset && !mode.uses_magic_get() {
        let target = resolve_method_call_target(ctx, class_name, "__isset", 2)?;
        // A probe php answers from `__isset` must never call `__get` in its place. An undeclared
        // return type keeps php's truthiness: `emit_magic_isset_answer` coerces any boxable answer
        // to bool. A by-reference answer is only read as a bool cell, so anything else gets no arm.
        // An untyped `__isset` that returns null or nothing is inferred `void`: it boxes as null,
        // which is falsy, so it still answers the probe.
        let readable = if target.by_ref_return {
            target.return_ty.codegen_repr() == PhpType::Bool
        } else {
            magic_result_boxes_cleanly(&target.return_ty)
                || target.return_ty.codegen_repr() == PhpType::Void
        };
        if !readable {
            return Ok(None);
        }
        Some(target)
    } else {
        None
    };
    // Without `__get`, `isset()` takes `__isset`'s answer alone; any other read needs `__get`
    // (`empty()` reports a get-less name empty, which the other arms already answer).
    if get.is_none() && !(mode == PropertyFetchMode::Isset && isset.is_some()) {
        return Ok(None);
    }
    let isset_only = mode == PropertyFetchMode::Isset && isset.is_some();
    let absent_without_isset = mode.skips_get_without_isset() && !has_isset;
    Ok(Some(MixedMagicArm {
        class_id,
        class_name: class_name.to_string(),
        get,
        isset,
        isset_only,
        absent_without_isset,
    }))
}

/// Loads the receiver (already in the integer result register) and the property name as the
/// `(this, string $name)` arguments of a magic accessor.
fn emit_magic_accessor_args(ctx: &mut FunctionContext<'_>, property: &str) {
    let (label, len) = ctx.data.add_string(property.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the receiver as the accessor's $this
            abi::emit_symbol_address(ctx.emitter, "rsi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);
        }
    }
}

/// Answers a `Mixed` property read from the receiver's magic accessors, leaving an owned Mixed
/// cell in the result register: a probe asks `__isset` first and answers null when it says no,
/// then reads through `__get` (or answers `true` when the class has no `__get`).
pub(super) fn emit_magic_property_arm(
    ctx: &mut FunctionContext<'_>,
    arm: &MixedMagicArm,
    property: &str,
    done_label: &str,
) -> Result<()> {
    if arm.absent_without_isset {
        emit_boxed_null(ctx);
        return Ok(());
    }
    if let Some(isset) = &arm.isset {
        let absent = ctx.next_label("mixed_prop_magic_absent");
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        emit_magic_accessor_args(ctx, property);
        super::super::emit_resolved_method_call(ctx, isset)?;
        if isset.by_ref_return {
            // Bool has one raw payload word; preserve it while retiring the transferred cell.
            let result = abi::int_result_reg(ctx.emitter);
            abi::emit_push_reg(ctx.emitter, result);
            abi::emit_load_from_address(ctx.emitter, result, result, 0);
            abi::emit_push_reg(ctx.emitter, result);
            abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
            abi::emit_call_label(ctx.emitter, "__rt_reference_cell_owner");
            abi::emit_call_label(ctx.emitter, "__rt_reference_cell_release");
            abi::emit_pop_reg(ctx.emitter, result);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
        }
        emit_magic_isset_answer(ctx, isset);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("cmp x0, #0");                          // did __isset() report the name as set?
                ctx.emitter.instruction(&format!("b.eq {}", absent));           // no: the probe answers null
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // did __isset() report the name as set?
                ctx.emitter.instruction(&format!("je {}", absent));             // no: the probe answers null
            }
        }
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        match &arm.get {
            // `isset()` uses only the answer's nullness: `__isset` said yes, and php stops there.
            _ if arm.isset_only => {
                abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
                emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
            }
            Some(get) => {
                emit_magic_accessor_args(ctx, property);
                super::super::emit_resolved_method_call(ctx, get)?;
                box_magic_result(ctx, get);
            }
            None => {
                abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
                emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
            }
        }
        abi::emit_jump(ctx.emitter, done_label);
        ctx.emitter.label(&absent);
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        emit_boxed_null(ctx);
        return Ok(());
    }
    match &arm.get {
        Some(get) => {
            emit_magic_accessor_args(ctx, property);
            super::super::emit_resolved_method_call(ctx, get)?;
            box_magic_result(ctx, get);
        }
        None => emit_boxed_null(ctx),
    }
    Ok(())
}

/// Collects the classes a `Mixed` read must answer from `__get` although they declare no slot.
///
/// A class that declares the property keeps its declared arm (`MagicDeferred` there when the slot
/// is not this scope's to read). A class without the property reaches the shared miss arm, which
/// warns `Undefined property` for a value read -- but php asks `__get` first. `isset()` (the
/// `Probe` mode) asks `__isset` instead and is left to the miss arm's silent null.
fn mixed_magic_get_groups(
    ctx: &FunctionContext<'_>,
    property: &str,
    mode: PropertyFetchMode,
    candidates: &[MixedPropertyReadCandidate],
    hash_arms: &[MixedClassHashArm],
) -> Result<Vec<MixedMagicGetGroup>> {
    let get_key = php_symbol_key("__get");
    let isset_key = php_symbol_key("__isset");
    // `isset()` asks `__isset` alone (`emit_mixed_magic_isset_arm`); the other modes ask `__get`.
    let required_key = if magic_isset_alone(mode) { &isset_key } else { &get_key };
    let mut groups: Vec<((String, Option<String>), MixedMagicGetGroup)> = Vec::new();
    // Only a class declaring the accessor can join a group, so the module's method index names
    // the classes to look at (in class-table order), instead of every mixed property read
    // scanning the whole class table with two linear arm searches per class.
    let answered: crate::fast_hash::FastSet<u64> = candidates
        .iter()
        .map(|candidate| candidate.candidate.class_id)
        .chain(hash_arms.iter().map(|arm| arm.class_id))
        .collect();
    let classes_by_method = ctx.module.classes_by_method();
    // `empty()` asks `__isset` even where there is no `__get` (a true answer is then a null
    // value), so a class declaring either accessor answers it through a magic arm.
    let mut declaring = classes_by_method.get(required_key).cloned().unwrap_or_default();
    if mode == PropertyFetchMode::Empty {
        for class_name in classes_by_method.get(&isset_key).map(Vec::as_slice).unwrap_or(&[]) {
            if !declaring.contains(class_name) {
                declaring.push(class_name.clone());
            }
        }
    }
    for class_name in &declaring {
        let Some(class_info) = ctx.module.class_infos.get(class_name) else {
            continue;
        };
        let answers_through_get = class_info.methods.contains_key(required_key);
        let answers_through_isset =
            mode == PropertyFetchMode::Empty && class_info.methods.contains_key(&isset_key);
        if crate::types::checker::builtin_stdclass::is_stdclass(class_name)
            || answered.contains(&class_info.class_id)
            || class_info.properties.iter().any(|(name, _)| name == property)
            || !(answers_through_get || answers_through_isset)
        {
            continue;
        }
        let impl_key = if answers_through_get { required_key } else { &isset_key };
        let key = (
            class_info
                .method_impl_classes
                .get(impl_key)
                .cloned()
                .unwrap_or_else(|| class_name.clone()),
            class_info.methods.contains_key(&isset_key).then(|| {
                class_info
                    .method_impl_classes
                    .get(&isset_key)
                    .cloned()
                    .unwrap_or_else(|| class_name.clone())
            }),
        );
        match groups.iter_mut().find(|(existing, _)| *existing == key) {
            Some((_, group)) => group.class_ids.push(class_info.class_id),
            None => groups.push((
                key,
                MixedMagicGetGroup {
                    class_ids: vec![class_info.class_id],
                    class_name: class_name.clone(),
                },
            )),
        }
    }
    let mut groups = groups.into_iter().map(|(_, group)| group).collect::<Vec<_>>();
    for group in &mut groups {
        group.class_ids.sort_unstable();
    }
    groups.sort_by_key(|group| group.class_ids[0]);
    Ok(groups)
}

/// Emits one `Mixed` ladder arm that answers a property read from the receiver's `__get`.
///
/// The unboxed receiver object is in the result register. A value read calls `__get(name)`; the
/// left operand of `??` first asks `__isset(name)` when the class declares it and answers null
/// when that is falsy, exactly as php's `BP_VAR_IS` fetch does. Any other mode, or a class
/// without the accessor php would call, answers null in silence. The arm leaves an owned boxed
/// `Mixed` in the result register and jumps to `done_label`.
fn emit_mixed_magic_get_arm(
    ctx: &mut FunctionContext<'_>,
    class_name: Option<&str>,
    property: &str,
    mode: PropertyFetchMode,
    done_label: &str,
) -> Result<()> {
    if magic_isset_alone(mode) {
        return emit_mixed_magic_isset_arm(ctx, class_name, property, done_label);
    }
    // `empty($o->p)` on a class with `__isset` and no `__get` still ASKS `__isset`; whatever it
    // answers there is no getter to read, so the value is php's null and `empty()` is true.
    if mode == PropertyFetchMode::Empty {
        if let Some(name) = class_name.filter(|name| {
            super::property_resolution::class_declares_method(ctx, name, "__isset")
                && !super::property_resolution::class_declares_method(ctx, name, "__get")
        }) {
            let isset_target = resolve_method_call_target(ctx, name, "__isset", 2)?;
            let isset_ty = isset_target.return_ty.codegen_repr();
            let boxed = matches!(isset_ty, PhpType::Mixed | PhpType::Union(_));
            if (boxed || matches!(isset_ty, PhpType::Bool | PhpType::Int | PhpType::Void))
                && !isset_target.ref_params.first().copied().unwrap_or(false)
            {
                emit_magic_accessor_call(ctx, property, &isset_target)?;
                retire_reference_isset_cell(ctx, &isset_target);
                if boxed {
                    abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
                }
            }
            emit_boxed_null(ctx);
            abi::emit_jump(ctx.emitter, done_label);
            return Ok(());
        }
    }
    let wants_get = magic_calls_get(mode);
    let Some(class_name) = class_name.filter(|name| {
        wants_get
            && super::property_resolution::class_declares_method(ctx, name, "__get")
            // `empty()` on a class with `__get` but no `__isset` reports the name absent without
            // calling `__get`, as php does (`??` does call it).
            && (mode != PropertyFetchMode::Empty
                || super::property_resolution::class_declares_method(ctx, name, "__isset"))
    }) else {
        emit_boxed_null(ctx);
        abi::emit_jump(ctx.emitter, done_label);
        return Ok(());
    };
    let get_target = resolve_method_call_target(ctx, class_name, "__get", 2)?;
    if get_target.ref_params.first().copied().unwrap_or(false) {
        return Err(CodegenIrError::unsupported(format!(
            "magic __get by-reference name parameter on {}",
            class_name
        )));
    }
    let result_reg = abi::int_result_reg(ctx.emitter);
    if matches!(mode, PropertyFetchMode::Coalesce | PropertyFetchMode::Empty)
        && super::property_resolution::class_declares_method(ctx, class_name, "__isset")
    {
        let isset_target = resolve_method_call_target(ctx, class_name, "__isset", 2)?;
        let isset_ty = isset_target.return_ty.codegen_repr();
        let boxed_isset = matches!(isset_ty, PhpType::Mixed | PhpType::Union(_));
        if !(boxed_isset || matches!(isset_ty, PhpType::Bool | PhpType::Int))
            || isset_target.ref_params.first().copied().unwrap_or(false)
        {
            // An `__isset` inferred `void` (it returns null or nothing) is still CALLED, as php
            // does; its falsy answer then leaves the null default.
            if matches!(isset_ty, PhpType::Void | PhpType::Never)
                && !isset_target.ref_params.first().copied().unwrap_or(false)
            {
                emit_magic_accessor_call(ctx, property, &isset_target)?;
            }
            // An `__isset` this arm cannot read a truth value from keeps php's silent answer.
            emit_boxed_null(ctx);
            abi::emit_jump(ctx.emitter, done_label);
            return Ok(());
        }
        let label = ctx.next_label("mixed_prop_magic_isset_false");
        // Frame: receiver at 0, the boxed answer at 8, its truth value at 16. The receiver is
        // PINNED from `__isset` through `__get`, as php holds it for the whole fetch: an
        // `__isset` that drops the last other owner (`$root = null` on the global it came from)
        // otherwise freed the object `__get` was then called on.
        abi::emit_reserve_temporary_stack(ctx.emitter, 32);
        abi::emit_store_to_sp(ctx.emitter, result_reg, 0);
        abi::emit_call_label(ctx.emitter, "__rt_incref");
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
        emit_magic_accessor_call(ctx, property, &isset_target)?;
        retire_reference_isset_cell(ctx, &isset_target);
        if boxed_isset {
            abi::emit_store_to_sp(ctx.emitter, result_reg, 8);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            abi::emit_store_to_sp(ctx.emitter, result_reg, 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 8);
            abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
            abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 16);
        }
        abi::emit_branch_if_int_result_zero(ctx.emitter, &label);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
        emit_magic_accessor_call(ctx, property, &get_target)?;
        box_magic_result(ctx, &get_target);
        // Unpin: the answer waits at 8 while the receiver's pin is released.
        abi::emit_store_to_sp(ctx.emitter, result_reg, 8);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Object(class_name.to_string()));
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 8);
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        abi::emit_jump(ctx.emitter, done_label);
        ctx.emitter.label(&label);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Object(class_name.to_string()));
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        emit_boxed_null(ctx);
        abi::emit_jump(ctx.emitter, done_label);
        return Ok(());
    }
    emit_magic_accessor_call(ctx, property, &get_target)?;
    box_magic_result(ctx, &get_target);
    abi::emit_jump(ctx.emitter, done_label);
    Ok(())
}

/// Emits the `isset()` (`Probe`) arm for a class php would ask: `__isset(name)` alone, answered as
/// a boxed `true` or `null` for the caller's `isset` test -- never `__get`, which php does not
/// call for `isset()`. A class without `__isset`, or one whose answer this arm cannot read as a
/// truth value, answers null as before.
///
/// `isset($mixed->private)` and `isset($mixed->undeclared)` answered false without asking: Twig's
/// `getAttribute()` probes `isset($object->$item)` on every object it renders, so an object that
/// exposes its data through `__isset`/`__get` printed nothing.
fn emit_mixed_magic_isset_arm(
    ctx: &mut FunctionContext<'_>,
    class_name: Option<&str>,
    property: &str,
    done_label: &str,
) -> Result<()> {
    let Some(class_name) = class_name
        .filter(|name| super::property_resolution::class_declares_method(ctx, name, "__isset"))
    else {
        emit_boxed_null(ctx);
        abi::emit_jump(ctx.emitter, done_label);
        return Ok(());
    };
    let isset_target = resolve_method_call_target(ctx, class_name, "__isset", 2)?;
    let isset_ty = isset_target.return_ty.codegen_repr();
    let boxed = matches!(isset_ty, PhpType::Mixed | PhpType::Union(_));
    if !(boxed || matches!(isset_ty, PhpType::Bool | PhpType::Int))
        || isset_target.ref_params.first().copied().unwrap_or(false)
    {
        emit_boxed_null(ctx);
        abi::emit_jump(ctx.emitter, done_label);
        return Ok(());
    }
    emit_magic_accessor_call(ctx, property, &isset_target)?;
    retire_reference_isset_cell(ctx, &isset_target);
    emit_isset_answer_as_boxed_flag(ctx, boxed, done_label);
    Ok(())
}

/// Turns the `__isset` answer in the result register into a boxed `true` (set) or `null` (not
/// set), releasing a boxed answer, and jumps to `done_label`.
fn emit_isset_answer_as_boxed_flag(ctx: &mut FunctionContext<'_>, boxed: bool, done_label: &str) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    if boxed {
        abi::emit_reserve_temporary_stack(ctx.emitter, 16);
        abi::emit_store_to_sp(ctx.emitter, result_reg, 0);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
        abi::emit_store_to_sp(ctx.emitter, result_reg, 8);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 8);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    }
    let unset_label = ctx.next_label("mixed_prop_magic_isset_probe_unset");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &unset_label);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 1);
    box_method_result_as_mixed(ctx, &PhpType::Bool);
    abi::emit_jump(ctx.emitter, done_label);
    ctx.emitter.label(&unset_label);
    emit_boxed_null(ctx);
    abi::emit_jump(ctx.emitter, done_label);
}

/// Classes whose `__get` a runtime-name property read must consult, with their class ids.
///
/// The shared by-name helper only knows the (class, property) pairs some class DECLARES; a class
/// that declares no `name` but has `__get` fell to the miss path and warned "Undefined property"
/// where php calls `__get('name')` -- Laravel's `Fluent::__get()`, behind every Blueprint
/// command (`$command->name`), so every schema operation and route that created a table failed.
pub(super) fn runtime_name_magic_get_classes(
    ctx: &FunctionContext<'_>,
    mode: PropertyFetchMode,
) -> Vec<(String, u64)> {
    // `isset()` asks `__isset` alone; a value read and `??` ask `__get`.
    let accessor = if magic_isset_alone(mode) { "__isset" } else { "__get" };
    let mut classes: Vec<(String, u64)> = ctx
        .module
        .class_infos
        .iter()
        .filter(|(_, info)| !info.is_abstract && info.methods.contains_key(&php_symbol_key(accessor)))
        .map(|(name, info)| (name.clone(), info.class_id))
        .collect();
    classes.sort_by_key(|(_, id)| *id);
    classes
}

/// One arm of the shared by-name read helper that answers through the receiver class's `__get`
/// (after `__isset` for `??`), with the property NAME read from the helper's stacked block.
///
/// The ladder frame holds the name pointer at 0, its length at 8 and the receiver object at 16;
/// the arm releases `frame_bytes` and leaves an owned boxed `Mixed` in the result register.
pub(super) fn emit_runtime_name_magic_get_arm(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    mode: PropertyFetchMode,
    frame_bytes: usize,
    done_label: &str,
) -> Result<()> {
    let target_arch = ctx.emitter.target;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let load_call_args = |ctx: &mut FunctionContext<'_>| {
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target_arch, 0), 16);
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target_arch, 1), 0);
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target_arch, 2), 8);
    };
    if magic_isset_alone(mode) {
        // `isset($o->$name)`: `__isset($name)` alone (see `emit_mixed_magic_isset_arm`).
        let isset_target = resolve_method_call_target(ctx, class_name, "__isset", 2)?;
        let isset_ty = isset_target.return_ty.codegen_repr();
        let boxed = matches!(isset_ty, PhpType::Mixed | PhpType::Union(_));
        if !(boxed || matches!(isset_ty, PhpType::Bool | PhpType::Int))
            || isset_target.ref_params.first().copied().unwrap_or(false)
        {
            abi::emit_release_temporary_stack(ctx.emitter, frame_bytes);
            emit_boxed_null(ctx);
            abi::emit_jump(ctx.emitter, done_label);
            return Ok(());
        }
        load_call_args(ctx);
        emit_resolved_method_call(ctx, &isset_target)?;
        retire_reference_isset_cell(ctx, &isset_target);
        abi::emit_release_temporary_stack(ctx.emitter, frame_bytes);
        emit_isset_answer_as_boxed_flag(ctx, boxed, done_label);
        return Ok(());
    }
    let get_target = resolve_method_call_target(ctx, class_name, "__get", 2)?;
    if get_target.ref_params.first().copied().unwrap_or(false) {
        abi::emit_release_temporary_stack(ctx.emitter, frame_bytes);
        emit_boxed_null(ctx);
        abi::emit_jump(ctx.emitter, done_label);
        return Ok(());
    }
    if mode == PropertyFetchMode::Empty
        && !super::property_resolution::class_declares_method(ctx, class_name, "__isset")
    {
        // `empty()` on a class with `__get` but no `__isset` reports the name absent.
        abi::emit_release_temporary_stack(ctx.emitter, frame_bytes);
        emit_boxed_null(ctx);
        abi::emit_jump(ctx.emitter, done_label);
        return Ok(());
    }
    if matches!(mode, PropertyFetchMode::Coalesce | PropertyFetchMode::Empty)
        && super::property_resolution::class_declares_method(ctx, class_name, "__isset")
    {
        let isset_target = resolve_method_call_target(ctx, class_name, "__isset", 2)?;
        let isset_ty = isset_target.return_ty.codegen_repr();
        let boxed_isset = matches!(isset_ty, PhpType::Mixed | PhpType::Union(_));
        if boxed_isset || matches!(isset_ty, PhpType::Bool | PhpType::Int) {
            let unset_label = ctx.next_label("mixed_dyn_prop_magic_unset");
            load_call_args(ctx);
            emit_resolved_method_call(ctx, &isset_target)?;
            retire_reference_isset_cell(ctx, &isset_target);
            if boxed_isset {
                abi::emit_reserve_temporary_stack(ctx.emitter, 16);
                abi::emit_store_to_sp(ctx.emitter, result_reg, 0);
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
                abi::emit_store_to_sp(ctx.emitter, result_reg, 8);
                abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
                abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
                abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 8);
                abi::emit_release_temporary_stack(ctx.emitter, 16);
            }
            abi::emit_branch_if_int_result_zero(ctx.emitter, &unset_label);
            load_call_args(ctx);
            emit_resolved_method_call(ctx, &get_target)?;
            box_magic_result(ctx, &get_target);
            abi::emit_release_temporary_stack(ctx.emitter, frame_bytes);
            abi::emit_jump(ctx.emitter, done_label);
            ctx.emitter.label(&unset_label);
            abi::emit_release_temporary_stack(ctx.emitter, frame_bytes);
            emit_boxed_null(ctx);
            abi::emit_jump(ctx.emitter, done_label);
            return Ok(());
        }
    }
    load_call_args(ctx);
    emit_resolved_method_call(ctx, &get_target)?;
    box_magic_result(ctx, &get_target);
    abi::emit_release_temporary_stack(ctx.emitter, frame_bytes);
    abi::emit_jump(ctx.emitter, done_label);
    Ok(())
}

/// Calls a one-name magic accessor (`__get` / `__isset`) on the object in the result register.
fn emit_magic_accessor_call(
    ctx: &mut FunctionContext<'_>,
    property: &str,
    target: &super::super::MethodCallTarget,
) -> Result<()> {
    let (label, len) = ctx.data.add_string(property.as_bytes());
    let target_arch = ctx.emitter.target;
    let this_reg = abi::int_arg_reg_name(target_arch, 0);
    let result_reg = abi::int_result_reg(ctx.emitter);
    if this_reg != result_reg {
        abi::emit_reg_move(ctx.emitter, this_reg, result_reg);
    }
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target_arch, 1), &label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target_arch, 2), len as i64);
    emit_resolved_method_call(ctx, target)
}

/// Returns whether a frame can ask the eval bridge for an eval-owned object's property.
///
/// The owner probe finds the context that owns the object by itself, so a frame that holds an
/// eval context of its own needs it just as much: nothing else routes its runtime-name reads.
/// Requiring the frame to have NO context left `ReflectionProperty::getValue()` -- whose compiled
/// body reads `$object->{$name}` from a frame that does hold one -- answering null for every
/// private and protected property of an interpreted class.
pub(super) fn eval_owner_fallback_available(ctx: &FunctionContext<'_>) -> bool {
    ctx.module.required_runtime_features.eval_bridge
}

/// Probes a declared typed slot through a receiver whose class is only known at run time.
///
/// `isset()`, `empty()` and `??` all ask this question before reading, precisely so they never
/// raise on an uninitialized typed property. Until this path existed the question could only be
/// asked of a receiver whose class the compiler knew, so an UNTYPED parameter — `function
/// f($container) { return isset($container->name); }`, and every generated Symfony container
/// factory is written that way — fell back to the ordinary read and died with
/// "Typed property C::$name must not be accessed before initialization" where PHP answers false.
///
/// Only the declared-slot branches answer for themselves. A stdClass receiver, a class that does
/// not declare the property at all, and every other miss answer "initialized", which sends the
/// caller to the ordinary read it has always taken — magic `__isset`, dynamic properties and the
/// undefined-property warning all keep behaving exactly as before. A receiver that is not an
/// object answers false, which is what PHP says for `isset($notAnObject->p)`.
///
/// `base_class` names the static class of a receiver typed by a class that does not declare the
/// property itself: it is declared only by a subclass (`NodeDefinition::$prototype` read as
/// `$this->prototype->prototype` after `instanceof self`), so the ladder only holds the
/// subclasses. `raw_receiver` says the receiver is a RAW object pointer (a typed property or
/// variable) rather than a boxed Mixed (a nullable or union one); a null sentinel then answers
/// false like a non-object does.
pub(super) fn lower_mixed_prop_initialized(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
    base_class: Option<&str>,
    raw_receiver: bool,
) -> Result<()> {
    let mut candidates = declared_mixed_property_slot_candidates(ctx, property, inst)?;
    if let Some(base) = base_class {
        candidates.retain(|candidate| {
            super::property_resolution::class_is_same_or_descendant_of(
                ctx,
                &candidate.slot.class_name,
                base,
            )
        });
    }
    let not_object_label = ctx.next_label("mixed_prop_init_not_object");
    let fallthrough_label = ctx.next_label("mixed_prop_init_fallthrough");
    let stdclass_label = ctx.next_label("mixed_prop_init_stdclass");
    let done_label = ctx.next_label("mixed_prop_init_done");
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "mixed_prop_init_{}",
                label_fragment(&candidate.slot.class_name)
            ))
        })
        .collect::<Vec<_>>();

    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    if raw_receiver {
        // A class-typed receiver can still be the null sentinel of a missed element read.
        let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
        crate::codegen::sentinels::emit_branch_if_null_container(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            scratch_reg,
            &not_object_label,
        );
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        emit_mixed_object_payload_or_null(ctx, &not_object_label);
    }
    let class_ids = candidates.iter().map(|candidate| candidate.class_id).collect::<Vec<_>>();
    emit_mixed_property_class_dispatch(
        ctx,
        &class_ids,
        &match_labels,
        &stdclass_label,
        &fallthrough_label,
    );

    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        let base_reg = abi::int_result_reg(ctx.emitter);
        // A slot this scope cannot reach is not this probe's to judge: php treats the name as
        // undeclared there and asks `__isset` (or answers false without it) whether or not the
        // typed slot was ever initialized, and the read that follows a true answer does exactly
        // that, so the probe lets it through.
        let unreachable = ctx.module.class_infos.get(&candidate.slot.class_name).is_some_and(|info| {
            let visibility = info
                .property_visibilities
                .get(property)
                .cloned()
                .unwrap_or(crate::parser::ast::Visibility::Public);
            let declaring = info
                .property_declaring_classes
                .get(property)
                .map(String::as_str)
                .unwrap_or(candidate.slot.class_name.as_str());
            !super::super::callable_descriptors::codegen_can_access_member(ctx, declaring, &visibility)
        });
        if unreachable {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        } else if candidate.slot.is_declared {
            emit_typed_property_initialized_bool(ctx, &candidate.slot, base_reg);
        } else {
            // An untyped slot is plain null from construction, so it is always initialized.
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        }
        abi::emit_jump(ctx.emitter, &done_label);
    }

    // An object no arm names answers "initialized" so the ordinary read settles magic and dynamic
    // properties. For a receiver typed by a class none of whose descendants can hold either,
    // that read would only warn about an undefined property from a quiet `isset()`/`??`: the
    // answer is a plain false.
    let quiet_miss = base_class.is_some_and(|base| !class_family_may_answer_unknown_names(ctx, base));
    ctx.emitter.label(&stdclass_label);
    ctx.emitter.label(&fallthrough_label);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        if quiet_miss { 0 } else { 1 },
    );
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&not_object_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);

    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Returns whether `base` or any class inheriting from it can answer a property name it does not
/// declare: through dynamic properties, `__isset()` or `__get()`.
pub(super) fn class_family_may_answer_unknown_names(ctx: &FunctionContext<'_>, base: &str) -> bool {
    ctx.module.class_infos.iter().any(|(name, info)| {
        super::property_resolution::class_is_same_or_descendant_of(ctx, name, base)
            && (info.dynamic_property_hash_is_name_addressable()
                || info.methods.contains_key("__isset")
                || info.methods.contains_key("__get"))
    })
}

/// Lowers a `Mixed` receiver through the runtime stdClass-style property helper.
pub(super) fn lower_runtime_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    let done_label = ctx.next_label("mixed_prop_runtime_done");
    if eval_owner_fallback_available(ctx) {
        let runtime_label = ctx.next_label("mixed_prop_runtime");
        builtins::lower_eval_owner_mixed_property_get(
            ctx,
            object,
            property,
            &runtime_label,
            &done_label,
        )?;
        ctx.emitter.label(&runtime_label);
    }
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
    abi::emit_call_label(ctx.emitter, "__rt_mixed_property_get");
    ctx.emitter.label(&done_label);
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// One class-only arm of a `Mixed` ladder: the runtime class answers this name from its OWN
/// per-instance hash, at its own offset, and no declared slot is involved.
///
/// This is the single mechanism every `Mixed` ladder uses for that case, for a literal name and
/// for a runtime name alike. Without it a ladder matched only DECLARED names and then fell into a
/// miss path that understands `stdClass` alone, so an `#[\AllowDynamicProperties]` user class
/// could not read back what it had just stored: the write went to the class's hash and the read
/// answered `null`, or the write was dropped outright.
/// Splits off the read hash arms the `_class_dyn_hash_rows` table answers exactly.
///
/// Same rule as the write side (`split_table_routed_dynamic_hash_candidates`): the class keeps
/// the name only in its hash (it declares no slot under it, so no scope rule can turn it into a
/// mangled private) and its arm's offset is the one the table records. Returns
/// `(explicit arms, table-routed class ids)`.
fn split_table_routed_read_hash_arms(
    ctx: &FunctionContext<'_>,
    arms: Vec<MixedClassHashArm>,
    property: &str,
) -> (Vec<MixedClassHashArm>, Vec<u64>) {
    let mut explicit = Vec::new();
    let mut routed = Vec::new();
    for arm in arms {
        let table_answers = ctx.module.class_infos.get(&*arm.class_name).is_some_and(|info| {
            info.dynamic_property_hash_is_name_addressable()
                && !info.properties.iter().any(|(declared, _)| declared == property)
                && arm.hash_offset
                    == super::allocation_clone::dynamic_property_hash_offset(info.properties.len())
        });
        if table_answers {
            routed.push(arm.class_id);
        } else {
            explicit.push(arm);
        }
    }
    (explicit, routed)
}

/// Classes the row table would answer that this read must NOT answer from their hash: they have
/// a row but are neither table-routed nor matched by an explicit arm earlier in the ladder.
fn table_addressable_classes_not_routed(
    ctx: &FunctionContext<'_>,
    routed: &[u64],
    dispatched: &[u64],
) -> Vec<u64> {
    // Two linear `contains` per addressable class were 1,700 samples of a Symfony demo build.
    let excluded: crate::fast_hash::FastSet<u64> = routed.iter().chain(dispatched).copied().collect();
    let mut ids = ctx
        .module
        .name_addressable_hash_classes()
        .iter()
        .filter_map(|name| {
            let info = ctx.module.class_infos.get(name)?;
            (!crate::types::checker::builtin_stdclass::is_stdclass(name)
                && !excluded.contains(&info.class_id))
            .then_some(info.class_id)
        })
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids
}

/// Reads a literal-name dynamic property through the receiver class's `_class_dyn_hash_rows`
/// row and jumps to `done_label` with the owned boxed entry when the hash holds it.
///
/// Expects the unboxed receiver in the result register and leaves it there when it falls
/// through: a class without a row, one listed in `outside`, or a hash without the name continue
/// to the miss code that follows, which is where those receivers always went.
fn emit_table_dynamic_hash_read(
    ctx: &mut FunctionContext<'_>,
    property: &str,
    outside: &[u64],
    done_label: &str,
) {
    let skip_label = ctx.next_label("table_dyn_prop_read_skip");
    let (key_label, key_len) = ctx.data.add_string(property.as_bytes());
    let target = ctx.emitter.target;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the receiver's runtime class id
            for class_id in outside {
                abi::emit_load_int_immediate(ctx.emitter, "x10", *class_id as i64);
                ctx.emitter.instruction("cmp x9, x10");                         // a row this read must not answer from
                ctx.emitter.instruction(&format!("b.eq {}", skip_label));       // leave it to the miss path
            }
            abi::emit_symbol_address(ctx.emitter, "x11", "_class_name_count");
            ctx.emitter.instruction("ldr x11, [x11]");                          // load the dense class table bound
            ctx.emitter.instruction("cmp x9, x11");                             // ids outside the table have no row
            ctx.emitter.instruction(&format!("b.hs {}", skip_label));           // leave them to the miss path
            abi::emit_symbol_address(ctx.emitter, "x11", "_class_dyn_hash_rows");
            ctx.emitter.instruction("add x11, x11, x9, lsl #4");                // address the class's 16-byte row
            ctx.emitter.instruction("ldr x12, [x11]");                          // load the per-instance hash offset
            ctx.emitter.instruction(&format!("cbz x12, {}", skip_label));       // no addressable hash: the miss path answers
            ctx.emitter.instruction("ldr x0, [x0, x12]");                       // pass the receiver's dynamic-property hash
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r11, QWORD PTR [rax]");                // load the receiver's runtime class id
            for class_id in outside {
                abi::emit_load_int_immediate(ctx.emitter, "r10", *class_id as i64);
                ctx.emitter.instruction("cmp r11, r10");                        // a row this read must not answer from
                ctx.emitter.instruction(&format!("je {}", skip_label));         // leave it to the miss path
            }
            ctx.emitter.instruction("cmp r11, QWORD PTR [rip + _class_name_count]"); // ids outside the table have no row
            ctx.emitter.instruction(&format!("jae {}", skip_label));            // leave them to the miss path
            ctx.emitter.instruction("lea r10, [rip + _class_dyn_hash_rows]");   // materialize the row table base
            ctx.emitter.instruction("shl r11, 4");                              // scale the class id to its 16-byte row
            ctx.emitter.instruction("mov r10, QWORD PTR [r10 + r11]");          // load the per-instance hash offset
            ctx.emitter.instruction("test r10, r10");                           // does this class have an addressable hash?
            ctx.emitter.instruction(&format!("jz {}", skip_label));             // no: the miss path answers
            ctx.emitter.instruction("mov rdi, QWORD PTR [rax + r10]");          // pass the receiver's dynamic-property hash
        }
    }
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 1), &key_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), key_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    // The matching entry's address decides, never the possibly-false value it holds.
    let found_label = ctx.next_label("mixed_prop_hash_found");
    super::named_property_writes::emit_branch_if_hash_entry_found(ctx, &found_label);
    abi::emit_jump(ctx.emitter, &skip_label);
    ctx.emitter.label(&found_label);
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // return the boxed Mixed cell stored in the hash entry
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // return the boxed Mixed cell stored in the hash entry
        }
    }
    // `$r = &$object->name` turned the entry into a reference marker: the read yields the
    // referenced value, as the typed-receiver hash reads do, not the marker box.
    emit_follow_dynamic_hash_ref_marker(ctx);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    abi::emit_jump(ctx.emitter, done_label);
    ctx.emitter.label(&skip_label);
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
}

pub(super) struct MixedClassHashArm {
    /// Runtime class id the arm matches on.
    pub(super) class_id: u64,
    /// That class's name, which php reports in its creation notice and its warning.
    pub(super) class_name: std::sync::Arc<str>,
    /// That class's own `8 + slots * 16` hash offset.
    pub(super) hash_offset: usize,
}

/// Collects the classes that answer `property` from their own hash and are NOT already an arm.
///
/// `declared_class_ids` are the classes the caller's declared-name ladder already covers, so a
/// class stays with the answer its declared arm gives it and is never probed twice. `stdClass` is
/// excluded because every ladder probes it separately, through its own runtime helper.
/// Drops, for a value read, the hash arm of a class that declares `__get`, so the read reaches
/// the magic arm instead.
///
/// A hash arm answers only from the per-instance property table and warns on a miss; php asks
/// `__get` there. Every compiled class with a dynamic-property table got such an arm, so Laravel's
/// `Fluent` (`$command->name` through `__get`) read null with "Undefined property" and every
/// schema operation failed. The magic arm that replaces it probes the class's own hash first (`emit_table_dynamic_hash_read`),
/// so a dynamic property the object really holds is still answered before `__get`, as in php.
fn read_hash_arms_without_magic(
    ctx: &FunctionContext<'_>,
    arms: Vec<MixedClassHashArm>,
    mode: PropertyFetchMode,
) -> Vec<MixedClassHashArm> {
    if !magic_calls_get(mode) {
        return arms;
    }
    let get_key = php_symbol_key("__get");
    let isset_key = php_symbol_key("__isset");
    arms.into_iter()
        .filter(|arm| {
            !ctx.module.class_infos.get(&*arm.class_name).is_some_and(|info| {
                info.methods.contains_key(&get_key)
                    // `empty()` asks `__isset` on a miss even without a `__get`.
                    || (mode == PropertyFetchMode::Empty && info.methods.contains_key(&isset_key))
            })
        })
        .collect()
}

pub(super) fn mixed_class_hash_arms(
    ctx: &FunctionContext<'_>,
    property: &str,
    declared_class_ids: &[u64],
) -> Result<Vec<MixedClassHashArm>> {
    // `dynamic_property_hash_offset_for_class` answers `None` for every class whose hash is not
    // name-addressable, so only those few are arms (see `Module::name_addressable_hash_classes`).
    // A class that does not declare `property` answers from its hash at the offset its slot count
    // gives, whatever the scope and the name, so those arms are built once per codegen state; a
    // site looked every class up and recloned its name again (~1,450 samples of a sampled
    // Symfony demo console build). Only the few declaring the name are asked about this scope:
    // each ask scans the class's slots.
    let base = ctx.shared.mixed_hash_arm_base(|| mixed_hash_arm_base(ctx.module));
    let by_property = ctx.module.classes_by_property();
    let declaring: crate::fast_hash::FastSet<&str> = by_property
        .get(property)
        .map(|classes| classes.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let mut arms = Vec::with_capacity(base.len());
    for (class_id, class_name, default_offset) in base.iter() {
        if declared_class_ids.contains(class_id) {
            continue;
        }
        let hash_offset = if declaring.contains(&**class_name) {
            #[cfg(test)]
            HASH_OFFSET_SLOT_SCANS.with(|scans| scans.set(scans.get() + 1));
            let Some(hash_offset) = dynamic_property_hash_offset_for_class(ctx, class_name, property)?
            else {
                continue;
            };
            hash_offset
        } else {
            *default_offset
        };
        arms.push(MixedClassHashArm {
            class_id: *class_id,
            class_name: class_name.clone(),
            hash_offset,
        });
    }
    Ok(arms)
}

/// `(class id, class name, default hash offset)` of every name-addressable class but `stdClass`,
/// sorted by class id: the scope-independent part of `mixed_class_hash_arms`.
fn mixed_hash_arm_base(module: &crate::ir::Module) -> Vec<(u64, std::sync::Arc<str>, usize)> {
    #[cfg(test)]
    HASH_ARM_BASE_BUILDS.with(|builds| builds.set(builds.get() + 1));
    let mut base = module
        .name_addressable_hash_classes()
        .iter()
        .filter(|class_name| !crate::types::checker::builtin_stdclass::is_stdclass(class_name))
        .filter_map(|class_name| {
            let class_info = module.class_infos.get(class_name)?;
            Some((
                class_info.class_id,
                std::sync::Arc::<str>::from(class_name.as_str()),
                super::allocation_clone::dynamic_property_hash_offset(class_info.properties.len()),
            ))
        })
        .collect::<Vec<_>>();
    base.sort_by_key(|(class_id, _, _)| *class_id);
    base
}

/// One runtime-class arm of a `Mixed` receiver's reference-cell load.
///
/// A class this scope may not reach keeps its arm, because the ladder dispatches on the runtime
/// class id and a class that is DROPPED falls into the shared no-cell path instead. That path
/// used to publish a zero pointer as a live alias, which every later load or store through the
/// alias would dereference, so an omitted class was strictly more dangerous than a refused one.
pub(super) struct MixedReferenceCandidate {
    /// Class id and the physical slot the ladder matches on.
    pub(super) candidate: MixedPropertyCandidate,
    /// php's catchable access-error message when this scope may not reach the name at all.
    pub(super) refusal: Option<String>,
}

/// Collects the reference-cell arms a `Mixed` receiver's property can take, by runtime class.
///
/// A class whose answer is `Dynamic` makes the WHOLE lowering an explicit `unsupported`
/// diagnostic rather than an arm: php binds the reference to a distinct dynamic property in the
/// per-instance hash, which is a storage shape this backend cannot alias yet for any class, and a
/// ladder that quietly omitted such a class would send it to the no-cell path instead.
pub(super) fn declared_mixed_reference_property_candidates(
    ctx: &FunctionContext<'_>,
    property: &str,
    inst: &Instruction,
) -> Result<Vec<MixedReferenceCandidate>> {
    let mut candidates = Vec::new();
    for (class_name, class_info) in classes_that_may_declare(ctx, property) {
        if crate::types::checker::builtin_stdclass::is_stdclass(class_name) {
            continue;
        }
        if !class_info
            .properties
            .iter()
            .any(|(name, _)| name == property)
        {
            continue;
        }
        let refusal = match resolve_property_reference_arm(ctx, class_name, property, inst)? {
            Some(PropertyNameArm::Slot(slot)) => {
                if !slot.is_reference {
                    continue;
                }
                candidates.push(MixedReferenceCandidate {
                    candidate: MixedPropertyCandidate {
                        class_id: class_info.class_id,
                        slot,
                    },
                    refusal: None,
                });
                continue;
            }
            Some(PropertyNameArm::Refuse { message, .. }) => message,
            // A class whose `$property` resolves to the per-instance hash (a parent's PRIVATE
            // `$instanceof` seen from `ChildDefinition`) gets no arm, so a receiver of that class
            // reaches the no-cell error at run time. Refusing the whole function instead refused
            // every Symfony closure binding `&$this->instanceof` on an unrelated loader class.
            _ => continue,
        };
        // A refusal arm still needs a slot to dispatch on. It is never loaded: the arm raises.
        let Ok(slot) = resolve_property_slot_for_class(ctx, class_name, property, inst) else {
            continue;
        };
        candidates.push(MixedReferenceCandidate {
            candidate: MixedPropertyCandidate {
                class_id: class_info.class_id,
                slot,
            },
            refusal: Some(refusal),
        });
    }
    candidates.sort_by_key(|candidate| candidate.candidate.class_id);
    Ok(candidates)
}

/// The classes whose own `properties` may hold `property` for a `Mixed` receiver, in
/// `class_infos` order -- the order the scan this replaces visited them in.
///
/// The answer comes from the module's property index instead of scanning every class at every
/// site.
fn classes_that_may_declare<'a>(
    ctx: &FunctionContext<'a>,
    property: &str,
) -> Vec<(&'a String, &'a ClassInfo)> {
    let module: &'a crate::ir::Module = ctx.module;
    let classes: Vec<(&'a String, &'a ClassInfo)> = {
        let index = module.classes_by_property();
        index
            .get(property)
            .map(|classes| {
                classes
                    .iter()
                    .filter_map(|name| module.class_infos.get_key_value(name))
                    .collect()
            })
            .unwrap_or_default()
    };
    #[cfg(test)]
    MIXED_CANDIDATE_CLASSES.with(|visited| visited.set(visited.get() + classes.len()));
    classes
}

#[cfg(test)]
thread_local! {
    /// Addressable classes `mixed_class_hash_arms` asked to resolve the name against their slots.
    pub(crate) static HASH_OFFSET_SLOT_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Builds of the scope-independent mixed hash arms.
    pub(crate) static HASH_ARM_BASE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Classes `classes_that_may_declare` handed out; read by the codegen regression test.
    pub(crate) static MIXED_CANDIDATE_CLASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Collects declared-property candidates for a property read on an unknown `Mixed` object.
pub(super) fn declared_mixed_property_candidates(
    ctx: &FunctionContext<'_>,
    property: &str,
    mode: PropertyFetchMode,
    inst: &Instruction,
) -> Result<Vec<MixedPropertyReadCandidate>> {
    let mut candidates = Vec::new();
    for (class_name, class_info) in classes_that_may_declare(ctx, property) {
        if crate::types::checker::builtin_stdclass::is_stdclass(class_name) {
            continue;
        }
        let backing = property;
        if !class_info
            .properties
            .iter()
            .any(|(name, _)| name == backing)
        {
            continue;
        }
        // A strict ancestor's private slot is not addressable by this name from anywhere but the
        // class that declared it, so this receiver class is not a candidate for the read and the
        // name falls into the miss arm, which is php's dynamic-property answer.
        //
        // A name php REFUSES is a different answer again: the arm exists so the class id still
        // dispatches here, but it raises instead of reading. Without it a boxed receiver was the
        // one remaining way to read private storage from an unrelated scope by plain name.
        let arm = resolve_property_read_arm(ctx, class_name, property, mode, inst)?;
        let (slot, kind) = match arm {
            Some(PropertyNameArm::Slot(slot)) => (slot, MixedPropertyReadKind::Slot),
            Some(PropertyNameArm::Refuse { message, .. }) => {
                let Ok(slot) = resolve_property_slot_for_class(ctx, class_name, property, inst)
                else {
                    continue;
                };
                (slot, MixedPropertyReadKind::Refuse(message))
            }
            // php answers the accessor here, so the arm must exist and must NOT read the slot.
            // Dropping it would send the name to the miss arm, which warns for a value read.
            Some(PropertyNameArm::MagicDeferred) => {
                let Ok(slot) = resolve_property_slot_for_class(ctx, class_name, property, inst)
                else {
                    continue;
                };
                (slot, MixedPropertyReadKind::MagicDeferred)
            }
            // A literal name php resolves to a DYNAMIC property answers from THIS class's
            // per-instance hash, so the arm exists whenever that class reserves one. Its own
            // miss still warns for a value read, exactly like the shared miss arm, so a class
            // with no hash keeps taking that shorter route and emits the code it emitted before.
            Some(PropertyNameArm::ScopeDynamic)
                if dynamic_property_hash_offset_for_class(ctx, class_name, property)?.is_some() =>
            {
                let Ok(slot) = resolve_property_slot_for_class(ctx, class_name, property, inst)
                else {
                    continue;
                };
                (slot, MixedPropertyReadKind::ScopeDynamic)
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
    candidates.sort_by_key(|candidate| candidate.candidate.class_id);
    Ok(candidates)
}

/// Promotes an unboxed Mixed object payload into the normal result register or jumps to null.
pub(super) fn emit_mixed_object_payload_or_null(ctx: &mut FunctionContext<'_>, null_label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #6");                              // check whether the Mixed receiver holds an object payload
            ctx.emitter.instruction(&format!("b.ne {}", null_label));           // non-object Mixed receivers produce a null property result
            ctx.emitter.instruction("mov x0, x1");                              // promote the unboxed object payload for class-id dispatch
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 6");                              // check whether the Mixed receiver holds an object payload
            ctx.emitter.instruction(&format!("jne {}", null_label));            // non-object Mixed receivers produce a null property result
            ctx.emitter.instruction("mov rax, rdi");                            // promote the unboxed object payload for class-id dispatch
        }
    }
}

/// Emits class-id dispatch for declared property candidates, stdClass, and a real miss branch.
///
/// The arms are identified by CLASS ID alone. A slot is not required and deliberately not taken:
/// an arm can answer from the runtime class's per-instance hash, which has no declared slot to
/// name, and requiring one is what kept those arms out of the ladder in the first place.
///
/// Consecutive ids bound for one label take a single range test: the ~450 classes Symfony's dumped
/// container derives from itself have consecutive ids and share every inherited property's arm.
pub(super) fn emit_mixed_property_class_dispatch(
    ctx: &mut FunctionContext<'_>,
    class_ids: &[u64],
    match_labels: &[String],
    stdclass_label: &str,
    miss_label: &str,
) {
    let tests = class_id_range_tests(class_ids, match_labels);
    let (class_id_reg, scratch_reg, branch_equal, branch_below, branch_not_above) =
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("ldr x9, [x0]");                        // load the receiver class id for Mixed property dispatch
                ("x9", "x10", "b.eq", "b.lt", "b.le")
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov r11, QWORD PTR [rax]");            // load the receiver class id for Mixed property dispatch
                ("r11", "r10", "je", "jl", "jle")
            }
        };
    for (first, last, label) in tests {
        abi::emit_load_int_immediate(ctx.emitter, scratch_reg, first as i64);
        ctx.emitter.instruction(&format!("cmp {}, {}", class_id_reg, scratch_reg)); // compare the receiver class id against this declared-property owner
        if first == last {
            ctx.emitter.instruction(&format!("{} {}", branch_equal, label));    // read the declared property when the class id matches
            continue;
        }
        let next = ctx.next_label("mixed_prop_class_range_next");
        ctx.emitter.instruction(&format!("{} {}", branch_below, next));         // an id below the range cannot match it
        abi::emit_load_int_immediate(ctx.emitter, scratch_reg, last as i64);
        ctx.emitter.instruction(&format!("cmp {}, {}", class_id_reg, scratch_reg)); // compare the receiver class id against the range's last id
        ctx.emitter.instruction(&format!("{} {}", branch_not_above, label));    // read the declared property when the class id lies in the range
        ctx.emitter.label(&next);
    }
    emit_branch_to_stdclass_candidate(ctx, class_id_reg, scratch_reg, stdclass_label);
    abi::emit_jump(ctx.emitter, miss_label);
}

/// The inclusive `(first, last, label)` id ranges of a dispatch, sorted by id.
///
/// An id listed twice keeps its first label, as a ladder testing them in order would. A run of
/// two stays two tests: a range test is no shorter.
fn class_id_range_tests<'a>(class_ids: &[u64], labels: &'a [String]) -> Vec<(u64, u64, &'a str)> {
    let mut ordered: Vec<(u64, &'a str)> = class_ids
        .iter()
        .zip(labels.iter())
        .map(|(id, label)| (*id, label.as_str()))
        .collect();
    ordered.sort_by_key(|(id, _)| *id);
    ordered.dedup_by_key(|(id, _)| *id);
    let mut ranges: Vec<(u64, u64, &'a str)> = Vec::new();
    for (id, label) in ordered {
        match ranges.last_mut() {
            Some((_, last, run_label)) if *last + 1 == id && *run_label == label => *last = id,
            _ => ranges.push((id, id, label)),
        }
    }
    let mut tests = Vec::with_capacity(ranges.len());
    for (first, last, label) in ranges {
        if last == first + 1 {
            tests.push((first, first, label));
            tests.push((last, last, label));
        } else {
            tests.push((first, last, label));
        }
    }
    tests
}

#[cfg(test)]
mod class_id_range_tests_tests {
    use super::class_id_range_tests;

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn consecutive_ids_of_one_label_become_one_range() {
        let names = labels(&["a", "a", "a", "a"]);
        assert_eq!(class_id_range_tests(&[7, 5, 6, 8], &names), vec![(5, 8, "a")]);
    }

    #[test]
    fn a_gap_or_another_label_ends_a_range() {
        let names = labels(&["a", "a", "a", "b", "b", "b", "a", "a", "a"]);
        assert_eq!(
            class_id_range_tests(&[1, 2, 3, 4, 5, 6, 8, 9, 10], &names),
            vec![(1, 3, "a"), (4, 6, "b"), (8, 10, "a")]
        );
    }

    #[test]
    fn a_pair_stays_two_tests_and_a_repeated_id_keeps_its_first_label() {
        let names = labels(&["a", "a", "b"]);
        assert_eq!(
            class_id_range_tests(&[1, 2, 1], &names),
            vec![(1, 1, "a"), (2, 2, "a")]
        );
    }
}

/// Branches to the stdClass fallback when the runtime module contains stdClass metadata.
pub(super) fn emit_branch_to_stdclass_candidate(
    ctx: &mut FunctionContext<'_>,
    class_id_reg: &str,
    scratch_reg: &str,
    stdclass_label: &str,
) {
    let Some(stdclass_id) = stdclass_class_id(ctx) else {
        return;
    };
    abi::emit_load_int_immediate(ctx.emitter, scratch_reg, stdclass_id as i64);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", class_id_reg, scratch_reg)); // check whether the object uses stdClass dynamic storage
            ctx.emitter.instruction(&format!("b.eq {}", stdclass_label));       // route stdClass reads through the hash-backed helper
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", class_id_reg, scratch_reg)); // check whether the object uses stdClass dynamic storage
            ctx.emitter.instruction(&format!("je {}", stdclass_label));         // route stdClass reads through the hash-backed helper
        }
    }
}

/// Returns the runtime class id assigned to stdClass in this module.
pub(super) fn stdclass_class_id(ctx: &FunctionContext<'_>) -> Option<u64> {
    ctx.module
        .class_infos
        .iter()
        .find(|(class_name, _)| crate::types::checker::builtin_stdclass::is_stdclass(class_name))
        .map(|(_, class_info)| class_info.class_id)
}

/// Boxes or retains a declared-property load so Mixed receiver paths produce owned Mixed cells.
pub(super) fn box_mixed_property_candidate_result(ctx: &mut FunctionContext<'_>, source_ty: &PhpType) {
    // A `?ptr<T>` slot keeps its union, so address 0 is PHP null.
    let box_ty = crate::types::mixed_box_php_type(source_ty);
    let source_ty = source_ty.codegen_repr();
    if source_ty == PhpType::Mixed {
        abi::emit_incref_if_refcounted(ctx.emitter, &source_ty);
    } else {
        emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
    }
}

/// Reads a static property name from an already-unboxed stdClass payload for a fetch mode: a
/// value read of a name the object never created warns `Undefined property`, a probe is silent.
pub(super) fn emit_stdclass_read_from_loaded_object(
    ctx: &mut FunctionContext<'_>,
    property: &str,
    mode: PropertyFetchMode,
) -> Result<()> {
    if mode.is_read() {
        let base_reg = abi::int_result_reg(ctx.emitter);
        emit_scope_dynamic_property_hash_probe(ctx, "stdClass", property, base_reg, 8, true)
    } else {
        emit_stdclass_get_from_loaded_object(ctx, property);
        Ok(())
    }
}

/// Reads a static property name from an already-unboxed stdClass payload.
pub(super) fn emit_stdclass_get_from_loaded_object(ctx: &mut FunctionContext<'_>, property: &str) {
    let (label, len) = ctx.data.add_string(property.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
            abi::emit_call_label(ctx.emitter, "__rt_stdclass_get");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the unboxed stdClass object pointer to the dynamic getter
            abi::emit_symbol_address(ctx.emitter, "rsi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);
            abi::emit_call_label(ctx.emitter, "__rt_stdclass_get");
        }
    }
}

/// Branches when `__rt_mixed_unbox` returned an object payload tag.
pub(super) fn emit_branch_if_mixed_unboxed_object(ctx: &mut FunctionContext<'_>, object_label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #6");                              // runtime tag 6 means the boxed union holds an object payload
            ctx.emitter.instruction(&format!("b.eq {}", object_label));         // read the declared property only for object payloads
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 6");                              // runtime tag 6 means the boxed union holds an object payload
            ctx.emitter.instruction(&format!("je {}", object_label));           // read the declared property only for object payloads
        }
    }
}

/// Moves the low payload produced by `__rt_mixed_unbox` into the object base register.
pub(super) fn move_mixed_unboxed_object_payload(ctx: &mut FunctionContext<'_>, base_reg: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("mov {}, x1", base_reg));          // use the unboxed object pointer as the declared-property base
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, rdi", base_reg));         // use the unboxed object pointer as the declared-property base
        }
    }
}

/// Lowers `$maybeObject->property`, warning when the receiver is PHP null.
pub(super) fn lower_nullable_prop_get_with_warning(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    class_name: &str,
    property: &str,
) -> Result<()> {
    // A bare object, or a class whose descendants alone declare the name (`?Dom\Node` read for
    // `tagName` while it holds a `Dom\Element`): the run-time class picks the slot.
    if let Some(target) =
        super::property_resolution::class_property_runtime_receiver(ctx, class_name, property)
    {
        return lower_nullable_polymorphic_object_prop_get(ctx, inst, object, &target, property);
    }
    if super::known_property_reads::class_routes_to_magic_get(ctx, class_name, property) {
        return lower_nullable_magic_get(ctx, inst, object, class_name, property);
    }
    let null_label = ctx.next_label("nullable_prop_warning_null");
    let done_label = ctx.next_label("nullable_prop_warning_done");
    // A slot this scope may not read, on a class php asks instead (`__get`, or `__isset` for a
    // probe): `?R $r; $r->private` read the private value -- or died on an uninitialized one --
    // where php calls `R::__get`. The non-nullable receiver already took that answer.
    let mode = property_fetch_mode(inst);
    if matches!(
        super::property_resolution::resolve_property_read_arm(ctx, class_name, property, mode, inst)?,
        Some(PropertyNameArm::MagicDeferred)
    ) {
        let object_reg = abi::int_result_reg(ctx.emitter);
        emit_nullable_receiver_object_payload(ctx, object, &null_label, object_reg)?;
        emit_mixed_magic_get_arm(ctx, Some(class_name), property, mode, &done_label)?;
        ctx.emitter.label(&null_label);
        if inst.op != Op::NullsafePropGet && !super::property_resolution::is_compound_self_read(inst) {
            emit_property_on_null_warning(ctx, property);
        }
        emit_dynamic_property_miss_result(ctx, inst);
        ctx.emitter.label(&done_label);
        return store_if_result(ctx, inst);
    }
    let slot = resolve_property_slot_for_class(ctx, class_name, property, inst)?;
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    emit_nullable_receiver_object_payload(ctx, object, &null_label, base_reg)?;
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
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    if inst.op != Op::NullsafePropGet && !super::property_resolution::is_compound_self_read(inst) {
        emit_property_on_null_warning(ctx, property);
    }
    emit_dynamic_property_miss_result(ctx, inst);

    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Lowers a nullable property read through run-time class dispatch among `target`'s classes
/// (any object when `target` is empty), warning like php on a null receiver.
fn lower_nullable_polymorphic_object_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    target: &str,
    property: &str,
) -> Result<()> {
    let null_label = ctx.next_label("nullable_generic_prop_null");
    let done_label = ctx.next_label("nullable_generic_prop_done");
    let object_reg = abi::int_result_reg(ctx.emitter);
    emit_nullable_receiver_object_payload(ctx, object, &null_label, object_reg)?;
    lower_polymorphic_object_prop_get_from_loaded_object(ctx, inst, None, target, property)?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    if inst.op != Op::NullsafePropGet && !super::property_resolution::is_compound_self_read(inst) {
        emit_property_on_null_warning(ctx, property);
    }
    emit_dynamic_property_miss_result(ctx, inst);
    store_if_result(ctx, inst)?;

    ctx.emitter.label(&done_label);
    Ok(())
}


/// Emits PHP's warning for reading a property from null.
pub(super) fn emit_property_on_null_warning(ctx: &mut FunctionContext<'_>, property: &str) {
    let message = format!(
        "Warning: Attempt to read property \"{}\" on null\n",
        property
    );
    emit_static_property_warning(ctx, &message);
}

/// Emits `Warning: Undefined property: Class::$name` when both names are compile-time constants.
///
/// The runtime-class sibling below exists for a receiver whose class is only known at run time.
/// A scope-resolved dynamic name has both halves statically, so it needs no fragment assembly.
pub(super) fn emit_undefined_property_warning(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    property: &str,
) {
    let message = format!(
        "Warning: Undefined property: {}::${}\n",
        class_name.trim_start_matches('\\'),
        property
    );
    emit_static_property_warning(ctx, &message);
}

/// Writes one fully formed warning line through the suppressible PHP warning channel.
fn emit_static_property_warning(ctx: &mut FunctionContext<'_>, message: &str) {
    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.adrp("x1", &message_label);
            ctx.emitter.add_lo12("x1", "x1", &message_label);
            ctx.emitter
                .instruction(&format!("mov x2, #{}", message_len)); // pass the warning line byte length
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rdi", &message_label);
            ctx.emitter
                .instruction(&format!("mov esi, {}", message_len)); // pass the warning line byte length
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");
}

/// Emits `Warning: Undefined property: Class::$name` for an object already in the result register.
pub(in crate::codegen::lower_inst) fn emit_undefined_property_warning_for_loaded_object(
    ctx: &mut FunctionContext<'_>,
    property: &str,
) {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the missing-property receiver class id
            abi::emit_symbol_address(ctx.emitter, "x10", "_class_name_entries");
            ctx.emitter.instruction("lsl x11, x9, #4");                         // scale the class id to the 16-byte class-name row
            ctx.emitter.instruction("add x10, x10, x11");                       // address the receiver's class-name metadata
            ctx.emitter.instruction("ldr x1, [x10]");                           // load the receiver class-name pointer
            ctx.emitter.instruction("ldr x2, [x10, #8]");                       // load the receiver class-name byte length
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r9, QWORD PTR [rax]");                 // load the missing-property receiver class id
            abi::emit_symbol_address(ctx.emitter, "r10", "_class_name_entries");
            ctx.emitter.instruction("shl r9, 4");                               // scale the class id to the 16-byte class-name row
            ctx.emitter.instruction("mov rax, QWORD PTR [r10 + r9]");           // load the receiver class-name pointer
            ctx.emitter.instruction("mov rdx, QWORD PTR [r10 + r9 + 8]");       // load the receiver class-name byte length
        }
    }
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    emit_property_warning_fragment(ctx, b"Warning: Undefined property: ", false);
    match ctx.emitter.target.arch {
        Arch::AArch64 => abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2"),
        Arch::X86_64 => abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi"),
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning_fragment");
    emit_property_warning_fragment(ctx, format!("::${}\n", property).as_bytes(), true);
}

/// Collects every class's declared slot for `property`, for the write and initialized-probe paths.
///
/// Unlike [`declared_mixed_property_candidates`], which models php's scope-dependent READ answers
/// (refusal, deferred magic, scope-dynamic), a write or an `isset`-style probe on a declared slot
/// addresses the slot itself, so each candidate is just the class id and the slot.
pub(super) fn declared_mixed_property_slot_candidates(
    ctx: &FunctionContext<'_>,
    property: &str,
    inst: &Instruction,
) -> Result<Vec<MixedPropertyCandidate>> {
    let mut candidates = Vec::new();
    for (class_name, class_info) in classes_that_may_declare(ctx, property) {
        if crate::types::checker::builtin_stdclass::is_stdclass(class_name) {
            continue;
        }
        let backing = property;
        if !class_info
            .properties
            .iter()
            .any(|(name, _)| name == backing)
        {
            continue;
        }
        let slot = resolve_property_slot_for_class(ctx, class_name, property, inst)?;
        candidates.push(MixedPropertyCandidate {
            class_id: class_info.class_id,
            slot,
        });
    }
    candidates.sort_by_key(|candidate| candidate.class_id);
    Ok(candidates)
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins how many classes a `Mixed` receiver's property site considers.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Counts classes handed to the candidate collectors, not time: a site reading `->x` must
    //!   consider the classes declaring `x`, not every class of the program.

    use super::{HASH_OFFSET_SLOT_SCANS, MIXED_CANDIDATE_CLASSES};

    /// Classes with dynamic properties that do not declare `x` answer `->x` from their hash at the
    /// offset their slot count gives, with no slot scan: only the class declaring `x` is scanned.
    #[test]
    fn hash_arms_scan_only_the_classes_declaring_the_name() {
        let mut source = String::from("<?php\n#[\\AllowDynamicProperties]\nclass A { public int $x = 1; }\n");
        for index in 0..40 {
            source.push_str(&format!(
                "#[\\AllowDynamicProperties]\nclass D{index} {{ public int $p{index} = {index}; }}\n"
            ));
        }
        source.push_str(
            "$items = [$argc > 1 ? new A() : new D3(), 5];\n\
             foreach ($items as $o) { if (is_object($o)) { echo $o->x ?? 'none'; } }\n",
        );
        HASH_OFFSET_SLOT_SCANS.with(|count| count.set(0));
        let module = crate::ir_lower::tests::lower_source_at_for_target(
            &source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse("macos-aarch64").unwrap(),
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
        let scans = HASH_OFFSET_SLOT_SCANS.with(std::cell::Cell::get);
        eprintln!("HASH_OFFSET_SLOT_SCANS={scans}");
        assert!(scans < 10, "{scans} slot scans for one class declaring `x` among 41");
    }

    /// The arms of the classes NOT declaring the name are the same at every `$mixed->name`
    /// site: built once per codegen state, not once per site.
    #[test]
    fn hash_arm_base_is_built_once_for_all_sites() {
        let builds = |sites: usize| {
            let mut source = String::from("<?php\n");
            for index in 0..20 {
                source.push_str(&format!(
                    "#[\\AllowDynamicProperties]\nclass D{index} {{ public int $p{index} = {index}; }}\n"
                ));
            }
            source.push_str("$items = [$argc > 1 ? new D1() : new D3(), 5];\nforeach ($items as $o) { if (is_object($o)) {\n");
            for index in 0..sites {
                source.push_str(&format!("    echo $o->q{index} ?? 'none';\n"));
            }
            source.push_str("} }\n");
            let module = crate::ir_lower::tests::lower_source_at_for_target(
                &source,
                std::path::Path::new("main.php"),
                std::path::Path::new("."),
                crate::codegen::platform::Target::parse("macos-aarch64").unwrap(),
            );
            super::HASH_ARM_BASE_BUILDS.with(|count| count.set(0));
            crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
            super::HASH_ARM_BASE_BUILDS.with(std::cell::Cell::get)
        };
        let (few, many) = (builds(2), builds(24));
        assert!(few > 0, "the fixture no longer reaches the mixed hash arms");
        assert_eq!(few, many, "hash arm bases grew with the sites: {few} vs {many}");
    }

    /// 300 classes declare unrelated properties and two declare `x`: every `Mixed` read of `->x`
    /// considers those two, where it used to walk every property of all 302 classes.
    #[test]
    fn a_mixed_property_site_considers_only_the_classes_declaring_the_name() {
        let mut source = String::from("<?php\nclass A { public int $x = 1; }\nclass B { public int $x = 2; }\n");
        for index in 0..300 {
            source.push_str(&format!("class C{index} {{ public int $p{index} = {index}; }}\n"));
        }
        source.push_str(
            "$items = [$argc > 1 ? new A() : new B(), 5, 's'];\nforeach ($items as $o) { if (is_object($o)) { echo $o->x; } }\n\
             echo count($items);\n",
        );
        MIXED_CANDIDATE_CLASSES.with(|count| count.set(0));
        let module = crate::ir_lower::tests::lower_source_at_for_target(
            &source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse("macos-aarch64").unwrap(),
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
        let considered = MIXED_CANDIDATE_CLASSES.with(std::cell::Cell::get);
        eprintln!("MIXED_CANDIDATE_CLASSES={considered}");
        assert!(considered > 0, "the fixture must reach a Mixed property site");
        assert!(considered < 302, "{considered} classes considered for `->x` sites");
    }
}
