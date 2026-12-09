//! Purpose:
//! Emits the weak-mode typed-property guard ONCE per module per declared type and calls it from
//! every declared-slot store, instead of re-emitting the tag dispatch, the coercion diagnostics
//! and the refusals at each site.
//!
//! Called from:
//! - `emit_mixed_property_type_guard()` in the parent module, at every site that stores a boxed
//!   `Mixed`/`Union` value into a declared property.
//! - `crate::codegen::block_emit` through `emit_pending_property_guard_helpers()`, which writes
//!   the helper bodies right behind the function that first asked for them.
//!
//! Key details:
//! - Measured on the compiled Symfony console, the inline guard was 31% of the binary: 86 M of
//!   275 M instructions under `*_typed_prop_*` labels, 62 M of them the OBJECT arm alone -- the
//!   accepted-class id ladder -- repeated at 322 392 sites while the number of distinct declared
//!   types is a few thousand. Everything in a guard except two strings depends on the declared
//!   type alone, so the type is the helper's key.
//! - Helper key: the declared `PhpType`. The class and property names exist only in `TypeError`
//!   text, and that text is a RUNTIME argument (below), so one helper serves every property of
//!   the type. The class-id ladders are a function of the module, which is constant, and the
//!   `eval` bridge flag is a module fact too, so neither belongs in the key.
//! - Calling convention. In: the boxed `Mixed` pointer in the first integer argument register and
//!   a pointer to a refusal descriptor in the second. The descriptor is a two-word data record,
//!   `[pointer, length]` of the text that follows the source type in php's message --
//!   ` to property C::$p of type T` -- so the helper composes `Cannot assign <source>` + that.
//!   Out: the integer result register holds `0` when the value is accepted as it stands (the
//!   ordinary conversion path then applies) and `1` when the site must produce a replacement
//!   value itself. A guard whose declared type never coerces gets no result and no test at all.
//!   Every other outcome throws; the helper never returns after a refusal.
//! - What stays at the site is exactly the part that needs the site: the arms that BUILD a value
//!   (union member coercion, `__toString`). They store the replacement in the slot's own
//!   representation and release the site's source box according to the site's ownership of it,
//!   neither of which a shared body can know. The helper answers `1` for such an arm before doing
//!   anything to the value, so the site runs the whole arm, diagnostics included, exactly once.
//! - The helper runs BEFORE the destination is touched and only reads the box, so a refused
//!   assignment still leaves the previous slot contents owned and intact. Deprecations are
//!   written from inside the helper, before the store, in the order the inline guard wrote them.
//!   The site sets nothing the helper overwrites: the creation line of the throwable is resolved
//!   by the unwinder from the same runtime state as before, and the extra frame between the
//!   raise and the `catch` is the shape `shared_static_throw` already pins as unwindable.
//! - The descriptor lives in the reserved nested-call register for the whole helper body. Several
//!   arms push and pop scratch frames of their own, so a stack slot would move under the refusal
//!   path; the register does not, and `shared_helper`'s frame has already preserved it for the
//!   caller.
//! - Helper bodies are emitted behind the function that requested them, never inside it, so the
//!   requesting function stays one contiguous region and a parallel codegen worker can bracket
//!   the helper with the keyed-helper markers the merge already deduplicates on.

use super::*;
use crate::codegen::context::{helper_marker_scope, HELPER_MARKER_CLOSE, HELPER_MARKER_OPEN};
use crate::codegen::data_section::{DataSection, DataWord};
use crate::codegen::shared_helper::emit_shared_helper;
use crate::codegen::shared_state::SharedCodegenState;
use crate::ir::Module;

/// Readable part of a guard helper's entry symbol.
const HELPER_PREFIX: &str = "typed_prop_guard";

/// Bytes of scratch frame the helper keeps: the boxed value, padded to the 16-byte stack grain.
const HELPER_FRAME_BYTES: usize = 16;
/// Where the helper parks the boxed value so a call in the middle of an arm cannot lose it.
pub(super) const BOX_OFFSET: usize = 0;

/// What the helper answers in the integer result register when the value is acceptable as is.
const VERDICT_ACCEPT: i64 = 0;
/// What the helper answers when the site must build a replacement value.
const VERDICT_COERCE: i64 = 1;

/// Readable part of a coercion helper's entry symbol.
const COERCE_PREFIX: &str = "typed_prop_coerce";

/// Key part of the helper judging a STRICT assignment through a reference held by a property.
const REFERENCE_STRICT_MARK: &str = "refstrict";

/// The cache key of the helper enforcing `php_type`.
fn helper_key(php_type: &PhpType, strict: bool) -> String {
    if strict {
        format!("{}:strict:{:?}", HELPER_PREFIX, php_type)
    } else {
        format!("{}:{:?}", HELPER_PREFIX, php_type)
    }
}

/// The cache key of the helper building the replacement value for `php_type`; `with_guard` selects
/// the variant that runs the type's guard first.
fn coerce_helper_key(php_type: &PhpType, with_guard: bool) -> String {
    format!("{}:{}:{:?}", COERCE_PREFIX, if with_guard { "store" } else { "arms" }, php_type)
}

