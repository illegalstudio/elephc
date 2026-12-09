//! Purpose:
//! Lowers property reads and initialization probes for known and boxed object receivers.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Reference cells, magic getters, stdClass, and dynamic-property routes stay distinct.

use super::*;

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
pub(super) const REFERENCE_WITHOUT_CELL_MESSAGE: &str =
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
    if inst.op != Op::NullsafePropGet && !super::property_resolution::is_compound_self_read(inst) {
        emit_property_on_null_warning(ctx, property);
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
        // A nullable INTERFACE has no slot layout of its own; the implementers' class-id ladder
        // (the generic path below) reads it.
        if ctx.module.class_infos.contains_key(class_name.trim_start_matches('\\')) {
            return lower_nullable_prop_get_with_warning(ctx, inst, object, &class_name, property);
        }
    }
    // A private declared slot belongs to its declaring class even when `$this` is an
    // eval-owned subclass. PHP cannot override that storage from the child, and PropSet already
    // writes this native slot directly, so routing only reads through the eval overlay loses the
    // value (notably a lazily initialized Closure) and splits one PHP property in two.
    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(class_name) if !class_name.trim_start_matches('\\').is_empty())
        && property_interface_receiver(ctx, object)?.is_none()
        && private_declared_property_slot(ctx, object, property, inst)?
    {
        return lower_native_prop_get_nonnull(ctx, inst, object, property);
    }
    if builtins::has_eval_context(ctx)
        && matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(_))
    {
        if !eval_bridge_can_defer_to_native_declared_slot(ctx, inst, object, property)? {
            return builtins::lower_eval_property_get(ctx, inst, object, property);
        }
        let native_label = ctx.next_label("prop_get_native_dispatch");
        let done_label = ctx.next_label("prop_get_dynamic_dispatch_done");
        builtins::lower_eval_owned_property_get(
            ctx,
            inst,
            object,
            property,
            &native_label,
            &done_label,
        )?;
        ctx.emitter.label(&native_label);
        lower_native_prop_get_nonnull(ctx, inst, object, property)?;
        ctx.emitter.label(&done_label);
        return Ok(());
    }
    lower_native_prop_get_nonnull(ctx, inst, object, property)
}

/// Returns true when `property` resolves to a private declared slot of the static receiver.
fn private_declared_property_slot(
    ctx: &FunctionContext<'_>,
    object: ValueId,
    property: &str,
    inst: &Instruction,
) -> Result<bool> {
    // Abstract receiver metadata may be implemented by a concrete descendant. It has no
    // physical slot on the abstract class itself, so let the ordinary polymorphic path select
    // the runtime class before attempting static slot resolution.
    if property_abstract_receiver(ctx, object, property)?.is_some() {
        return Ok(false);
    }
    // A receiver with no slot for this property is not an answer of "no" to this question — it
    // has no answer at all, and the routes below (stdClass, allow-dynamic, magic `__get`) are
    // where it belongs. Propagating the resolver's error here refused the whole read before they
    // were reached: `(object) ['vars' => []]` then `$state->vars` died with "prop_get for dynamic
    // or missing property stdClass::$vars" even though `lower_native_prop_get_nonnull` has a
    // stdClass arm three lines further on. A property that is genuinely missing still reports
    // that, from the resolve call at the end of that function.
    let Ok(slot) = resolve_property_slot(ctx, object, property, inst) else {
        return Ok(false);
    };
    // `is_declared` means "has a declared TYPE". A private slot belongs to its declaring class
    // whether or not it is typed, and only a declared property has a visibility entry below,
    // so a dynamic property still falls through. Requiring the type sent every untyped
    // `private $x` read in a method through the eval bridge -- which creates an eval context on
    // each call: Twig's `Environment::addExtension` did that for `$this->extensionSet`.
    Ok(ctx
        .module
        .class_infos
        .get(&slot.class_name)
        .and_then(|class_info| class_info.property_visibilities.get(property))
        .is_some_and(|visibility| matches!(visibility, crate::parser::ast::Visibility::Private)))
}

