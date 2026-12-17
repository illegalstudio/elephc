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
    // A receiver typed with a class the build without the interpreter never declared -- a builtin elephc does not
    // model, such as `SimpleXMLElement` -- can only hold a value no compiled code produced. The
    // read fails at run time, when it actually executes, instead of refusing the whole body:
    // that refusal deferred Symfony's validator `XmlFileLoader` and cost the demo a whole second
    // compile.
    if let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() {
        let normalized = class_name.trim_start_matches('\\');
        if !ctx.module.class_infos.contains_key(normalized)
            && !crate::types::checker::builtin_stdclass::is_stdclass(normalized)
        {
            super::super::exceptions::emit_error(
                ctx,
                &format!("Class \"{normalized}\" is not supported by this compiled program"),
            );
            super::super::arrays::emit_array_get_null_fallback(
                ctx,
                &inst.result_php_type.codegen_repr(),
                false,
            );
            return store_if_result(ctx, inst);
        }
    }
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

/// Publishes the raise site of the pending property diagnostic.
///
/// The static message fragment already sits in the warning buffer. Warning dispatch renders the
/// default output as php's CLI does, `message in FILE on line N`, from the published site
/// (`emit_located_display`), so this records where the message ends (what a handler receives)
/// and publishes the site; appending the suffix here as well printed it twice. The caller
/// finishes the diagnostic with its newline fragment so one warning is dispatched exactly once.
pub(super) fn emit_property_warning_location(ctx: &mut FunctionContext<'_>, line: u32) {
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, scratch, "_rt_diag_pending_len", 0);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_rt_diag_warning_message_len", 0);
    // A line of 0 is an instruction with no span: the shared write helpers are built without
    // one and run for a caller that already published its own site, which a record naming
    // "entry file, line 0" would overwrite before the message is dispatched.
    if line == 0 {
        return;
    }
    // Publish the real caller location for a user error handler: one `php_site` record
    // `{file descriptor, line}`, whose zero descriptor names the entry file (see
    // `prepare_call_site`); warning dispatch expands it into the `_php_diagnostic_*` words.
    let record = ctx.data.add_words(vec![
        crate::codegen_support::data_section::DataWord::U64(0),
        crate::codegen_support::data_section::DataWord::U64(u64::from(line)),
    ]);
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, scratch, &record);
    let site = abi::php_site_symbol(&ctx.emitter.target);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &site, 0);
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
            || mode == PropertyFetchMode::Coalesce;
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

/// The class name of every class id, for recognising refusals that name the receiver's class.
pub(super) fn class_names_by_id(ctx: &FunctionContext<'_>) -> crate::fast_hash::FastMap<u64, String> {
    ctx.module
        .class_infos
        .iter()
        .map(|(name, info)| (info.class_id, name.clone()))
        .collect()
}

/// The visibility word of a read refusal that is plain php text naming the arm's own class.
///
/// Such an arm needs no per-class code: the text is composed from the receiver's class name at run
/// time. A class that keeps eval-created properties separately takes the longer probe in
/// `emit_refused_read_or_eval_child_property` instead, so it is left alone.
pub(super) fn read_arm_dynamic_refusal(
    ctx: &FunctionContext<'_>,
    class_names: &crate::fast_hash::FastMap<u64, String>,
    candidate: &MixedPropertyReadCandidate,
) -> Option<&'static str> {
    let MixedPropertyReadKind::Refuse(message) = &candidate.kind else {
        return None;
    };
    let slot = &candidate.candidate.slot;
    if ctx
        .module
        .class_infos
        .get(slot.class_name.trim_start_matches('\\'))
        .is_some_and(|info| info.eval_property_storage)
    {
        return None;
    }
    super::runtime_property_writes::refusal_message_visibility(
        class_names,
        candidate.candidate.class_id,
        &slot.property,
        message,
    )
}

/// Whether the shared arm owned by `owner` is reached: some member of its group is not answered from
/// the row table, so it dispatches to the owner's label, and the owner's body must be emitted even
/// when the owner itself is rowed.
pub(super) fn arm_group_dispatched(arm_owner: &[usize], owner: usize, is_rowed: &dyn Fn(usize) -> bool) -> bool {
    arm_owner.iter().enumerate().any(|(member, o)| *o == owner && !is_rowed(member))
}