/// Builds the refusal descriptor of a store into `slot` and returns its data symbol.
///
/// An inherited abstract setter words its refusal as `<prefix><source> given` instead of
/// `Cannot assign <source> to property ...`, so the prefix travels in the descriptor too.
/// `via_reference` words the refusal `to reference held by property`, as php does for a store
/// through a reference a typed property holds.
fn refusal_descriptor(ctx: &mut FunctionContext<'_>, slot: &PropertySlot, via_reference: bool) -> String {
    let (prefix, message) = match &slot.abstract_setter_type_error_prefix {
        Some(prefix) => (prefix.clone(), String::from(" given")),
        None => (
            String::from("Cannot assign "),
            format!(
                " to {} {}::${} of type {}",
                if via_reference { "reference held by property" } else { "property" },
                slot.class_name,
                slot.property,
                php_type_name(&slot.php_type)
            ),
        ),
    };
    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    let (prefix_label, prefix_len) = ctx.data.add_string(prefix.as_bytes());
    ctx.data.add_words(vec![
        DataWord::Symbol(message_label),
        DataWord::U64(message_len as u64),
        DataWord::Symbol(prefix_label),
        DataWord::U64(prefix_len as u64),
    ])
}

/// Loads the refusal descriptor of the store being emitted into `reg`.
///
/// A body shared by many `(class, name)` pairs (`dyn_prop_rows`) reads it from the matched table
/// row; every other body addresses the data record its own site built.
fn emit_descriptor_address(ctx: &mut FunctionContext<'_>, reg: &str, descriptor: &str) -> Result<()> {
    if ctx.row_mode {
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        return super::super::dyn_prop_rows::emit_load_row_field(
            ctx,
            reg,
            scratch,
            super::super::dyn_prop_rows::DESCRIPTOR_FIELD,
        );
    }
    abi::emit_symbol_address(ctx.emitter, reg, descriptor);
    Ok(())
}

/// Builds the refusal descriptor of a row of a shared runtime-name body and returns its symbol.
pub(super) fn row_refusal_descriptor(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
) -> String {
    refusal_descriptor(ctx, slot, false)
}

/// Calls the plain (never merged with the coercion helper) shared guard helper of `slot`'s
/// declared type and strictness with `value` and the refusal descriptor; the helper throws php's
/// `TypeError` for a refused value and answers whether the site must build a replacement, which
/// this judge-only call ignores. `via_reference` words the refusal `to reference held by
/// property`.
pub(super) fn emit_guard_call(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    slot: &PropertySlot,
    strict: bool,
    via_reference: bool,
) -> Result<()> {
    let key = helper_key(&slot.php_type, strict);
    let label = ctx.keyed_global_label(&key, HELPER_PREFIX);
    ctx.shared
        .request_property_guard_helper(&key, &label, &slot.php_type, strict);
    load_value_to_first_int_arg(ctx, value)?;
    let descriptor = if ctx.row_mode { String::new() } else { refusal_descriptor(ctx, slot, via_reference) };
    let descriptor_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    emit_descriptor_address(ctx, descriptor_reg, &descriptor)?;
    abi::emit_call_label(ctx.emitter, &label);
    Ok(())
}

/// Judges a candidate for a reference held by a typed property against the DECLARED type.
///
/// `slot.php_type` is the boxed candidate storage (`mixed`) and `slot.reference_declaration` the
/// declaration, so the shared helper must be keyed and planned from the latter, in the
/// assignment's strictness; planning from the storage type accepted every value. The arms that
/// build a replacement value stay at the site, planned by the caller (`actions`).
pub(super) fn emit_reference_guard(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    slot: &PropertySlot,
    actions: &[TagAction],
    strict: bool,
) -> Result<Option<String>> {
    let mut judged = slot.clone();
    if let Some(declared) = judged.reference_declaration.take() {
        judged.php_type = declared;
    }
    if strict {
        let key = format!("{}:{}:{:?}", HELPER_PREFIX, REFERENCE_STRICT_MARK, judged.php_type);
        let label = ctx.keyed_global_label(&key, HELPER_PREFIX);
        ctx.shared.request_property_guard_helper(&key, &label, &judged.php_type, true);
        load_value_to_first_int_arg(ctx, value)?;
        let descriptor = refusal_descriptor(ctx, &judged, true);
        let descriptor_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
        emit_descriptor_address(ctx, descriptor_reg, &descriptor)?;
        abi::emit_call_label(ctx.emitter, &label);
    } else {
        emit_guard_call(ctx, value, &judged, false, true)?;
    }
    // The helper only refuses. Whether a replacement is built is the arms' own decision, from the
    // tag: the weak plan accepts values (numeric strings, ints into floats) the candidate converts.
    if !actions.iter().any(produces_value) {
        return Ok(None);
    }
    let fragment = label_fragment(&slot.property);
    let accept_label = ctx.next_label(&format!("typed_prop_accept_{}", fragment));
    let done_label = ctx.next_label(&format!("typed_prop_coerced_{}", fragment));
    emit_coercion_arms(ctx, ArmHost::Site(value), slot, actions, &accept_label, &done_label)?;
    ctx.emitter.label(&accept_label);
    Ok(Some(done_label))
}

