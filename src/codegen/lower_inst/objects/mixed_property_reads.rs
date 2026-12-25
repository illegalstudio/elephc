//! Purpose:
//! Lowers property reads from boxed Mixed and union receivers.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Runtime class dispatch produces owned Mixed results and preserves null warnings.

use super::*;
use crate::codegen::lower_inst::MethodCallTarget;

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
    emit_property_on_null_warning(ctx, inst, property);
    // Nullable property results arrive as `TaggedScalar` (`int|null`), `Mixed`/`Union`, or a
    // pointer/string form. `miss_reads_as_null = false` only changes the bare-`Float` arm, which a
    // nullable result does not use; every other arm materializes PHP null for its result type.
    super::super::arrays::emit_array_get_null_fallback(
        ctx,
        &inst.result_php_type.codegen_repr(),
        false,
    );

    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Lowers `$mixed->property` through the shared stdClass-aware runtime helper.
pub(super) fn lower_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    if let Some(label) = crate::codegen::shared_literal_property_read::helper_label(ctx, inst, property) {
        crate::codegen::shared_literal_property_read::emit_call(ctx, object, &label)?;
        return store_if_result(ctx, inst);
    }
    let mode = property_fetch_mode(inst);
    let candidates = declared_mixed_property_candidates(ctx, property, mode, inst)?;
    // A user class may answer this name exclusively from its per-instance property hash. Such
    // a class contributes no declared candidate, but still needs the class-id ladder below. A
    // direct fallback to the stdClass-shaped helper would lose that class altogether.
    let has_hash_arms = !mixed_class_hash_arms(ctx, property, &[])?.is_empty();
    // A class answering undeclared names from `__get` needs an arm as well: the runtime helper
    // knows stdClass alone, so without one the read warned `Undefined property` instead.
    let has_magic_arms = !mixed_magic_get_arms(ctx, property, mode, &[])?.is_empty();
    if !candidates.is_empty() || has_hash_arms || has_magic_arms {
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
    let mut dispatch = candidates
        .iter()
        .map(|candidate| candidate.candidate.class_id)
        .collect::<Vec<_>>();
    // A class that keeps this name in its own per-instance hash gets an arm too, even though it
    // declares no slot for it. Without one an `#[\AllowDynamicProperties]` user class fell into
    // the miss path, which understands `stdClass` alone, and could not read back what a write
    // through the same Mixed receiver had just stored in its hash.
    let hash_arms = mixed_class_hash_arms(ctx, property, &dispatch)?;
    for arm in &hash_arms {
        match_labels.push(ctx.next_label(&format!(
            "mixed_prop_hash_{}",
            label_fragment(&arm.class_name)
        )));
        dispatch.push(arm.class_id);
    }
    // Classes that answer this name from `__get` (or `__isset` for a probe), after the slot and
    // hash arms so a declared or stored name keeps its own answer.
    let magic_arms = mixed_magic_get_arms(ctx, property, mode, &dispatch)?;
    for arm in &magic_arms {
        match_labels.push(ctx.next_label(&format!(
            "mixed_prop_magic_{}",
            label_fragment(&arm.class_name)
        )));
        dispatch.push(arm.class_id);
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

    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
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
            // php answers `__get` or `__isset`: call them when their result can be boxed without
            // dropping an owner, otherwise answer null as before.
            MixedPropertyReadKind::MagicDeferred => {
                let class_name = candidate.candidate.slot.class_name.clone();
                match magic_property_arm(ctx, &class_name, mode)? {
                    Some(arm) => emit_magic_property_arm(ctx, &arm, property, &done_label)?,
                    None => emit_boxed_null(ctx),
                }
                abi::emit_jump(ctx.emitter, &done_label);
                continue;
            }
            MixedPropertyReadKind::Slot => {}
        }
        let slot = &candidate.candidate.slot;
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

    let magic_labels = match_labels.iter().skip(candidates.len() + hash_arms.len());
    for (arm, label) in magic_arms.iter().zip(magic_labels) {
        ctx.emitter.label(label);
        emit_magic_property_arm(ctx, arm, property, &done_label)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&stdclass_label);
    emit_stdclass_get_from_loaded_object(ctx, property);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&miss_label);
    if mode.is_read() {
        emit_undefined_property_warning_for_loaded_object(ctx, property);
    }
    emit_boxed_null(ctx);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    // Only the boxed path reaches here, with `__rt_mixed_unbox`'s tag still in place.
    if mode.warns_on_non_object()
        && !matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(_))
    {
        emit_property_on_non_object_warning(ctx, inst, property);
    }
    emit_boxed_null(ctx);

    ctx.emitter.label(&done_label);
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Runtime Mixed tags of non-object payloads, with the name `zend_zval_value_name()` gives.
/// Tag 3 (bool) is handled apart: php names the value, `true` or `false`.
const NON_OBJECT_TAG_VALUE_NAMES: [(u64, &str); 7] = [
    (8, "null"),
    (0, "int"),
    (1, "string"),
    (2, "float"),
    (4, "array"),
    (5, "array"),
    (9, "resource"),
];

