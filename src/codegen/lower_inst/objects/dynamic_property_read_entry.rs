//! Purpose:
//! Lowers nullsafe and runtime-name property-read entry points.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Name evaluation and null-container warnings remain PHP-observable in the same order.

use super::*;

/// Lowers a nullsafe declared-property read for nullable object receivers.
pub(in crate::codegen::lower_inst) fn lower_nullsafe_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let property = property_name_immediate(ctx, inst)?.to_string();
    let Some((class_name, nullable)) = nullable_object_receiver_class(ctx, object)? else {
        return Err(CodegenIrError::unsupported(format!(
            "{} for receiver PHP type {:?}",
            inst.op.name(),
            raw_value_php_type(ctx, object)?
        )));
    };
    if !nullable {
        return lower_prop_get(ctx, inst);
    }
    let slot = resolve_property_slot_for_class(ctx, &class_name, &property, inst)?;
    let null_label = ctx.next_label("nullsafe_prop_null");
    let done_label = ctx.next_label("nullsafe_prop_done");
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
    emit_boxed_null(ctx);
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Lowers a dynamic property read against declared slots on statically known objects.
pub(in crate::codegen::lower_inst) fn lower_dynamic_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let property_value = expect_operand(inst, 1)?;
    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(_)) {
        return lower_object_dynamic_prop_get_with_null_guard(
            ctx,
            inst,
            object,
            property_value,
        );
    }
    lower_dynamic_prop_get_nonnull(ctx, inst, object, property_value)
}

/// Guards a statically typed object before evaluating any runtime-name property
/// representation that would otherwise dereference the null-container sentinel.
pub(super) fn lower_object_dynamic_prop_get_with_null_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property_value: ValueId,
) -> Result<()> {
    let null_label = ctx.next_label("dynamic_prop_get_null_receiver");
    let done_label = ctx.next_label("dynamic_prop_get_done");
    let object_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, object_reg)?;
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        object_reg,
        scratch_reg,
        &null_label,
    );
    lower_dynamic_prop_get_nonnull(ctx, inst, object, property_value)?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    emit_dynamic_property_on_null_warning(ctx, property_value)?;
    // Property reads keep the legacy zero-float miss shape: their null result is never
    // re-tested for null the way a silent `??` element read is.
    super::super::arrays::emit_array_get_null_fallback(ctx, &inst.result_php_type.codegen_repr(), false);
    store_if_result(ctx, inst)?;

    ctx.emitter.label(&done_label);
    Ok(())
}

/// Selects dynamic-property lowering after a typed object receiver has been
/// proven non-null, or for receiver shapes with their own runtime null checks.
pub(super) fn lower_dynamic_prop_get_nonnull(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property_value: ValueId,
) -> Result<()> {
    if property_fetch_mode(inst) == PropertyFetchMode::QuietRead {
        return super::unset_property_reads::lower(ctx, inst, object, property_value);
    }
    if let Some(property) = const_string_operand(ctx, property_value)? {
        return lower_const_dynamic_prop_get(ctx, object, property, inst);
    }
    if matches!(
        ctx.value_php_type(object)?.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return lower_runtime_dynamic_mixed_prop_get(ctx, inst, object, property_value);
    }
    if object_is_builtin_stdclass(ctx, object)? {
        return lower_runtime_dynamic_stdclass_prop_get(ctx, inst, object, property_value);
    }
    lower_runtime_dynamic_declared_prop_get(ctx, object, property_value, inst)
}

/// Emits PHP's runtime-name warning for a dynamic property read on null.
pub(super) fn emit_dynamic_property_on_null_warning(
    ctx: &mut FunctionContext<'_>,
    property_value: ValueId,
) -> Result<()> {
    emit_property_warning_fragment(ctx, b"Warning: Attempt to read property \"", false);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.load_string_value_to_regs(property_value, "x1", "x2")?,
        Arch::X86_64 => ctx.load_string_value_to_regs(property_value, "rdi", "rsi")?,
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning_fragment");
    emit_property_warning_fragment(ctx, b"\" on null\n", true);
    Ok(())
}

/// Writes one static fragment through the suppressible PHP warning channel.
pub(super) fn emit_property_warning_fragment(ctx: &mut FunctionContext<'_>, bytes: &[u8], complete: bool) {
    let (label, len) = ctx.data.add_string(bytes);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rdi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", len as i64);
        }
    }
    abi::emit_call_label(ctx.emitter, if complete { "__rt_diag_warning" } else { "__rt_diag_warning_fragment" });
}