/// Emits the call to the shared guard, and the site-side coercion arms when the type has any.
///
/// Returns the label the caller must emit after its own value materialization, as the inline
/// guard did: `Some` only when a coercion arm produced a value that bypasses it. Weak mode only:
/// a strict store coerces nothing and goes through `emit_guard_call`, whose helper is keyed by
/// (type, strictness) apart from the merged coercion helpers.
pub(super) fn emit_outlined_guard(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    slot: &PropertySlot,
    actions: &[TagAction],
    shared_arms: bool,
) -> Result<Option<String>> {
    let coerces = actions.iter().any(produces_value);
    // A type with value-building arms is served by ONE call: the coercion helper runs the guard
    // first. A reference-held declaration words the guard's refusals differently, so it keeps the
    // guard and the coercion helper apart.
    let merged = coerces && shared_arms && slot.reference_declaration.is_none();
    let key = helper_key(&slot.php_type, false);
    let guard_label = ctx.keyed_global_label(&key, HELPER_PREFIX);
    let label = if merged {
        let store_key = coerce_helper_key(&slot.php_type, true);
        let store_label = ctx.keyed_global_label(&store_key, COERCE_PREFIX);
        ctx.shared
            .request_property_guard_helper(&store_key, &store_label, &slot.php_type, false);
        store_label
    } else {
        ctx.shared
            .request_property_guard_helper(&key, &guard_label, &slot.php_type, false);
        guard_label
    };

    load_value_to_first_int_arg(ctx, value)?;
    let descriptor = if ctx.row_mode { String::new() } else { refusal_descriptor(ctx, slot, false) };
    let descriptor_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    emit_descriptor_address(ctx, descriptor_reg, &descriptor)?;
    abi::emit_call_label(ctx.emitter, &label);

    if !coerces {
        return Ok(None);
    }
    let fragment = label_fragment(&slot.property);
    let accept_label = ctx.next_label(&format!("typed_prop_accept_{}", fragment));
    let done_label = ctx.next_label(&format!("typed_prop_coerced_{}", fragment));
    if !merged && !shared_arms {
        // The caller plans the arms itself: they stay at the site, as they always were.
        abi::emit_branch_if_int_result_zero(ctx.emitter, &accept_label);
        emit_coercion_arms(ctx, ArmHost::Site(value), slot, actions, &accept_label, &done_label)?;
        ctx.emitter.label(&accept_label);
        return Ok(Some(done_label));
    }
    if !merged {
        abi::emit_branch_if_int_result_zero(ctx.emitter, &accept_label);
        // The arms that build a replacement value live in the type's shared coercion helper: the
        // site only passes the box and a refusal descriptor, then stores what comes back.
        let coerce_key = coerce_helper_key(&slot.php_type, false);
        let coerce_label = ctx.keyed_global_label(&coerce_key, COERCE_PREFIX);
        ctx.shared
            .request_property_guard_helper(&coerce_key, &coerce_label, &slot.php_type, false);
        load_value_to_first_int_arg(ctx, value)?;
        let coerce_descriptor = if ctx.row_mode {
            // The row's descriptor already holds php's `Cannot assign ` prefix and the suffix.
            String::new()
        } else if slot.abstract_setter_type_error_prefix.is_none() {
            let (message_label, message_len) =
                ctx.data.add_string(property_diagnostic_suffix(slot).as_bytes());
            let (prefix_label, prefix_len) = ctx.data.add_string(b"Cannot assign ");
            ctx.data.add_words(vec![
                DataWord::Symbol(message_label),
                DataWord::U64(message_len as u64),
                DataWord::Symbol(prefix_label),
                DataWord::U64(prefix_len as u64),
            ])
        } else {
            descriptor
        };
        emit_descriptor_address(ctx, descriptor_reg, &coerce_descriptor)?;
        abi::emit_call_label(ctx.emitter, &coerce_label);
    }
    emit_branch_if_coerce_verdict_is_accept(ctx, &accept_label);
    emit_release_untransferred_source_box(ctx, value, slot)?;
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&accept_label);
    Ok(Some(done_label))
}