/// Emits php's `Attempt to read property "p" on <value>` for a non-object Mixed receiver.
///
/// Expects `__rt_mixed_unbox`'s result: the runtime tag in the first result register and the
/// payload word in the second (`x0`/`x1`, `rax`/`rdi`), as `emit_mixed_object_payload_or_null`
/// leaves them when it branches away from the object path.
pub(super) fn emit_property_on_non_object_warning(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    property: &str,
) {
    let done = ctx.next_label("prop_non_object_warning_done");
    let true_label = ctx.next_label("prop_non_object_true");
    let false_label = ctx.next_label("prop_non_object_false");
    let arms: Vec<(u64, &str, String)> = NON_OBJECT_TAG_VALUE_NAMES
        .iter()
        .map(|(tag, name)| (*tag, *name, ctx.next_label("prop_non_object_warning")))
        .collect();
    let arm64 = ctx.emitter.target.arch == Arch::AArch64;
    let (tag, payload, beq, jmp) = if arm64 { ("x0", "x1", "b.eq", "b") } else { ("rax", "rdi", "je", "jmp") };
    let imm = |value: u64| if arm64 { format!("#{value}") } else { format!("{value}") };
    ctx.emitter.instruction(&format!("cmp {tag}, {}", imm(3)));                 // runtime tag 3 = bool payload
    ctx.emitter.instruction(&format!("{} {}", if arm64 { "b.ne" } else { "jne" }, arms[0].2)); // other kinds go through the tag ladder
    ctx.emitter.instruction(&format!("cmp {payload}, {}", imm(0)));             // php names a bool by its value
    ctx.emitter.instruction(&format!("{beq} {false_label}"));                   // zero payload is false
    ctx.emitter.instruction(&format!("{jmp} {true_label}"));                    // any other payload is true
    // The ladder starts at the first arm's label, so its first compare re-tests the same tag.
    let mut ladder = Vec::new();
    for (index, (value, _, label)) in arms.iter().enumerate() {
        if index == 0 {
            ctx.emitter.label(label);
        }
        ladder.push((*value, ctx.next_label("prop_non_object_emit")));
        let target = &ladder.last().expect("ladder arm").1;
        ctx.emitter.instruction(&format!("cmp {tag}, {}", imm(*value)));       // identify the payload kind for php's wording
        ctx.emitter.instruction(&format!("{beq} {target}"));                    // warn naming this payload kind
    }
    ctx.emitter.instruction(&format!("{jmp} {done}"));                          // unknown tags stay silent
    for ((_, name, _), (_, target)) in arms.iter().zip(&ladder) {
        ctx.emitter.label(target);
        super::super::core_builtins::publish_diagnostic_site(ctx, inst);
        emit_static_property_warning(ctx, &format!("Warning: Attempt to read property \"{property}\" on {name}\n"));
        abi::emit_jump(ctx.emitter, &done);
    }
    ctx.emitter.label(&true_label);
    super::super::core_builtins::publish_diagnostic_site(ctx, inst);
    emit_static_property_warning(ctx, &format!("Warning: Attempt to read property \"{property}\" on true\n"));
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&false_label);
    super::super::core_builtins::publish_diagnostic_site(ctx, inst);
    emit_static_property_warning(ctx, &format!("Warning: Attempt to read property \"{property}\" on false\n"));
    ctx.emitter.label(&done);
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