/// Publishes the source location the warning dispatcher appends to the displayed diagnostic.
///
/// The runtime writer owns the ` in FILE on line N` suffix so the same buffer can also hand a
/// user error handler the message without it. The producer only records where the statement is;
/// appending the suffix here would duplicate it in the default output.
///
/// Line 0 is a write in compiler-built code, such as a prelude's `__unserialize()`. PHP reports
/// it at the user's call, which the entering call site already published, so nothing replaces it.
pub(super) fn emit_property_warning_location(ctx: &mut FunctionContext<'_>, line: u32) {
    let shared = crate::codegen::shared_literal_property_write::receives_source_line(ctx);
    if line == 0 && !shared {
        return;
    }
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    let keep = ctx.next_label("property_warning_site_kept");
    if shared {
        crate::codegen::shared_literal_property_write::emit_source_line(ctx, scratch, line);
        abi::emit_branch_if_zero_wide(ctx.emitter, scratch, &keep);
    }
    abi::emit_symbol_address(ctx.emitter, scratch, "_script_source_file");
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_file", 0);
    abi::emit_load_symbol_to_reg(ctx.emitter, scratch, "_script_source_file_len", 0);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_file_len", 0);
    if line >= crate::span::SYNTHETIC_LINE_BASE {
        // A compiler-written body (`ReflectionProperty::setValue()`) reports the line that called it.
        let live = [
            abi::int_result_reg(ctx.emitter),
            abi::secondary_scratch_reg(ctx.emitter),
            abi::tertiary_scratch_reg(ctx.emitter),
        ];
        for reg in live {
            abi::emit_push_reg(ctx.emitter, reg);
        }
        crate::codegen::lower_inst::core_builtins::lower_diagnostic_caller_line(ctx);
        abi::emit_store_reg_to_symbol(ctx.emitter, live[0], "_php_diagnostic_line", 0);
        for reg in live.into_iter().rev() {
            abi::emit_pop_reg(ctx.emitter, reg);
        }
        return;
    }
    crate::codegen::shared_literal_property_write::emit_source_line(ctx, scratch, line);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_line", 0);
    if shared {
        ctx.emitter.label(&keep);
    }
}

/// Answers an `isset()`/`empty()` probe that found no property.
///
/// The checker types the probe with `__get`'s return type, which may be a scalar with no null
/// spelling; there the only consumer is the emptiness test, so the type's empty value stands in
/// for null (`0`, `false`, `0.0`, `""`).
fn emit_absent_probe_result(ctx: &mut FunctionContext<'_>, inst: &Instruction) {
    match inst.result_php_type.codegen_repr() {
        PhpType::Int | PhpType::Bool => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        PhpType::Float => match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.emitter.instruction("fmov d0, xzr"),           // an absent property probes as 0.0
            Arch::X86_64 => ctx.emitter.instruction("xorpd xmm0, xmm0"),        // an absent property probes as 0.0
        },
        PhpType::Str => {
            let (pointer, length) = abi::string_result_regs(ctx.emitter);
            abi::emit_load_int_immediate(ctx.emitter, pointer, 0);
            abi::emit_load_int_immediate(ctx.emitter, length, 0);
        }
        _ => emit_dynamic_property_miss_result(ctx, inst),
    }
}