/// For each read arm, the index of the arm whose code it shares.
///
/// Slot reads that run the same code share the first one's label and body: a subclass that
/// inherits a slot unchanged reads it exactly as its parent does, and php names the DECLARING
/// class in the `must not be accessed before initialization` error. Plain visibility refusals
/// share one body per visibility word.
pub(super) fn shared_read_arm_owners(
    ctx: &FunctionContext<'_>,
    class_names: &crate::fast_hash::FastMap<u64, String>,
    candidates: &[MixedPropertyReadCandidate],
) -> Vec<usize> {
    let grouping = std::env::var_os("ELEPHC_NO_ARM_GROUPS").is_none();
    let mut first_for_key: crate::fast_hash::FastMap<String, usize> = Default::default();
    let mut owners = Vec::with_capacity(candidates.len());
    for (index, candidate) in candidates.iter().enumerate() {
        let key = if !grouping {
            format!("unique|{index}")
        } else if let Some(visibility) = read_arm_dynamic_refusal(ctx, class_names, candidate) {
            format!("refuse-dynamic|{visibility}")
        } else if matches!(candidate.kind, MixedPropertyReadKind::Slot) {
            slot_arm_key(ctx, &candidate.candidate.slot)
        } else {
            format!("unique|{index}")
        };
        owners.push(*first_for_key.entry(key).or_insert(index));
    }
    owners
}

/// What a slot read's code depends on. See [`shared_read_arm_owners`].
fn slot_arm_key(ctx: &FunctionContext<'_>, slot: &PropertySlot) -> String {
    format!(
        "slot|{}|{}|{:?}|{}|{}|{}|{}|{:?}",
        super::runtime_property_writes::message_class_for_slot(ctx, slot),
        slot.property,
        slot.php_type,
        slot.offset,
        slot.is_declared,
        slot.is_packed,
        slot.is_reference,
        slot.width,
    )
}

/// [`shared_read_arm_owners`] for a ladder whose refusals carry a fixed message: only slot reads
/// share, because a refusal names its own class.
pub(super) fn shared_slot_arm_owners(
    ctx: &FunctionContext<'_>,
    candidates: &[MixedPropertyReadCandidate],
) -> Vec<usize> {
    let grouping = std::env::var_os("ELEPHC_NO_ARM_GROUPS").is_none();
    let mut first_for_key: crate::fast_hash::FastMap<String, usize> = Default::default();
    candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            if grouping && matches!(candidate.kind, MixedPropertyReadKind::Slot) {
                *first_for_key
                    .entry(slot_arm_key(ctx, &candidate.candidate.slot))
                    .or_insert(index)
            } else {
                index
            }
        })
        .collect()
}

/// Re-picks each shared group's body owner among the members `served_elsewhere` leaves out, so an
/// arm that keeps its inline probe always branches to a body that is emitted.
fn live_arm_owners(owners: &[usize], served_elsewhere: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut first_live: crate::fast_hash::FastMap<usize, usize> = Default::default();
    owners
        .iter()
        .enumerate()
        .map(|(index, owner)| {
            if served_elsewhere(index) { *owner } else { *first_live.entry(*owner).or_insert(index) }
        })
        .collect()
}

/// For each class-hash read arm, the index of the first arm with the same hash offset.
pub(super) fn shared_hash_arm_owners(arms: &[MixedClassHashArm]) -> Vec<usize> {
    let grouping = std::env::var_os("ELEPHC_NO_ARM_GROUPS").is_none();
    let mut first_for_offset: crate::fast_hash::FastMap<usize, usize> = Default::default();
    arms.iter()
        .enumerate()
        .map(|(index, arm)| {
            if grouping {
                *first_for_offset.entry(arm.hash_offset).or_insert(index)
            } else {
                index
            }
        })
        .collect()
}