/// Classes, not yet in `dispatched`, that answer `property` from `__get`/`__isset` because they
/// neither declare it nor resolve it to a dynamic slot: php calls the accessor for such a name.
pub(super) fn mixed_magic_get_arms(
    ctx: &mut FunctionContext<'_>,
    property: &str,
    mode: PropertyFetchMode,
    dispatched: &[u64],
) -> Result<Vec<MixedMagicArm>> {
    let mut names: Vec<String> = ctx
        .module
        .class_infos
        .iter()
        .filter(|(name, info)| {
            !crate::types::checker::builtin_stdclass::is_stdclass(name)
                && !dispatched.contains(&info.class_id)
                && !info.properties.iter().any(|(declared, _)| declared == property)
                && (info.methods.contains_key(&php_symbol_key("__get"))
                    || (mode == PropertyFetchMode::Isset
                        && info.methods.contains_key(&php_symbol_key("__isset"))))
        })
        .map(|(name, _)| name.clone())
        .collect();
    names.sort();
    let mut arms = Vec::new();
    for name in names {
        if let Some(arm) = magic_property_arm(ctx, &name, mode)? {
            arms.push(arm);
        }
    }
    arms.sort_by_key(|arm| arm.class_id);
    Ok(arms)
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

/// Lowers a `Mixed` receiver through the runtime stdClass-style property helper.
pub(super) fn lower_runtime_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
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
    abi::emit_call_label(ctx.emitter, "__rt_mixed_property_get");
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
pub(super) struct MixedClassHashArm {
    /// Runtime class id the arm matches on.
    pub(super) class_id: u64,
    /// That class's name, which php reports in its creation notice and its warning.
    pub(super) class_name: String,
    /// That class's own `8 + slots * 16` hash offset.
    pub(super) hash_offset: usize,
}

/// Collects the classes that answer `property` from their own hash and are NOT already an arm.
///
/// `declared_class_ids` are the classes the caller's declared-name ladder already covers, so a
/// class stays with the answer its declared arm gives it and is never probed twice. `stdClass` is
/// excluded because every ladder probes it separately, through its own runtime helper.
pub(super) fn mixed_class_hash_arms(
    ctx: &FunctionContext<'_>,
    property: &str,
    declared_class_ids: &[u64],
) -> Result<Vec<MixedClassHashArm>> {
    let mut arms = Vec::new();
    for (class_name, class_info) in &ctx.module.class_infos {
        if crate::types::checker::builtin_stdclass::is_stdclass(class_name)
            || declared_class_ids.contains(&class_info.class_id)
        {
            continue;
        }
        let Some(hash_offset) = dynamic_property_hash_offset_for_class(ctx, class_name, property)?
        else {
            continue;
        };
        arms.push(MixedClassHashArm {
            class_id: class_info.class_id,
            class_name: class_name.clone(),
            hash_offset,
        });
    }
    arms.sort_by_key(|arm| arm.class_id);
    Ok(arms)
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
    for (class_name, class_info) in &ctx.module.class_infos {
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
            _ => {
                return Err(CodegenIrError::unsupported(format!(
                    "{} for a Mixed receiver whose class {} resolves ${} to a dynamic property; \
                     binding a reference into the per-instance property hash is not supported",
                    inst.op.name(),
                    class_name,
                    property
                )))
            }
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

/// Collects declared-property candidates for a property read on an unknown `Mixed` object.
pub(super) fn declared_mixed_property_candidates(
    ctx: &FunctionContext<'_>,
    property: &str,
    mode: PropertyFetchMode,
    inst: &Instruction,
) -> Result<Vec<MixedPropertyReadCandidate>> {
    let mut candidates = Vec::new();
    for (class_name, class_info) in &ctx.module.class_infos {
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
pub(super) fn emit_mixed_property_class_dispatch(
    ctx: &mut FunctionContext<'_>,
    class_ids: &[u64],
    match_labels: &[String],
    stdclass_label: &str,
    miss_label: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the receiver class id for Mixed property dispatch
            for (class_id, label) in class_ids.iter().zip(match_labels.iter()) {
                abi::emit_load_int_immediate(ctx.emitter, "x10", *class_id as i64);
                ctx.emitter.instruction("cmp x9, x10");                         // compare the receiver class id against this declared-property owner
                ctx.emitter.instruction(&format!("b.eq {}", label));            // read the declared property when the class id matches
            }
            emit_branch_to_stdclass_candidate(ctx, "x9", "x10", stdclass_label);
            abi::emit_jump(ctx.emitter, miss_label);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r11, QWORD PTR [rax]");                // load the receiver class id for Mixed property dispatch
            for (class_id, label) in class_ids.iter().zip(match_labels.iter()) {
                abi::emit_load_int_immediate(ctx.emitter, "r10", *class_id as i64);
                ctx.emitter.instruction("cmp r11, r10");                        // compare the receiver class id against this declared-property owner
                ctx.emitter.instruction(&format!("je {}", label));              // read the declared property when the class id matches
            }
            emit_branch_to_stdclass_candidate(ctx, "r11", "r10", stdclass_label);
            abi::emit_jump(ctx.emitter, miss_label);
        }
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
    if super::known_property_reads::class_routes_to_magic_get(ctx, class_name, property) {
        return lower_nullable_magic_get(ctx, inst, object, class_name, property);
    }
    let slot = resolve_property_slot_for_class(ctx, class_name, property, inst)?;
    let null_label = ctx.next_label("nullable_prop_warning_null");
    let done_label = ctx.next_label("nullable_prop_warning_done");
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
    emit_property_on_null_warning(ctx, inst, property);
    // Nullable property results arrive as `TaggedScalar` (`int|null`), `Mixed`/`Union`, or a
    // pointer/string form. `miss_reads_as_null = false` only changes the bare-`Float` arm, which a
    // nullable result does not use; every other arm materializes PHP null for its result type.
    super::super::arrays::emit_array_get_null_fallback(
        ctx,
        &inst.result_php_type.codegen_repr(),
        false,
    );

    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Emits PHP's warning for reading a property from null, located at the read itself.
///
/// The published diagnostic line otherwise still names the last call site, so a read inside a
/// function would report the caller's line.
pub(super) fn emit_property_on_null_warning(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    property: &str,
) {
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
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
pub(super) fn emit_undefined_property_warning_for_loaded_object(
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