/// Lowers `Op::ArgumentMixedToUnion`: binds a boxed value to a declared `bool` or scalar-union
/// parameter the way php's coercive mode does when the call runs.
///
/// The per-tag verdicts are the typed-property planner's (`plan_tag_actions`), unchanged, so a
/// parameter and a property of the same declared type accept, coerce and refuse the same values and
/// share the type's guard helper. Only the host differs: the refusal descriptor carries the
/// callee's message (`prefix + "<type> given" + tail`) instead of a property's, and the result is
/// always a fresh OWNED box. A value the declaration takes as it stands is retained and handed
/// back; a coerced one is the box the shared arms built. The operand is only read, so the
/// call-operand owner stays the one place the source box is released.
pub(in crate::codegen) fn lower_argument_mixed_to_union(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let input = expect_operand(inst, 0)?;
    let (prefix, tail, declaration) =
        super::super::super::enums::parse_argument_message(ctx, inst)?;
    let declared = inst.result_php_type.to_php();
    let slot = PropertySlot {
        class_name: String::new(),
        property: String::new(),
        php_type: declared.clone(),
        offset: 0,
        is_declared: true,
        is_packed: false,
        width: None,
        is_reference: false,
        abstract_setter_type_error_prefix: None,
        reference_declaration: None,
        boxed_declared: None,
    };
    let Some(actions) = plan_tag_actions(ctx, &slot)? else {
        return Err(CodegenIrError::unsupported(format!(
            "weak parameter binding for PHP type {:?}",
            declared
        )));
    };
    let coerces = actions.iter().any(produces_value);
    let (key, key_prefix) = if coerces {
        (coerce_helper_key(&declared, true), COERCE_PREFIX)
    } else {
        (helper_key(&declared, false), HELPER_PREFIX)
    };
    let label = ctx.keyed_global_label(&key, key_prefix);
    ctx.shared.request_property_guard_helper(&key, &label, &declared, false);

    // With the callee's thunk named, the shared helper only judges: a refusal comes back as
    // verdict 2 (the descriptor's flagged message length asks for it) and the thunk raises the
    // `TypeError` from the callee's own frame, as php does.
    let refusal_returns = coerces
        && super::super::super::enums::argument_binding_has_thunk(ctx, inst)
        && inst.operands.len() >= 1;
    let (message_label, message_len) = ctx.data.add_string(format!(" given{tail}").as_bytes());
    let (prefix_label, prefix_len) = ctx.data.add_string(prefix.as_bytes());
    let descriptor = ctx.data.add_words(vec![
        DataWord::Symbol(message_label),
        DataWord::U64(message_len as u64 | if refusal_returns { REFUSAL_RETURNS_FLAG } else { 0 }),
        DataWord::Symbol(prefix_label),
        DataWord::U64(prefix_len as u64),
    ]);
    // php binds the argument inside the callee: a deprecation an arm prints names the callee's
    // declaration line, so that site is published for the helper and the caller's put back after.
    let site_symbol = abi::php_site_symbol(&ctx.emitter.target);
    super::super::super::enums::emit_publish_declaration_site(
        ctx,
        &site_symbol,
        declaration.as_ref(),
    );
    load_value_to_first_int_arg(ctx, input)?;
    let descriptor_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_symbol_address(ctx.emitter, descriptor_reg, &descriptor);
    abi::emit_call_label(ctx.emitter, &label);

    let done_label = ctx.next_label("arg_union_done");
    if refusal_returns {
        let verdict = abi::symbol_scratch_reg(ctx.emitter);
        let judged = ctx.next_label("arg_union_judged");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {}, #{}", verdict, VERDICT_REFUSED)); // was the value refused?
                ctx.emitter.instruction(&format!("b.ne {}", judged));           // no: accept or coerce below
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {}, {}", verdict, VERDICT_REFUSED)); // was the value refused?
                ctx.emitter.instruction(&format!("jne {}", judged));            // no: accept or coerce below
            }
        }
        super::super::super::enums::emit_union_binding_refusal(
            ctx, inst, &prefix, &tail, declaration.as_ref(), &site_symbol,
        )?;
        ctx.emitter.label(&judged);
    }
    if coerces {
        let accept_label = ctx.next_label("arg_union_accept");
        emit_branch_if_coerce_verdict_is_accept(ctx, &accept_label);
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(&accept_label);
    }
    // The value is accepted as it stands: the result is one more owner of the source box.
    ctx.load_value_to_result(input)?;
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    ctx.emitter.label(&done_label);
    super::super::super::enums::emit_restore_declaration_site(
        ctx,
        &site_symbol,
        declaration.as_ref(),
    );
    store_if_result(ctx, inst)
}