/// The smallest number of read arms that is worth a table.
///
/// Reads are the hot path and a read through the table costs a name hash, a binary search over
/// `classes x names` rows and a kind dispatch, which is more than the class search and the one or
/// two name probes of a short inline ladder (measured: a five-class program read 4.5 % more
/// instructions per `$o->$name` through the table). The table only pays for itself in code size
/// once the ladder is long, so a program with fewer arms than this keeps the inline ladder and its
/// reads cost what they always did. Writes and removals have no such floor: their rows replace
/// probes that run one after the other, and measured faster than the inline ladders.
const GET_MIN_ROW_ARMS: usize = 256;

/// What one kind of a read table does once a row matched.
enum GetRowBody {
    /// Read a plain declared slot of this shape at the row's offset.
    Slot(PropertySlot),
    /// Raise php's visibility refusal for this word, composed from the receiver's class.
    Refuse(&'static str),
    /// php resolves the name to the receiver's own dynamic-property hash (an ancestor's private
    /// name seen from outside): read it there, with php's `Undefined property` warning on a miss
    /// when `warn` says so, naming the receiver's runtime class.
    ScopeDynamic { hash_offset: Option<usize>, warn: bool },
    /// A class-only row: the receiver's class keeps the other names in its dynamic-property hash
    /// at this offset.
    Hash(usize),
}

/// The read table of a Mixed-receiver ladder.
pub(super) struct GetRowPlan {
    /// Data symbol of the table.
    pub(super) table: String,
    /// How many rows the table holds (the class search needs it).
    pub(super) row_count: usize,
    /// One body per kind, in kind order.
    bodies: Vec<GetRowBody>,
    /// For each candidate, whether a row answers it (the ladder emits no inline arm for it).
    pub(super) rowed: Vec<bool>,
    /// For each class-hash arm, whether a class-only row answers it.
    pub(super) hash_rowed: Vec<bool>,
}

/// Plans the table of a Mixed-receiver read ladder, when it is big enough to want one.
///
/// Rows answer the arms whose whole behaviour is "read this declared slot" (php names the
/// declaring class in the uninitialized-read error, which the row carries as a throw record) or
/// "refuse with the visibility text composed from the receiver's class". Every other arm keeps
/// its inline probe and body.
pub(super) fn plan_get_rows(
    ctx: &mut FunctionContext<'_>,
    candidates: &[MixedPropertyReadCandidate],
    class_names: &crate::fast_hash::FastMap<u64, String>,
    mode: PropertyFetchMode,
    hash_arms: &[MixedClassHashArm],
) -> Result<Option<GetRowPlan>> {
    if super::runtime_property_writes::dyn_rows_disabled()
        || !ctx.has_dyn_row_cell()
        || crate::codegen::shared_static_throw::shared_throw_label(ctx).is_none()
    {
        return Ok(None);
    }
    enum Class {
        Slot(PropertySlot, Option<String>),
        Refuse(&'static str),
        ScopeDynamic { hash_offset: Option<usize>, warn: bool },
        Hash(usize),
    }
    let mut classes: Vec<Option<Class>> = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let slot = &candidate.candidate.slot;
        classes.push(match &candidate.kind {
            MixedPropertyReadKind::Slot => {
                if slot.is_packed
                    || slot.is_reference
                    || slot.width.is_some()
                    || slot.reference_declaration.is_some()
                    || slot.abstract_setter_type_error_prefix.is_some()
                    || super::typed_property_guards::slot_reads_through_lazy_getter(ctx, slot)
                {
                    None
                } else {
                    let mut shared = slot.clone();
                    shared.class_name = super::runtime_property_writes::message_class_for_slot(ctx, &shared);
                    if shared.is_declared {
                        super::typed_property_guards::uninitialized_property_record(ctx, &shared)
                            .map(|record| Class::Slot(shared, Some(record)))
                    } else {
                        // An untyped slot warns `Undefined property` from the run time instead.
                        Some(Class::Slot(shared, None))
                    }
                }
            }
            MixedPropertyReadKind::Refuse(_) => {
                read_arm_dynamic_refusal(ctx, class_names, candidate).map(Class::Refuse)
            }
            MixedPropertyReadKind::ScopeDynamic => {
                let class_name = slot.class_name.as_str();
                Some(Class::ScopeDynamic {
                    hash_offset: dynamic_property_hash_offset_for_class(ctx, class_name, &slot.property)?,
                    warn: mode.is_read() && property_name_is_scope_dynamic(ctx, class_name, &slot.property),
                })
            }
            _ => None,
        });
    }
    if classes.iter().filter(|class| class.is_some()).count() < GET_MIN_ROW_ARMS {
        return Ok(None);
    }
    let rowed = classes.iter().map(Option::is_some).collect::<Vec<_>>();
    let mut entries = candidates
        .iter()
        .zip(classes)
        .filter_map(|(candidate, class)| class.map(|class| (candidate.candidate.class_id, Some(candidate), class)))
        .collect::<Vec<_>>();
    let hash_rowed = hash_arms.iter().map(|_| true).collect::<Vec<_>>();
    for arm in hash_arms {
        entries.push((arm.class_id, None, Class::Hash(arm.hash_offset)));
    }
    // Named rows first, the class-only row after the named ones of its class.
    entries.sort_by_key(|(class_id, candidate, _)| (*class_id, candidate.is_none()));
    let mut bodies: Vec<GetRowBody> = Vec::new();
    let mut kinds: crate::fast_hash::FastMap<String, u64> = Default::default();
    let mut rows = Vec::with_capacity(entries.len());
    for (class_id, candidate, class) in entries {
        let (key, offset, record) = match &class {
            Class::Slot(slot, record) => {
                (format!("slot|{:?}|{}", slot.php_type, slot.is_declared), slot.offset as u64, record.clone())
            }
            Class::Refuse(word) => (format!("refuse|{word}"), 0, None),
            Class::ScopeDynamic { hash_offset, warn } => (format!("scope|{hash_offset:?}|{warn}"), 0, None),
            Class::Hash(offset) => (format!("hash|{offset}"), 0, None),
        };
        let kind = match kinds.get(&key) {
            Some(kind) => *kind,
            None => {
                let kind = bodies.len() as u64;
                bodies.push(match class {
                    Class::Slot(slot, _) => {
                        let mut shared = slot;
                        shared.offset = 0;
                        GetRowBody::Slot(shared)
                    }
                    Class::Refuse(word) => GetRowBody::Refuse(word),
                    Class::ScopeDynamic { hash_offset, warn } => GetRowBody::ScopeDynamic { hash_offset, warn },
                    Class::Hash(offset) => GetRowBody::Hash(offset),
                });
                kinds.insert(key, kind);
                kind
            }
        };
        rows.push(super::dyn_prop_rows::DynPropRow {
            name: candidate.map(|candidate| candidate.candidate.slot.property.clone()).unwrap_or_default(),
            class_id,
            subtree: false,
            kind,
            offset,
            descriptor: None,
            record,
            any_name: candidate.is_none(),
        });
    }
    let table = super::dyn_prop_rows::add_row_table(ctx, &rows, super::dyn_prop_rows::RowOrder::ByClass);
    Ok(Some(GetRowPlan { table, row_count: rows.len(), bodies, rowed, hash_rowed }))
}

/// Reads a name php answers from the receiver's own dynamic-property hash, for a table row.
///
/// The ladder's block is still stacked: the runtime name sits at `[sp]` and the receiver at
/// `[sp + 16]`, so the key and the classes in the `Undefined property` warning come from the run
/// time and one body serves every row of the kind. The block is released on every path.
fn emit_row_scope_dynamic_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    hash_offset: Option<usize>,
    warn: bool,
) -> Result<()> {
    let target = ctx.emitter.target;
    let miss_label = ctx.next_label("row_scope_dynamic_miss");
    let end_label = ctx.next_label("row_scope_dynamic_end");
    if let Some(hash_offset) = hash_offset {
        let object_reg = abi::symbol_scratch_reg(ctx.emitter).to_string();
        abi::emit_load_temporary_stack_slot(ctx.emitter, &object_reg, 16);
        abi::emit_load_from_address(ctx.emitter, abi::int_arg_reg_name(target, 0), &object_reg, hash_offset);
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), 0);
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), 8);
        abi::emit_call_label(ctx.emitter, "__rt_hash_get");
        abi::emit_branch_if_int_result_zero(ctx.emitter, &miss_label);
        match target.arch {
            Arch::AArch64 => ctx.emitter.instruction("mov x0, x1"),             // the boxed Mixed cell stored in the hash entry
            Arch::X86_64 => ctx.emitter.instruction("mov rax, rdi"),            // the boxed Mixed cell stored in the hash entry
        }
        emit_follow_dynamic_hash_ref_marker(ctx);
        abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
        abi::emit_jump(ctx.emitter, &end_label);
    }
    ctx.emitter.label(&miss_label);
    if warn {
        super::dyn_prop_rows::emit_row_undefined_property_warning(ctx);
    }
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    emit_boxed_null(ctx);
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
    ctx.emitter.label(&end_label);
    Ok(())
}