/// Returns whether an eval-context property read has a concrete AOT slot to fall back to.
///
/// An eval context alone is not enough to choose the overlay: native declared slots remain the
/// source of truth for native objects. Conversely, `stdClass`, allow-dynamic and magic
/// properties live in the bridge's dynamic representation even when their receiver has no
/// dynamic-class owner, so they must keep the bridge path.
fn eval_bridge_can_defer_to_native_declared_slot(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<bool> {
    // A nominal interface has no own object-slot layout. Let the bridge retain the
    // existing dynamic/polymorphic route instead of asking the class-only dynamic-property
    // resolver for a layout it cannot have.
    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(name) if name.trim_start_matches('\\').is_empty())
        || property_interface_receiver(ctx, object)?.is_some()
        || object_is_builtin_stdclass(ctx, object)?
        || dynamic_property_hash_offset_for_object(ctx, object, property)?.is_some()
        || magic_get_receiver_class(ctx, object, property)?.is_some()
    {
        return Ok(false);
    }
    Ok(resolve_property_slot(ctx, object, property, inst)
        .map(|slot| slot.is_declared)
        .unwrap_or(false))
}

/// Lowers a property read once native dispatch has been selected.
fn lower_native_prop_get_nonnull(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<()> {
    if let Some(class_name) = union_object_member_class(ctx, object)? {
        // A nullable INTERFACE (`?CacheEntry`) has no slot layout to resolve the property
        // against; its implementers do, and the boxed class-id ladder below reads whichever one
        // the run-time object is. Doctrine's second-level cache reads `$entry->class` that way.
        // A nullable CLASS answers from its own slot, unless the name lives only on its
        // descendants (`?Dom\Node` holding a `Dom\Element`, read for `tagName`): then the run-time
        // class decides, which is the boxed ladder below too.
        if ctx.module.class_infos.contains_key(class_name.trim_start_matches('\\'))
            && class_property_runtime_receiver(ctx, &class_name, property).is_none()
        {
            return lower_union_object_prop_get(ctx, inst, object, &class_name, property);
        }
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
    // A class-typed receiver whose static class does not declare the name, in a family where
    // some class answers unknown names through `__get`/`__isset` or a dynamic-property hash: the
    // runtime class decides, through the shared named-read routine the `mixed` receivers use
    // (`$node->prototype ?? 'd'` over a `Node` family holding a magic class). Without it the read
    // warned `Undefined property` and never asked `__get`.
    if let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() {
        if super::property_resolution::class_lacks_visible_property(ctx, &class_name, property)
            && super::mixed_property_reads::class_family_may_answer_unknown_names(ctx, &class_name)
            && ctx.module.class_infos.keys().any(|name| {
                name.as_str() != class_name.trim_start_matches('\\')
                    && super::property_resolution::class_is_same_or_descendant_of(ctx, name, &class_name)
            })
        {
            return lower_mixed_prop_get(ctx, inst, object, property);
        }
    }
    if let Some(interface_name) = property_interface_receiver(ctx, object)? {
        // The implementers answer by what php says about EACH of them from this scope: a
        // private or protected slot refuses, `__get` is asked, a name the class keeps in its
        // dynamic-property hash is read from it, and the fetch mode (`??`, `isset`, `empty`)
        // decides what a miss means. The by-class ladder resolves all of that
        // (`resolve_property_read_arm`); the physical-slot ladder below does not, so it only
        // answers a name no class resolves any other way (`None`: nothing declares it).
        let mode = property_fetch_mode(inst);
        // The by-class ladder answers an OWNED boxed cell. A typed result (`string`, `int`...) is
        // a borrowed slot read in the IR, which its consumers never release, so the unboxed owned
        // value the ladder produces would leak: `$reflector->name` through `\Reflector` left the
        // cell and the string behind on every read. Only a boxed result takes this route.
        let boxed_result = matches!(
            inst.result_php_type.codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        );
        if let Some(mut candidates) = narrowed_receiver_property_candidates(ctx, property, mode, inst)?
            .filter(|_| boxed_result)
        {
            candidates.retain(|candidate| {
                object_type_implements_interface(
                    ctx,
                    &candidate.candidate.slot.class_name,
                    &interface_name,
                )
            });
            return lower_declared_mixed_prop_get(ctx, inst, object, property, candidates, mode);
        }
        return lower_polymorphic_object_prop_get(ctx, inst, object, &interface_name, property);
    }
    if let Some(class_name) = property_abstract_receiver(ctx, object, property)? {
        return lower_polymorphic_object_prop_get(ctx, inst, object, &class_name, property);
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
    emit_aot_loaded_object_property_trace(ctx, object, property, &slot.php_type)?;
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

/// Emits an opt-in trace for a loaded AOT object property while preserving the
/// raw result register for normal materialization.
///
/// The trace is limited to object-shaped slots so its diagnostic helper may
/// safely inspect the loaded word as an AOT object header. It is compiled only
/// into eval-bridge programs when explicitly requested by the build environment.
fn emit_aot_loaded_object_property_trace(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property: &str,
    property_ty: &PhpType,
) -> Result<()> {
    if std::env::var_os("ELEPHC_CODEGEN_AOT_PROPERTY_TRACE").is_none()
        || !ctx.module.required_runtime_features.eval_bridge
        || !matches!(property_ty.codegen_repr(), PhpType::Object(_))
    {
        return Ok(());
    }
    let site = format!("{}|{}|typed-after", ctx.function.name, property);
    let (site_label, site_len) = ctx.data.add_string(site.as_bytes());
    let result_reg = abi::int_result_reg(ctx.emitter);
    let value_arg = abi::int_arg_reg_name(ctx.emitter.target, 3);
    abi::emit_reg_move(ctx.emitter, value_arg, result_reg);
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, result_reg, scratch_reg);
    let site_ptr_arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_symbol_address(ctx.emitter, site_ptr_arg, &site_label);
    let site_len_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_int_immediate(ctx.emitter, site_len_arg, site_len as i64);
    let receiver_arg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    ctx.load_value_to_reg(object, receiver_arg)?;
    let value_is_object_arg = abi::int_arg_reg_name(ctx.emitter.target, 4);
    abi::emit_load_int_immediate(ctx.emitter, value_is_object_arg, 1);
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_trace_aot_raw_property_receiver");
    abi::emit_call_label(ctx.emitter, &symbol);
    abi::emit_pop_reg_pair(ctx.emitter, result_reg, scratch_reg);
    Ok(())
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
        // php binds the reference to a DISTINCT dynamic property here, never to the ancestor's
        // slot: an entry of the per-instance hash, when the runtime class has one
        // (`#[AllowDynamicProperties]`). Without that storage the honest answer is the
        // `unsupported` diagnostic rather than a slot this scope may not see.
        Some(PropertyNameArm::ScopeDynamic) | None
            if super::dynamic_property_read_resolution::lower_named_dynamic_hash_ref_cell(
                ctx, inst, object, &class_name, property,
            )? =>
        {
            Ok(None)
        }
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
    if lower_typed_stdclass_ref_cell(ctx, inst, object, &property)? {
        return Ok(());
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
        emit_uninitialized_owned_ref_property_guard(ctx, &slot, int_reg);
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
    if matches!(expected.codegen_repr(), PhpType::Mixed)
        && lower_typed_stdclass_ref_cell(ctx, inst, object, &property)?
    {
        return Ok(());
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
    let stdclass_id = stdclass_class_id(ctx)
        .filter(|_| matches!(expected.codegen_repr(), PhpType::Mixed));
    if candidates.is_empty() && stdclass_id.is_none() {
        return Err(CodegenIrError::unsupported(format!(
            "load_prop_ref_cell_checked on Mixed receiver for property ${} with no \
             reference-property class",
            property
        )));
    }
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
    // Classes without this reference property have no matching cell.
    let mut dispatch = mixed_reference_dispatch_candidates(&candidates);
    let mut dispatch_labels = match_labels.clone();
    let stdclass_label = stdclass_id.map(|class_id| {
        let label = ctx.next_label("mixed_propref_stdclass");
        dispatch.push(class_id);
        dispatch_labels.push(label.clone());
        label
    });
    emit_mixed_property_class_dispatch(
        ctx,
        &dispatch,
        &dispatch_labels,
        &null_label,
        &null_label,
    );
    if let Some(label) = &stdclass_label {
        emit_stdclass_ref_cell_arm(ctx, label, property, &done_label);
    }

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
            promote_mixed_property_reference(ctx, slot);
        } else {
            any_mismatch = true;
            abi::emit_jump(ctx.emitter, &mismatch_label);
        }
        abi::emit_jump(ctx.emitter, &done_label);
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

/// Loads the cell of a `stdClass` receiver's property, an entry of its hash, and answers whether
/// the receiver was one.
fn lower_typed_stdclass_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<bool> {
    let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() else {
        return Ok(false);
    };
    if !crate::types::checker::builtin_stdclass::is_stdclass(&class_name) {
        return Ok(false);
    }
    let arm = ctx.next_label("stdclass_propref");
    let done = ctx.next_label("stdclass_propref_done");
    ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
    emit_stdclass_ref_cell_arm(ctx, &arm, property, &done);
    ctx.emitter.label(&done);
    store_ref_cell_pointer_result(ctx, inst)?;
    Ok(true)
}

/// The class id of `stdClass`, when the program has it.
fn stdclass_class_id(ctx: &FunctionContext<'_>) -> Option<u64> {
    ctx.module
        .class_infos
        .iter()
        .find(|(name, _)| crate::types::checker::builtin_stdclass::is_stdclass(name))
        .map(|(_, info)| info.class_id)
}

/// The `stdClass` arm of a Mixed-receiver reference read (the dispatch left the object in the
/// integer result register): the property is an entry of the instance's hash, made a reference
/// in place (`__rt_stdclass_prop_ref_cell`).
fn emit_stdclass_ref_cell_arm(
    ctx: &mut FunctionContext<'_>,
    label: &str,
    property: &str,
    done_label: &str,
) {
    ctx.emitter.label(label);
    let (name_label, name_len) = ctx.data.add_string(property.as_bytes());
    let (ptr_reg, len_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // the stdClass object
            ("rsi", "rdx")
        }
    };
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &name_label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, name_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_prop_ref_cell");
    abi::emit_jump(ctx.emitter, done_label);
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
    let stdclass_id = stdclass_class_id(ctx);
    if candidates.is_empty() && stdclass_id.is_none() {
        return Err(CodegenIrError::unsupported(format!(
            "load_prop_ref_cell on Mixed receiver for property ${} with no reference-property class",
            property
        )));
    }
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
    // Classes without this reference property have no matching cell.
    let mut dispatch = mixed_reference_dispatch_candidates(&candidates);
    let mut dispatch_labels = match_labels.clone();
    let stdclass_label = stdclass_id.map(|class_id| {
        let label = ctx.next_label("mixed_propref_stdclass");
        dispatch.push(class_id);
        dispatch_labels.push(label.clone());
        label
    });
    emit_mixed_property_class_dispatch(
        ctx,
        &dispatch,
        &dispatch_labels,
        &null_label,
        &null_label,
    );
    if let Some(label) = &stdclass_label {
        emit_stdclass_ref_cell_arm(ctx, label, property, &done_label);
    }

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
            emit_uninitialized_owned_ref_property_guard(
                ctx,
                &candidate.candidate.slot,
                int_reg,
            );
        }
        promote_mixed_property_reference(ctx, &candidate.candidate.slot);
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&null_label);
    // NEVER a zero cell pointer: see `REFERENCE_WITHOUT_CELL_MESSAGE`.
    super::super::exceptions::emit_error(ctx, REFERENCE_WITHOUT_CELL_MESSAGE);

    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

pub(super) use crate::codegen::UNSET_TYPED_PROPERTY_PAYLOAD;

/// Lowers `PropNotUnset`: false only when the slot was emptied by `unset()`, true for a slot that
/// holds a value and for a typed slot nothing initialized yet.
fn lower_prop_not_unset(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    property: &str,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let result = abi::int_result_reg(ctx.emitter);
    let slot = match ctx.value_php_type(object)?.codegen_repr() {
        PhpType::Object(_) => resolve_property_slot(ctx, object, property, inst).ok(),
        _ => None,
    };
    let Some(slot) = slot.filter(|slot| !slot.is_packed) else {
        abi::emit_load_int_immediate(ctx.emitter, result, 1);
        return store_if_result(ctx, inst);
    };
    let present = ctx.next_label("prop_not_unset_present");
    let done = ctx.next_label("prop_not_unset_done");
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(object, base_reg)?;
    if slot.is_reference {
        // An untyped reference slot has no unset marker to tell.
        if !slot.is_declared {
            abi::emit_load_int_immediate(ctx.emitter, result, 1);
            return store_if_result(ctx, inst);
        }
        let cell_reg = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_load_from_address(ctx.emitter, cell_reg, base_reg, slot.offset);
        super::typed_property_guards::emit_reference_cell_not_unset(ctx, cell_reg, &present, &done);
        return store_if_result(ctx, inst);
    }
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, marker_reg, base_reg, slot.offset + 8);
    abi::emit_load_int_immediate(ctx.emitter, sentinel_reg, UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    let x86 = ctx.emitter.target.arch == Arch::X86_64;
    ctx.emitter.instruction(&format!("cmp {marker_reg}, {sentinel_reg}"));     // is the slot marked uninitialized or unset?
    ctx.emitter.instruction(&if x86 { format!("jne {present}") } else { format!("b.ne {present}") }); // it holds a value
    if slot.is_declared {
        // A typed slot is unset only when the explicit-unset payload sits beside the marker.
        abi::emit_load_from_address(ctx.emitter, marker_reg, base_reg, slot.offset);
        ctx.emitter.instruction(&format!("cmp {marker_reg}, #{UNSET_TYPED_PROPERTY_PAYLOAD}").replace('#', if x86 { "" } else { "#" })); // the explicit-unset payload?
        abi::emit_load_int_immediate(ctx.emitter, result, 0);
        ctx.emitter.instruction(&if x86 { format!("je {done}") } else { format!("b.eq {done}") }); // unset by unset()
        abi::emit_load_int_immediate(ctx.emitter, result, 1);
        abi::emit_jump(ctx.emitter, &done);
    } else {
        // An untyped slot carries the marker only after `unset()`.
        abi::emit_load_int_immediate(ctx.emitter, result, 0);
        abi::emit_jump(ctx.emitter, &done);
    }
    ctx.emitter.label(&present);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers a declared object-property initialization probe.
pub(in crate::codegen::lower_inst) fn lower_prop_initialized(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if let Some(Immediate::PropNotUnset(data)) = inst.immediate {
        let property = ctx
            .module
            .data
            .strings
            .get(data.as_raw() as usize)
            .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))?
            .clone();
        return lower_prop_not_unset(ctx, inst, &property);
    }
    let object = expect_operand(inst, 0)?;
    let property = property_name_immediate(ctx, inst)?.to_string();
    // A raw scalar or array receiver (`int $value` read as `$value->x ?? 'd'`) holds no object
    // slot at all: php answers the quiet probe as "not initialized" without touching the value,
    // and unboxing a raw payload as a Mixed cell would fault.
    if matches!(
        ctx.value_php_type(object)?.codegen_repr(),
        PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::Str
            | PhpType::Void
            | PhpType::TaggedScalar
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
    ) {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        return store_if_result(ctx, inst);
    }
    if let Some((class_name, true)) = nullable_object_receiver_class(ctx, object)? {
        if super::property_resolution::class_lacks_visible_property(ctx, &class_name, &property) {
            return lower_mixed_prop_initialized(ctx, inst, object, &property, Some(&class_name), false);
        }
        return lower_boxed_prop_initialized(ctx, inst, object, &class_name, &property);
    }
    if let Some(class_name) = union_object_member_class(ctx, object)? {
        if super::property_resolution::class_lacks_visible_property(ctx, &class_name, &property) {
            return lower_mixed_prop_initialized(ctx, inst, object, &property, None, false);
        }
        return lower_boxed_prop_initialized(ctx, inst, object, &class_name, &property);
    }
    // An interface or a bare `object` has no slot layout: the runtime class decides in the read that follows, so the
    // probe only answers false for the null sentinel of a missed element read.
    let generic_object = matches!(ctx.value_php_type(object)?.codegen_repr(),
        PhpType::Object(name) if name.trim_start_matches('\\').is_empty());
    if generic_object || receiver_is_interface(ctx, object)? {
        let base_reg = abi::symbol_scratch_reg(ctx.emitter);
        ctx.load_value_to_reg(object, base_reg)?;
        let null_label = ctx.next_label("prop_initialized_null_receiver");
        let done_label = ctx.next_label("prop_initialized_done");
        let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
        crate::codegen::sentinels::emit_branch_if_null_container(
            ctx.emitter,
            base_reg,
            scratch_reg,
            &null_label,
        );
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(&null_label);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        ctx.emitter.label(&done_label);
        return store_if_result(ctx, inst);
    }
    // A receiver with no single object layout — an untyped parameter, a `mixed` local, a union of
    // two classes — has no slot to read here; its class is settled by runtime dispatch instead.
    if !matches!(
        ctx.value_php_type(object)?.codegen_repr(),
        PhpType::Object(_)
    ) {
        if super::outlined_dynamic_property::try_lower_outlined_named_mixed_prop_init(ctx, inst, object, &property)? {
            return Ok(());
        }
        return lower_mixed_prop_initialized(ctx, inst, object, &property, None, false);
    }
    // A class-typed receiver whose static class does not declare the name: the object may be a
    // subclass that does (`$this->prototype instanceof self && !isset($this->prototype->prototype)`
    // on a `NodeDefinition` property), or a dynamic or magic property. The runtime class decides.
    if let PhpType::Object(class_name) = ctx.value_php_type(object)?.codegen_repr() {
        if super::property_resolution::class_lacks_visible_property(ctx, &class_name, &property) {
            return lower_mixed_prop_initialized(ctx, inst, object, &property, Some(&class_name), true);
        }
    }
    let slot = resolve_property_slot(ctx, object, &property, inst)?;
    if !slot.is_declared && !slot_supports_untyped_unset_marker(&slot) {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        return store_if_result(ctx, inst);
    }
    let slot = resolve_property_slot(ctx, object, &property, inst)?;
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
        let visibility = class_info.property_visibilities.get(property)
            .unwrap_or(&crate::parser::ast::Visibility::Public);
        let declaring_class = class_info.property_declaring_classes.get(property)
            .map(String::as_str).unwrap_or(normalized);
        if super::super::callable_descriptors::codegen_can_access_member(
            ctx, declaring_class, visibility,
        ) {
            return false;
        }
    }
    // A class that allows dynamic properties may hold the name in its own hash, which php reads
    // before it ever calls `__get` (guzzle's `FnStream` stores its `_fn_*` callables there). The
    // runtime plan below reads the hash and answers a miss from `__get`.
    // Reserved scope storage counts too: a class with `__get` and no `__set` keeps the dynamic
    // property a write created (`$o->b = 3`), and php reads it before `__get` is consulted.
    if class_info.dynamic_property_hash_is_name_addressable() {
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
    super::super::emit_resolved_method_call(ctx, &target)?;
    // A probe typed `?int` holds its answer as payload plus tag; an `int`/`bool`/`void` `__get`
    // returns the payload alone, so the tag register still holds whatever the call left there.
    if inst.result_php_type.codegen_repr() == PhpType::TaggedScalar
        && !target.by_ref_return
        && matches!(
            target.return_ty.codegen_repr(),
            PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never
        )
    {
        super::super::coerce_loaded_value_to_tagged_scalar(ctx, &target.return_ty.codegen_repr())?;
        return store_if_result(ctx, inst);
    }
    store_method_call_result(ctx, inst, &target)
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
    super::super::emit_resolved_method_call(ctx, &target)?;
    store_method_call_result(ctx, inst, &target)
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
    if property_fetch_mode(inst).is_read() {
        // A value read of a name the object never created warns `Undefined property` and answers
        // null; `isset()`, `empty()` and `??` stay silent and take the shared runtime getter.
        // The standard object keeps its property hash at offset 8.
        let base_reg = abi::symbol_scratch_reg(ctx.emitter);
        ctx.load_value_to_reg(object, base_reg)?;
        emit_scope_dynamic_property_hash_probe(ctx, "stdClass", property, base_reg, 8, true)?;
    } else {
        emit_stdclass_get_call(ctx, object, property)?;
    }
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
/// Replaces the boxed hash entry in the result register by the value it holds when the entry is
/// a reference marker (`$r = &$object->name` made it one): a read yields the referenced value,
/// as `__rt_stdclass_get` does for stdClass, not the marker (which read as an empty string).
pub(super) fn emit_follow_dynamic_hash_ref_marker(ctx: &mut FunctionContext<'_>) {
    let local = ctx.next_label("dyn_hash_ref_follow");
    let retry = format!("{local}_retry");
    let value = format!("{local}_value");
    let (box_reg, scratch) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x0", "x9"),
        Arch::X86_64 => ("rax", "r10"),
    };
    ctx.emitter.label(&retry);
    crate::codegen_support::ref_markers::emit_follow_boxed_ref_marker(
        ctx.emitter, box_reg, scratch, &retry, &value, &local,
    );
    ctx.emitter.label(&value);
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
    emit_follow_dynamic_hash_ref_marker(ctx);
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
    super::super::emit_resolved_method_call(ctx, &target)?;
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
    super::super::emit_resolved_method_call(ctx, &isset)?;
    if isset.by_ref_return {
        super::runtime_magic_reads::preserve_and_release_reference_bool(ctx);
    }
    emit_magic_isset_result_bool(ctx, &isset);
    let absent_label = ctx.next_label("hash_magic_empty_absent");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &absent_label);
    match &get {
        Some(get) => {
            emit_magic_get_args(ctx, object, property)?;
            super::super::emit_resolved_method_call(ctx, get)?;
            super::mixed_property_reads::box_magic_result(ctx, get);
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
    emit_follow_dynamic_hash_ref_marker(ctx);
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
    let mode = PropertyFetchMode::Coalesce;
    // Without a callable accessor arm (a getter whose result cannot be boxed, or a by-reference
    // name), keep the previous hash-then-getter lowering rather than answering null.
    let Some(magic) = magic_property_arm(ctx, class_name, mode)? else {
        return emit_hash_or_magic_get_read(ctx, inst, object, class_name, property, hash_offset);
    };
    let done = ctx.next_label("hash_magic_probe_done");
    match hash_offset {
        Some(hash_offset) => {
            let base_reg = abi::symbol_scratch_reg(ctx.emitter);
            ctx.load_value_to_reg(object, base_reg)?;
            emit_hash_property_read(ctx, class_name, property, base_reg, hash_offset, mode, &done)?;
        }
        None => {
            ctx.load_value_to_reg(object, abi::int_result_reg(ctx.emitter))?;
            emit_magic_property_arm(ctx, &magic, property, &done)?;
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
    emit_follow_dynamic_hash_ref_marker(ctx);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&miss_label);
    emit_boxed_null(ctx);
    ctx.emitter.label(&done_label);
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())
}