/// Binds the boxed `Mixed` a `__get` returned in the integer result register to the declared type
/// of the unset property it stands in for, the way php does: the value is coerced like an
/// assignment would (`"7"`/`7` into `?string`, `"3"` into `?float`) or refused with
/// `Value of type X returned from C::__get() must be compatible with unset property C::$p of type
/// T`. It shares the type's guard helper with typed-property stores and parameter binding.
///
/// In: the owned box in the result register. Out: the result register holds an owned box (the
/// original when the declaration takes it as it stands, otherwise the one the arms built). A
/// declaration whose slot is not boxed (`int`, `string`...) only judges: the read's own cast
/// converts an accepted value afterwards.
pub(in crate::codegen::lower_inst) fn emit_lazy_get_result_binding(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    receiver_class: &str,
) -> Result<()> {
    let Some(actions) = plan_tag_actions(ctx, slot)? else { return Ok(()) };
    if actions.iter().all(|action| matches!(action, TagAction::Accept)) {
        return Ok(());
    }
    let boxed_slot = matches!(slot.php_type.codegen_repr(), PhpType::Mixed);
    let coerces = boxed_slot && actions.iter().any(produces_value);
    let (key, key_prefix) = if coerces {
        (coerce_helper_key(&slot.php_type, true), COERCE_PREFIX)
    } else {
        (helper_key(&slot.php_type, false), HELPER_PREFIX)
    };
    let label = ctx.keyed_global_label(&key, key_prefix);
    ctx.shared.request_property_guard_helper(&key, &label, &slot.php_type, false);
    let suffix = format!(
        " returned from {}::__get() must be compatible with unset property {}::${} of type {}",
        receiver_class,
        slot.class_name,
        slot.property,
        php_type_name(&slot.php_type)
    );
    let (message_label, message_len) = ctx.data.add_string(suffix.as_bytes());
    let (prefix_label, prefix_len) = ctx.data.add_string(b"Value of type ");
    let descriptor = ctx.data.add_words(vec![
        DataWord::Symbol(message_label),
        DataWord::U64(message_len as u64),
        DataWord::Symbol(prefix_label),
        DataWord::U64(prefix_len as u64),
    ]);
    let result = abi::int_result_reg(ctx.emitter);
    let first = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_push_reg(ctx.emitter, result);
    if first != result {
        ctx.emitter.instruction(&format!("mov {first}, {result}"));             // the helper reads the box from the first argument register
    }
    let descriptor_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_symbol_address(ctx.emitter, descriptor_reg, &descriptor);
    abi::emit_call_label(ctx.emitter, &label);
    let accept_label = ctx.next_label("lazy_get_accept");
    let done_label = ctx.next_label("lazy_get_bound");
    if coerces {
        emit_branch_if_coerce_verdict_is_accept(ctx, &accept_label);
        // The arms built a replacement box: it replaces the original, which is released.
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        abi::emit_pop_reg(ctx.emitter, result);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        abi::emit_jump(ctx.emitter, &done_label);
    }
    ctx.emitter.label(&accept_label);
    abi::emit_pop_reg(ctx.emitter, result);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Branches to `accept_label` when the coercion helper answered "accept as it stands".
///
/// The helper leaves its verdict in the symbol scratch register because the result registers hold
/// the replacement value, whose shape depends on the slot.
fn emit_branch_if_coerce_verdict_is_accept(ctx: &mut FunctionContext<'_>, accept_label: &str) {
    let verdict = abi::symbol_scratch_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {}, {}", verdict, accept_label)); // the helper judged the value acceptable as it stands
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {}, {}", verdict, verdict)); // set flags from the coercion verdict
            ctx.emitter.instruction(&format!("je {}", accept_label)); // the helper judged the value acceptable as it stands
        }
    }
}

/// Writes the body of every guard helper the function just emitted asked for.
///
/// Each body is bracketed with the keyed-helper markers: a codegen worker that reaches a type
/// first emits its own copy, and the merge keeps one and drops the rest because the entry symbol
/// and every label inside come from the key alone.
pub(in crate::codegen) fn emit_pending_property_guard_helpers(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
) -> Result<()> {
    crate::codegen::op_outline::emit_pending_op_routines(emitter, shared.op_outline_state());
    for pending in shared.take_pending_property_guards() {
        let slot = PropertySlot {
            class_name: String::new(),
            property: String::new(),
            php_type: pending.php_type.clone(),
            offset: 0,
            is_declared: true,
            is_packed: false,
            width: None,
            is_reference: false,
            abstract_setter_type_error_prefix: None,
            reference_declaration: None,
            boxed_declared: None,
        };
        emitter.comment(&format!(
            "{}{:012x}",
            HELPER_MARKER_OPEN,
            helper_marker_scope(&pending.key)
        ));
        let emitted = emit_shared_helper(
            module,
            emitter,
            data,
            shared,
            false,
            &pending.label,
            PhpType::Void,
            &format!("--- shared typed-property guard: {} ---", pending.label),
            |ctx| {
                if !pending.key.starts_with(COERCE_PREFIX) {
                    emit_helper_body(ctx, &slot, false, pending.strict, pending.key.contains(REFERENCE_STRICT_MARK))
                } else if pending.key.contains(":store:") {
                    emit_helper_body(ctx, &slot, true, false, false)
                } else {
                    emit_coerce_body(ctx, &slot)
                }
            },
        );
        emitter.comment(HELPER_MARKER_CLOSE);
        emitted?;
    }
    Ok(())
}