/// Emits the dispatch on the matched row's kind and one read body per kind.
///
/// The slot bodies run with `row_mode` on, so the uninitialized-read error comes from the row's
/// throw record, and read through the receiver plus the row's offset.
pub(super) fn emit_get_row_bodies(
    ctx: &mut FunctionContext<'_>,
    plan: &GetRowPlan,
    inst: &Instruction,
    mode: PropertyFetchMode,
    found_label: &str,
    done_label: &str,
) -> Result<()> {
    let labels = plan
        .bodies
        .iter()
        .map(|_| ctx.next_label("mixed_dyn_prop_get_row_body"))
        .collect::<Vec<_>>();
    ctx.emitter.label(found_label);
    let kinds = labels
        .iter()
        .enumerate()
        .map(|(kind, label)| (kind as u64, label.clone()))
        .collect::<Vec<_>>();
    super::dyn_prop_rows::emit_kind_dispatch(ctx, &kinds)?;
    for (body, label) in plan.bodies.iter().zip(&labels) {
        ctx.emitter.label(label);
        match body {
            GetRowBody::Refuse(word) => super::closure_scope_gate::emit_scope_refusal(ctx, word),
            GetRowBody::ScopeDynamic { hash_offset, warn } => {
                emit_row_scope_dynamic_read(ctx, inst, *hash_offset, *warn)?;
                abi::emit_jump(ctx.emitter, done_label);
            }
            GetRowBody::Hash(hash_offset) => {
                // The runtime-key helper takes the key from the stacked block and releases it.
                lower_runtime_allow_dynamic_prop_get(ctx, inst, *hash_offset, 16, 0, 32)?;
                abi::emit_jump(ctx.emitter, done_label);
            }
            GetRowBody::Slot(slot) => {
                let base_reg = abi::symbol_scratch_reg(ctx.emitter);
                let offset_reg = abi::secondary_scratch_reg(ctx.emitter);
                abi::emit_load_temporary_stack_slot(ctx.emitter, base_reg, 16);
                super::dyn_prop_rows::emit_load_row_field(
                    ctx,
                    offset_reg,
                    offset_reg,
                    super::dyn_prop_rows::OFFSET_FIELD,
                )?;
                match ctx.emitter.target.arch {
                    Arch::AArch64 => ctx.emitter.instruction(&format!("add {}, {}, {}", base_reg, base_reg, offset_reg)), // address the row's slot
                    Arch::X86_64 => ctx.emitter.instruction(&format!("add {}, {}", base_reg, offset_reg)),                // address the row's slot
                }
                ctx.row_mode = true;
                let read = (|| -> Result<Option<String>> {
                    let read_done = emit_property_read_state_guard(
                        ctx,
                        slot,
                        base_reg,
                        mode,
                        PropertyReadMissingResult::Instruction(inst),
                    )?;
                    emit_property_load(ctx, slot, base_reg)?;
                    materialize_loaded_property_result(ctx, inst, &slot.php_type)?;
                    Ok(read_done)
                })();
                ctx.row_mode = false;
                if let Some(read_done) = read? {
                    ctx.emitter.label(&read_done);
                }
                abi::emit_release_temporary_stack(ctx.emitter, 32);
                abi::emit_jump(ctx.emitter, done_label);
            }
        }
    }
    Ok(())
}