/// Lowers a dynamic property read when the property expression is a literal string.
pub(super) fn lower_const_dynamic_prop_get(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property: &str,
    inst: &Instruction,
) -> Result<()> {
    if matches!(
        ctx.value_php_type(object)?.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return lower_mixed_prop_get(ctx, inst, object, property);
    }
    if object_is_builtin_stdclass(ctx, object)? {
        return lower_stdclass_prop_get(ctx, inst, object, property);
    }
    let mode = property_fetch_mode(inst);
    if let Some(class_name) = magic_get_receiver_class(ctx, object, property)? {
        // `isset()`/`empty()` on a class with `__get` but no `__isset` find nothing and never
        // call `__get`: the probe answers null.
        let has_isset = ctx
            .module
            .class_infos
            .get(class_name.trim_start_matches('\\'))
            .is_some_and(|info| info.methods.contains_key(&php_symbol_key("__isset")));
        // A real per-instance hash entry answers before `__get`: only a name the hash does
        // not hold is php's absent probe. Let the runtime plan below probe the hash.
        let has_hash =
            dynamic_property_hash_offset_for_class(ctx, &class_name, property)?.is_some();
        let skips_get = mode.skips_get_without_isset() && !has_isset && !has_hash;
        if skips_get {
            emit_absent_probe_result(ctx, inst);
            return store_if_result(ctx, inst);
        }
        // A probe of a name the hash may hold must reach the runtime plan below before
        // `__get`: a stored entry wins, and a miss is php's absent answer (or the magic
        // accessor pair). `isset()` and `empty()` never call `__get` directly.
        let probe_magic = mode.skips_get_without_isset()
            || mode == PropertyFetchMode::Probe;
        let probe_hash_precedes_get = has_hash
            && (probe_magic || mode.uses_magic_get());
        // A probe must keep its accessor pair: `empty()` and `isset()` ask `__isset` before
        // `__get`, and a `??` Empty fetch does the same. Only a VALUE read goes straight to
        // the getter here.
        if !probe_hash_precedes_get && !probe_magic {
            return lower_magic_get_prop(ctx, inst, object, &class_name, property);
        }
    }
    // Same runtime-class rule as the `PropGet` sibling: a name php does not answer from a declared
    // slot on the STATIC class is decided per runtime class, kind and all.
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
            "const_dyn_prop_get",
            DispatchStackCleanup::NONE,
            |ctx, arm| emit_dynamic_plan_read(ctx, inst, object, property, arm, mode),
        );
    }
    // A literal name reaches an inaccessible slot only where the checker tolerates the access.
    // php raises for a value read and answers a probe `null`; neither may read the slot, and on a
    // class that declares an accessor php reports nothing at all.
    if let PhpType::Object(class_name) = ctx.value_php_type(object)? {
        match resolve_property_read_arm(ctx, &class_name, property, mode, inst)? {
            // Only a value read reaches this arm; a probe drops it below.
            Some(PropertyNameArm::Refuse { message, .. }) => {
                super::super::exceptions::emit_error(ctx, &message);
                return Ok(());
            }
            // `MagicDeferred` is php's accessor answer this compiler cannot dispatch yet, and
            // `None` is a probe of a refused name. Both answer php `null` without reading the
            // slot, which holds storage this scope may not see.
            Some(PropertyNameArm::MagicDeferred) | None => {
                emit_dynamic_property_miss_result(ctx, inst);
                return store_if_result(ctx, inst);
            }
            _ => {}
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

/// Lowers a runtime-name dynamic property read from a boxed `Mixed` receiver.
pub(super) fn lower_runtime_dynamic_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property_value: ValueId,
) -> Result<()> {
    if let Some(label) = crate::codegen::shared_property_read::helper_label(ctx, inst) {
        crate::codegen::shared_property_read::emit_call(ctx, object, property_value, &label)?;
        return store_if_result(ctx, inst);
    }
    ensure_runtime_dynamic_property_name(ctx, property_value, inst)?;
    ensure_dynamic_property_miss_supported(inst)?;
    let mode = property_fetch_mode(inst);
    let candidates = declared_mixed_property_get_candidates(ctx, mode, None, inst)?;
    // Magic accessors return an owned Mixed snapshot. Keep narrower result ABIs on their existing
    // miss path until they can consume that snapshot without changing their physical contract.
    let magic_supported = inst.result_php_type.codegen_repr() == PhpType::Mixed;
    let magic_arms = if magic_supported {
        runtime_magic_read_arms(ctx, mode)?
    } else {
        Vec::new()
    };
    let magic_class_ids = magic_arms
        .iter()
        .map(|arm| arm.magic.class_id)
        .collect::<Vec<_>>();
    let done_label = ctx.next_label("mixed_dyn_prop_get_done");
    let miss_label = ctx.next_label("mixed_dyn_prop_get_miss");
    let miss_no_stack_label = ctx.next_label("mixed_dyn_prop_get_miss_no_stack");
    let stdclass_label = ctx.next_label("mixed_dyn_prop_get_stdclass");
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "mixed_dyn_prop_get_{}",
                label_fragment(&candidate.candidate.slot.property)
            ))
        })
        .collect::<Vec<_>>();
    // A runtime name a class does not DECLARE can still live in that class's own per-instance
    // hash. Without an arm for it the name reached a miss path that understands `stdClass` alone,
    // so an `#[\AllowDynamicProperties]` user class answered `null` for a key it really held.
    // The arms are per CLASS, because the name is only known at run time; the declared (class,
    // name) probes above run first, so a name the class declares keeps its declared answer.
    let hash_arms = runtime_class_hash_arms(ctx, &magic_class_ids);
    let magic_labels = magic_arms
        .iter()
        .map(|arm| {
            ctx.next_label(&format!(
                "mixed_dyn_prop_get_magic_{}",
                label_fragment(&arm.magic.class_name)
            ))
        })
        .collect::<Vec<_>>();
    let hash_labels = hash_arms
        .iter()
        .map(|arm| {
            ctx.next_label(&format!(
                "mixed_dyn_prop_get_hash_{}",
                label_fragment(&arm.class_name)
            ))
        })
        .collect::<Vec<_>>();

    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_mixed_unboxed_not_object(ctx, &miss_no_stack_label);
    push_mixed_unboxed_object_payload(ctx);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(property_value, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);

    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        emit_branch_if_mixed_dynamic_property_candidate_matches(
            ctx,
            candidate.candidate.class_id,
            &candidate.candidate.slot.property,
            label,
        );
    }
    for (arm, label) in magic_arms.iter().zip(magic_labels.iter()) {
        emit_branch_if_stacked_object_class_matches(ctx, arm.magic.class_id, 16, label);
    }
    for (arm, label) in hash_arms.iter().zip(hash_labels.iter()) {
        emit_branch_if_stacked_object_class_matches(ctx, arm.class_id, 16, label);
    }
    emit_branch_if_stacked_object_is_stdclass(ctx, 16, &stdclass_label);
    abi::emit_jump(ctx.emitter, &miss_label);

    for (arm, label) in magic_arms.iter().zip(magic_labels.iter()) {
        ctx.emitter.label(label);
        emit_runtime_magic_property_arm(ctx, inst, &arm.magic, arm.hash_offset, 16, 0, 32)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    for (arm, label) in hash_arms.iter().zip(hash_labels.iter()) {
        ctx.emitter.label(label);
        // The arm matched this runtime class, so the offset is its own. The helper takes the
        // runtime key from the stacked block and releases that block itself.
        lower_runtime_allow_dynamic_prop_get(ctx, inst, arm.hash_offset, 16, 0, 32)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        let slot = &candidate.candidate.slot;
        let base_reg = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_load_temporary_stack_slot(ctx.emitter, base_reg, 16);
        // Only `Slot` touches storage. Every temporary block is released BEFORE the arm's own
        // exit, so the unwinder and `done` both see the same stack pointer on every path.
        match &candidate.kind {
            // php refuses the read from this scope.
            MixedPropertyReadKind::Refuse(message) => {
                abi::emit_release_temporary_stack(ctx.emitter, 32);
                emit_refused_read_or_eval_child_property(
                    ctx, slot, message, base_reg, mode, &done_label,
                )?;
                continue;
            }
            // php makes this name invisible on this class, so it answers from the per-instance
            // hash and a value read that finds nothing warns `Undefined property`. The shared miss
            // arm cannot do it: it answers for every unmatched name, including the ones this
            // compiler still reports silently.
            MixedPropertyReadKind::ScopeDynamic => {
                let class_name = slot.class_name.clone();
                let property = slot.property.clone();
                abi::emit_release_temporary_stack(ctx.emitter, 32);
                emit_scope_dynamic_property_read(
                    ctx, inst, &class_name, &property, base_reg, mode,
                )?;
                abi::emit_jump(ctx.emitter, &done_label);
                continue;
            }
            // php answers `__get` or `__isset` for this declared name without reading its slot.
            MixedPropertyReadKind::MagicDeferred => {
                if magic_supported {
                    if let Some(arm) = magic_property_arm(ctx, &slot.class_name, mode)? {
                        emit_runtime_magic_property_arm(ctx, inst, &arm, None, 16, 0, 32)?;
                        abi::emit_jump(ctx.emitter, &done_label);
                        continue;
                    }
                }
                abi::emit_release_temporary_stack(ctx.emitter, 32);
                emit_dynamic_property_miss_result(ctx, inst);
                abi::emit_jump(ctx.emitter, &done_label);
                continue;
            }
            MixedPropertyReadKind::Slot => {}
        }
        let read_done = emit_property_read_state_guard(
            ctx,
            slot,
            base_reg,
            property_fetch_mode(inst),
            PropertyReadMissingResult::Instruction(inst),
        )?;
        emit_property_load(ctx, slot, base_reg)?;
        materialize_loaded_property_result(ctx, inst, &slot.php_type)?;
        if let Some(read_done) = read_done {
            ctx.emitter.label(&read_done);
        }
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&stdclass_label);
    emit_runtime_stdclass_get_for_stacked_name(ctx, inst, 16, 0)?;
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&miss_label);
    super::magic_calls::emit_staged_miss_report(ctx, inst, 16, 0);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    emit_dynamic_property_miss_result(ctx, inst);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&miss_no_stack_label);
    emit_dynamic_property_miss_result(ctx, inst);

    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}