/// Emits the guard itself: dispatch on the runtime tag, accept, diagnose or refuse.
fn emit_helper_body(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    merged: bool,
    strict: bool,
    reference_strict: bool,
) -> Result<()> {
    let planned = if reference_strict {
        // A strict assignment through a reference judges every declaration shape (objects and
        // arrays included) from the weak plan, keeping exact members and int-to-float widening.
        plan_tag_actions(ctx, slot)?
            .map(|weak| super::reference_coercion::strict_actions(&slot.php_type, &weak))
    } else if strict {
        plan_strict_tag_actions(slot)
    } else {
        plan_tag_actions(ctx, slot)?
    };
    let Some(actions) = planned else {
        return Err(CodegenIrError::unsupported(format!(
            "typed property guard for PHP type {:?}",
            slot.php_type
        )));
    };
    let any_value = actions.iter().any(produces_value);
    let target = ctx.emitter.target;
    let nested = abi::nested_call_reg(ctx.emitter);
    let box_arg = abi::int_arg_reg_name(target, 0);
    let descriptor_arg = abi::int_arg_reg_name(target, 1);
    let accept_label = ctx.next_label("typed_prop_accept");
    let coerce_label = ctx.next_label("typed_prop_coerce");
    let finish_label = ctx.next_label("typed_prop_finish");
    let refuse_label = ctx.next_label("typed_prop_refuse");
    let unknown_label = ctx.next_label("typed_prop_reject");
    let arm_labels = RUNTIME_TAGS
        .iter()
        .map(|(tag, name)| ctx.next_label(&format!("typed_prop_{}_{}", tag, name)))
        .collect::<Vec<_>>();

    // The descriptor outlives every call below in the callee-saved nested-call register, and the
    // box in a frame slot, because the object arm needs it again after the bridge call.
    abi::emit_reg_move(ctx.emitter, nested, descriptor_arg);
    abi::emit_reserve_temporary_stack(ctx.emitter, HELPER_FRAME_BYTES);
    abi::emit_store_to_sp(ctx.emitter, box_arg, BOX_OFFSET);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let tag_reg = abi::int_result_reg(ctx.emitter);
    for ((tag, _), label) in RUNTIME_TAGS.iter().zip(arm_labels.iter()) {
        super::super::super::enums::emit_mixed_tag_branch(ctx, tag_reg, i64::from(*tag), label);
    }
    abi::emit_jump(ctx.emitter, &unknown_label);

    for (((tag, type_name), label), action) in
        RUNTIME_TAGS.iter().zip(arm_labels.iter()).zip(actions.iter())
    {
        ctx.emitter.label(label);
        match action {
            TagAction::Accept => abi::emit_jump(ctx.emitter, &accept_label),
            // An object is refused BY CLASS even when no class could have satisfied the
            // declared type: php-src always prints the runtime class here, so `int $n = new T()`
            // reports `T`, never the word `object`.
            TagAction::Reject if *tag == OBJECT_TAG => emit_refuse_object(ctx, &refuse_label),
            // php-src names a refused bool BY VALUE, `true` or `false`, never `bool`.
            TagAction::Reject if *tag == BOOL_TAG => emit_refuse_bool(ctx, &refuse_label),
            TagAction::Reject => emit_refuse_source(ctx, &refuse_label, type_name),
            TagAction::AcceptIntoInt => {
                let refused = ctx.next_label(&format!("typed_prop_refused_{}", type_name));
                emit_int_destination_diagnostics(ctx, *tag, &refused);
                abi::emit_jump(ctx.emitter, &accept_label);
                ctx.emitter.label(&refused);
                emit_refuse_source(ctx, &refuse_label, type_name);
            }
            TagAction::NumericString => {
                emit_numeric_string_check(ctx.emitter, &accept_label);
                emit_refuse_source(ctx, &refuse_label, type_name);
            }
            // The arm builds a value, which only the site can place; it runs the arm whole.
            TagAction::NumericStringIntOrFloat { .. }
            | TagAction::FalseOrScalar(_)
            | TagAction::CoerceScalar { .. } => {
                abi::emit_jump(ctx.emitter, &coerce_label)
            }
            TagAction::ObjectClasses(plan) => {
                emit_object_plan_check(ctx, plan, &accept_label, &coerce_label)?;
                emit_refuse_object(ctx, &refuse_label);
            }
        }
    }

    // An unbox result outside the known tag table is not a PHP value this property can hold.
    ctx.emitter.label(&unknown_label);
    emit_refuse_source(ctx, &refuse_label, "object");

    // Every refusal arrives here with the source's description in the string-result registers.
    emit_refusal_tail(ctx, &refuse_label, (any_value && merged).then_some(finish_label.as_str()));

    ctx.emitter.label(&accept_label);
    let result_reg = abi::int_result_reg(ctx.emitter);
    if any_value && merged {
        // The store variant answers for the whole assignment in the symbol scratch register (`0`
        // accept, `1` replacement value in the result registers), so a site makes one call.
        let verdict = abi::symbol_scratch_reg(ctx.emitter);
        let arms_accept_label = ctx.next_label("typed_prop_store_accept");
        let arms_done_label = ctx.next_label("typed_prop_store_done");
        abi::emit_load_int_immediate(ctx.emitter, verdict, 0);
        abi::emit_jump(ctx.emitter, &finish_label);
        ctx.emitter.label(&coerce_label);
        emit_coercion_arms(
            ctx,
            ArmHost::Helper { refuse_label: &refuse_label },
            slot,
            &actions,
            &arms_accept_label,
            &arms_done_label,
        )?;
        ctx.emitter.label(&arms_accept_label);
        abi::emit_load_int_immediate(ctx.emitter, verdict, 0);
        abi::emit_jump(ctx.emitter, &finish_label);
        ctx.emitter.label(&arms_done_label);
        abi::emit_load_int_immediate(ctx.emitter, verdict, 1);
    } else if any_value {
        abi::emit_load_int_immediate(ctx.emitter, result_reg, VERDICT_ACCEPT);
        abi::emit_jump(ctx.emitter, &finish_label);
        ctx.emitter.label(&coerce_label);
        abi::emit_load_int_immediate(ctx.emitter, result_reg, VERDICT_COERCE);
    }
    ctx.emitter.label(&finish_label);
    abi::emit_release_temporary_stack(ctx.emitter, HELPER_FRAME_BYTES);
    Ok(())
}