/// Lowers a runtime-name dynamic property read from a boxed `Mixed` receiver.
pub(super) fn lower_runtime_dynamic_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property_value: ValueId,
) -> Result<()> {
    // The scope-grouped outlined helper serves every read it can express. Only a body it cannot
    // (a `ReflectionProperty` scope, a non-`Mixed` result) keeps the ladder below inline.
    if try_lower_outlined_mixed_prop_get(ctx, inst, object, property_value)? {
        return Ok(());
    }
    ensure_runtime_dynamic_property_name(ctx, property_value, inst)?;
    ensure_dynamic_property_miss_supported(inst)?;
    let mode = property_fetch_mode(inst);
    let candidates = declared_mixed_property_get_candidates(ctx, mode, None, inst, None)?;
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
    let eval_done_label = ctx.next_label("mixed_dyn_prop_get_eval_done");
    let stdclass_label = ctx.next_label("mixed_dyn_prop_get_stdclass");
    let own_labels = candidates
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
    let class_names = class_names_by_id(ctx);
    let arm_owner = shared_read_arm_owners(ctx, &class_names, &candidates);
    let hash_arms = mixed_class_hash_arms(ctx, "", &magic_class_ids)?;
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

    // The hash read depends on the class's hash offset alone, so classes with the same offset
    // share one body.
    let row_plan = plan_get_rows(ctx, &candidates, &class_names, mode, &hash_arms)?;
    let row_found_label = ctx.next_label("mixed_dyn_prop_get_row_found");
    let row_miss_label = ctx.next_label("mixed_dyn_prop_get_row_miss");
    let is_rowed = |index: usize| row_plan.as_ref().is_some_and(|plan| plan.rowed[index]);
    // A row-served arm emits no body, so a group's body owner must be a member the ladder keeps:
    // an owner served by the row table would leave its sharers branching to a label never placed.
    let arm_owner = live_arm_owners(&arm_owner, &is_rowed);
    let match_labels = arm_owner.iter().map(|owner| own_labels[*owner].clone()).collect::<Vec<_>>();
    let hash_owner = live_arm_owners(&shared_hash_arm_owners(&hash_arms), |index| {
        row_plan.as_ref().is_some_and(|plan| plan.hash_rowed[index])
    });
    let hash_labels = hash_owner.iter().map(|owner| hash_labels[*owner].clone()).collect::<Vec<_>>();

    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_mixed_unboxed_not_object(ctx, &miss_no_stack_label);
    push_mixed_unboxed_object_payload(ctx);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(property_value, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);

    let dispatch_candidates = candidates
        .iter()
        .enumerate()
        .filter(|(index, _)| !is_rowed(*index))
        .map(|(_, candidate)| candidate.candidate.clone())
        .collect::<Vec<_>>();
    let dispatch_labels = match_labels
        .iter()
        .enumerate()
        .filter(|(index, _)| !is_rowed(*index))
        .map(|(_, label)| label.clone())
        .collect::<Vec<_>>();
    emit_mixed_dynamic_property_candidate_dispatch(ctx, &dispatch_candidates, &dispatch_labels);
    if let Some(plan) = &row_plan {
        super::dyn_prop_rows::emit_row_scan_by_class(ctx, &plan.table, plan.row_count, &row_found_label, &row_miss_label)?;
        ctx.emitter.label(&row_miss_label);
    }
    for (arm, label) in magic_arms.iter().zip(magic_labels.iter()) {
        emit_branch_if_stacked_object_class_matches(ctx, arm.magic.class_id, 16, label);
    }
    for (index, (arm, label)) in hash_arms.iter().zip(hash_labels.iter()).enumerate() {
        if row_plan.as_ref().is_some_and(|plan| plan.hash_rowed[index]) {
            continue;
        }
        emit_branch_if_stacked_object_class_matches(ctx, arm.class_id, 16, label);
    }
    emit_branch_if_stacked_object_is_stdclass(ctx, 16, &stdclass_label);
    abi::emit_jump(ctx.emitter, &miss_label);

    for (arm, label) in magic_arms.iter().zip(magic_labels.iter()) {
        ctx.emitter.label(label);
        emit_runtime_magic_property_arm(ctx, &arm.magic, arm.hash_offset, 16, 0, 32)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    for (index, (arm, label)) in hash_arms.iter().zip(hash_labels.iter()).enumerate() {
        if hash_owner[index] != index || row_plan.as_ref().is_some_and(|plan| plan.hash_rowed[index]) {
            continue;
        }
        ctx.emitter.label(label);
        // The arm matched this runtime class, so the offset is its own. The helper takes the
        // runtime key from the stacked block and releases that block itself.
        lower_runtime_allow_dynamic_prop_get(ctx, inst, arm.hash_offset, 16, 0, 32)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    if let Some(plan) = &row_plan {
        emit_get_row_bodies(ctx, plan, inst, mode, &row_found_label, &done_label)?;
    }
    for (index, (candidate, label)) in candidates.iter().zip(match_labels.iter()).enumerate() {
        if arm_owner[index] != index || !arm_group_dispatched(&arm_owner, index, &is_rowed) {
            continue;
        }
        ctx.emitter.label(label);
        if let Some(visibility) = read_arm_dynamic_refusal(ctx, &class_names, candidate) {
            // Composes the text from the receiver's own class name, releasing the block.
            super::closure_scope_gate::emit_scope_refusal(ctx, visibility);
            continue;
        }
        let mut shared_slot = candidate.candidate.slot.clone();
        if matches!(candidate.kind, MixedPropertyReadKind::Slot) {
            shared_slot.class_name = super::runtime_property_writes::message_class_for_slot(ctx, &shared_slot);
        }
        let slot = &shared_slot;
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
                        emit_runtime_magic_property_arm(ctx, &arm, None, 16, 0, 32)?;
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

    // An object of an eval-declared class is carried by a stdClass runtime object (or matches no
    // compiled class at all), so both arrival points ask the owning eval context before the native
    // hash answers null: `$object->{$name}` on an eval model reaches its attributes and `__get()`.
    let eval_fallback = super::mixed_property_reads::eval_owner_fallback_available(ctx);

    ctx.emitter.label(&stdclass_label);
    if eval_fallback {
        let native_stdclass_label = ctx.next_label("mixed_dyn_prop_get_stdclass_native");
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        builtins::lower_eval_owner_mixed_dynamic_property_get(
            ctx,
            object,
            property_value,
            &native_stdclass_label,
            &eval_done_label,
        )?;
        ctx.emitter.label(&native_stdclass_label);
        ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        push_mixed_unboxed_object_payload(ctx);
        let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
        ctx.load_string_value_to_regs(property_value, ptr_reg, len_reg)?;
        abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    }
    emit_runtime_stdclass_get_for_stacked_name(ctx, inst, 16, 0)?;
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&miss_label);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    if eval_fallback {
        let native_miss_label = ctx.next_label("mixed_dyn_prop_get_miss_native");
        builtins::lower_eval_owner_mixed_dynamic_property_get(
            ctx,
            object,
            property_value,
            &native_miss_label,
            &eval_done_label,
        )?;
        ctx.emitter.label(&native_miss_label);
    }
    emit_dynamic_property_miss_result(ctx, inst);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&miss_no_stack_label);
    if eval_fallback {
        let native_no_stack_label = ctx.next_label("mixed_dyn_prop_get_miss_no_stack_native");
        builtins::lower_eval_owner_mixed_dynamic_property_get(
            ctx,
            object,
            property_value,
            &native_no_stack_label,
            &eval_done_label,
        )?;
        ctx.emitter.label(&native_no_stack_label);
    }
    emit_dynamic_property_miss_result(ctx, inst);

    ctx.emitter.label(&done_label);
    ctx.emitter.label(&eval_done_label);
    store_if_result(ctx, inst)
}