/// Emits the shared refusal: `refuse_label` receives the source's description in the string-result
/// registers and throws php's `TypeError`, composed from the descriptor held in the nested-call
/// register (`[message ptr, len, prefix ptr, len]`).
fn emit_refusal_tail(ctx: &mut FunctionContext<'_>, refuse_label: &str, returns_to: Option<&str>) {
    let nested = abi::nested_call_reg(ctx.emitter);
    ctx.emitter.label(refuse_label);
    // A parameter-binding site that raises from the callee's frame sets the flag in the
    // descriptor's message length: the helper then answers verdict 2 instead of throwing.
    let flagged_label = returns_to.map(|_| {
        let flagged = ctx.next_label("typed_prop_refusal_returns");
        let verdict = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_load_from_address(ctx.emitter, verdict, nested, 8);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("tbnz {}, #62, {}", verdict, flagged)); // the descriptor asks for a verdict, not a throw
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("bt {}, 62", verdict));        // the descriptor asks for a verdict, not a throw
                ctx.emitter.instruction(&format!("jc {}", flagged));
            }
        }
        flagged
    });
    let (text_ptr, text_len) = abi::string_result_regs(ctx.emitter);
    let (right_ptr, right_len) = runtime_class_messages::concat_right_operand_regs(ctx.emitter);
    ctx.emitter
        .instruction(&format!("mov {}, {}", right_ptr, text_ptr)); // move the source description into the concat right operand
    ctx.emitter
        .instruction(&format!("mov {}, {}", right_len, text_len)); // move its length into the concat right operand
    abi::emit_load_from_address(ctx.emitter, text_ptr, nested, 16); // the descriptor's message prefix pointer
    abi::emit_load_from_address(ctx.emitter, text_len, nested, 24); // and its length
    abi::emit_call_label(ctx.emitter, "__rt_concat"); // prefix + source description
    abi::emit_load_from_address(ctx.emitter, right_ptr, nested, 0);
    abi::emit_load_from_address(ctx.emitter, right_len, nested, 8);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    super::super::super::exceptions::emit_type_error_from_string_result(ctx);
    if let (Some(flagged), Some(finish)) = (flagged_label, returns_to) {
        ctx.emitter.label(&flagged);
        let verdict = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_load_int_immediate(ctx.emitter, verdict, VERDICT_REFUSED);
        abi::emit_jump(ctx.emitter, finish);
    }
}

/// The bit of a refusal descriptor's message length that asks the guard helper to answer
/// [`VERDICT_REFUSED`] instead of throwing.
const REFUSAL_RETURNS_FLAG: u64 = 1 << 62;
/// The merged guard helper's verdict for a refused value (0 accept, 1 replacement value).
const VERDICT_REFUSED: i64 = 2;

/// Emits the coercion helper of a declared type: builds the replacement value for the sources the
/// guard answered "coerce" for.
///
/// In: the boxed source in the first integer argument register and the refusal descriptor in the
/// second, exactly as for the guard. Out: the symbol scratch register holds `0` when the value is
/// acceptable as it stands, `1` when the result registers hold the replacement value in the slot's
/// own representation. The arms are the ones a store site used to carry, written once per type
/// instead of once per property; the site releases its source box after the helper returns.
pub(super) fn emit_coerce_body(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
) -> Result<()> {
    let Some(actions) = plan_tag_actions(ctx, slot)? else {
        return Err(CodegenIrError::unsupported(format!(
            "typed property coercion for PHP type {:?}",
            slot.php_type
        )));
    };
    let nested = abi::nested_call_reg(ctx.emitter);
    let box_arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let descriptor_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    let verdict = abi::symbol_scratch_reg(ctx.emitter);
    let accept_label = ctx.next_label("typed_prop_coerce_accept");
    let done_label = ctx.next_label("typed_prop_coerce_done");
    let finish_label = ctx.next_label("typed_prop_coerce_finish");
    let refuse_label = ctx.next_label("typed_prop_coerce_refuse");

    abi::emit_reg_move(ctx.emitter, nested, descriptor_arg);
    abi::emit_reserve_temporary_stack(ctx.emitter, HELPER_FRAME_BYTES);
    abi::emit_store_to_sp(ctx.emitter, box_arg, BOX_OFFSET);
    emit_coercion_arms(
        ctx,
        ArmHost::Helper { refuse_label: &refuse_label },
        slot,
        &actions,
        &accept_label,
        &done_label,
    )?;
    emit_refusal_tail(ctx, &refuse_label, None);
    ctx.emitter.label(&accept_label);
    abi::emit_load_int_immediate(ctx.emitter, verdict, 0);
    abi::emit_jump(ctx.emitter, &finish_label);
    ctx.emitter.label(&done_label);
    abi::emit_load_int_immediate(ctx.emitter, verdict, 1);
    ctx.emitter.label(&finish_label);
    abi::emit_release_temporary_stack(ctx.emitter, HELPER_FRAME_BYTES);
    Ok(())
}

/// Describes a refused source by its static type name and goes to the shared refusal.
pub(super) fn emit_refuse_source(ctx: &mut FunctionContext<'_>, refuse_label: &str, source: &str) {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    let (label, len) = ctx.data.add_string(source.as_bytes());
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
    abi::emit_jump(ctx.emitter, refuse_label);
}

/// Describes a refused bool BY VALUE, the way php-src prints it.
///
/// The value is still in the unbox payload register at the arm's entry, so a single branch on it
/// picks the spelling.
fn emit_refuse_bool(ctx: &mut FunctionContext<'_>, refuse_label: &str) {
    let true_label = ctx.next_label("typed_prop_bool_true");
    let payload_reg = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, result_reg, payload_reg); // read the unboxed bool payload here
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &true_label);
    emit_refuse_source(ctx, refuse_label, "false");
    ctx.emitter.label(&true_label);
    emit_refuse_source(ctx, refuse_label, "true");
}

/// Describes a refused object by the class it actually holds, which only run time knows.
///
/// The name is BORROWED from the dense class-name table; the shared refusal persists the composed
/// message before the throwable takes it, because `__rt_concat` leaves its result in scratch
/// storage.
fn emit_refuse_object(ctx: &mut FunctionContext<'_>, refuse_label: &str) {
    let payload_reg = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, result_reg, payload_reg); // the class-name lookup reads the object through the result register
    runtime_class_messages::emit_runtime_class_name_to_string_result(ctx, result_reg, "object");
    abi::emit_jump(ctx.emitter, refuse_label);
}

/// Emits the accepted-class comparisons for the object arm, inside the helper.
///
/// Control reaches `accept_label` for an accepted class and `coerce_label` for a class whose
/// `__toString` a string-accepting slot can call; falling out of the sequence means the object is
/// refused. The `__toString` call itself belongs to the site.
fn emit_object_plan_check(
    ctx: &mut FunctionContext<'_>,
    plan: &ObjectPlan,
    accept_label: &str,
    coerce_label: &str,
) -> Result<()> {
    if plan.any_class {
        abi::emit_jump(ctx.emitter, accept_label);
        return Ok(());
    }
    // An object the interpreter built -- of a class only the runtime autoloader supplied, like
    // Laravel's `CompiledRoute` that Symfony's `Route::compile()` stores in `?CompiledRoute
    // $compiled` -- is answered by the bridge; the class ids below see only compiled hierarchies.
    if ctx.module.required_runtime_features.eval_bridge && !plan.class_names.is_empty() {
        let result_reg = abi::int_result_reg(ctx.emitter);
        for class_name in &plan.class_names {
            let native_fallback = ctx.next_label("typed_prop_eval_miss");
            abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, BOX_OFFSET);
            super::super::super::builtins::emit_eval_object_is_a_named_fallback_from_result(
                ctx,
                class_name.trim_start_matches('\\'),
                accept_label,
                &native_fallback,
                &native_fallback,
            )?;
            ctx.emitter.label(&native_fallback);
        }
        // The bridge call clobbered the unboxed payload the class-id comparisons read.
        let box_arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
        abi::emit_load_temporary_stack_slot(ctx.emitter, box_arg, BOX_OFFSET);
        // `__rt_mixed_unbox` reads the boxed cell from the integer RESULT register.
        abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), box_arg);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    }
    emit_accept_object_classes(ctx.emitter, &plan.accepted, accept_label);
    emit_accept_object_classes(ctx.emitter, &plan.stringable, coerce_label);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One helper per declared type: two properties of the same type share a key, and the key
    /// separates every type, and strictness, the guard decides differently.
    #[test]
    fn the_helper_key_is_the_declared_type_alone() {
        assert_eq!(helper_key(&PhpType::Int, false), helper_key(&PhpType::Int, false));
        assert_ne!(helper_key(&PhpType::Int, false), helper_key(&PhpType::Float, false));
        assert_ne!(helper_key(&PhpType::Int, false), helper_key(&PhpType::Int, true));
        assert_ne!(
            helper_key(&PhpType::Object("A".to_string()), false),
            helper_key(&PhpType::Object("B".to_string()), false)
        );
        assert_ne!(
            helper_key(&PhpType::Union(vec![PhpType::Int, PhpType::Str]), false),
            helper_key(&PhpType::Union(vec![PhpType::Int, PhpType::Void]), false)
        );
    }
}
