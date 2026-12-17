//! Purpose:
//! Preserves PHP property getters when native XML dispatch leaves a boxed ordinary object.
//!
//! Called from:
//! - Named property reads before the physical-slot fallback.
//!
//! Key details:
//! - Runtime class guards select ordinary EIR method calls with their normal hidden metadata.
//! - The shared receiver root survives every getter and is retired after the result is secured.

use super::*;

/// Returns a getter dispatch only when boxed storage has lost its concrete PHP class.
pub(super) fn lower(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, op: Op, expr: &Expr,
) -> Option<LoweredValue> {
    if !matches!(ctx.builder.value_php_type(object.value).codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        || singular_object_class(&ctx.builder.value_php_type(object.value)).is_some()
        || ctx.in_own_property_accessor(property) { return None; }
    let method = property_hook_get_method(property);
    let key = php_symbol_key(&method);
    let mut classes = ctx.classes.iter().filter_map(|(name, info)| {
        (info.methods.contains_key(&key) && property_is_accessible_for_ir(ctx, name, info, property))
            .then(|| name.clone())
    }).collect::<Vec<_>>();
    classes.sort_by_key(|name| std::cmp::Reverse(ctx.classes[name].class_id));
    if classes.is_empty() { return None; }
    crate::mem_stats::site("property.getter", &ctx.owner_name(), expr.span.line, ctx.is_speculating());
    let staging = prepublish_call_result(ctx, &PhpType::Mixed, expr.span);
    let (receiver, owner) = root_owned_call_operand(ctx, object, expr.span);
    let result = if ctx.program_loads_code_at_run_time() {
        dispatch(ctx, receiver, property, &method, &classes, op, expr)
    } else {
        dispatch_by_id(ctx, receiver, property, &method, &classes, op, expr)
    };
    stage_call_result(ctx, staging.as_ref(), result, expr.span);
    if let Some(owner) = owner { retire_owned_call_operand(ctx, owner, expr.span); }
    Some(take_prepublished_call_result(ctx, staging, result, expr.span))
}

/// Calls the getter for every class in `classes` (and its subclasses) with ONE switch on the
/// receiver's class id, or reaches the physical-slot path.
///
/// Every arm of the name ladder below runs the same by-name method call, so the guards only decide
/// whether the receiver's class is in the set: a single switch case per class id replaces three
/// blocks and a class comparison per class. Used when the program loads no code at run time, which
/// is when every class id is known.
fn dispatch_by_id(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, method: &str,
    classes: &[String], op: Op, expr: &Expr,
) -> LoweredValue {
    // `instanceof` of a listed class also holds for its subclasses, which inherit the getter.
    let key = php_symbol_key(method);
    let mut ids: Vec<i64> = crate::ir_lower::class_scans::classes_with_method(ctx, &key).iter()
        .filter(|name| classes.iter().any(|listed|
            super::super::call_arg_coercion::nominal_class_implements_or_extends(ctx, name, listed)))
        .map(|name| ctx.classes[name].class_id as i64).collect();
    ids.sort_unstable();
    ids.dedup();
    let yes = ctx.builder.create_named_block("property.getter", vec![]);
    let no = ctx.builder.create_named_block("property.getter.next", vec![]);
    let done = ctx.builder.create_named_block("property.getter.done", vec![]);
    let temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let initial = ctx.initialized_slots_snapshot();
    let probe = ctx.builder.create_named_block("property.getter.probe", vec![]);
    let is_object = ctx.emit_value(Op::TypePredicate, vec![object.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object)), PhpType::Bool,
        Op::TypePredicate.default_effects(), Some(expr.span));
    ctx.builder.terminate(Terminator::CondBr { cond: is_object.value,
        then_target: probe, then_args: vec![], else_target: no, else_args: vec![] });
    ctx.builder.position_at_end(probe);
    let generic = PhpType::Object(String::new());
    let unboxed = if matches!(ctx.builder.value_php_type(object.value).codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)) {
        ctx.emit_value(Op::MixedUnbox, vec![object.value], None, generic.clone(),
            Op::mixed_unbox_effects(&generic), Some(expr.span))
    } else {
        ctx.emit_value(Op::Borrow, vec![object.value], None, generic, Op::Borrow.default_effects(), Some(expr.span))
    };
    ctx.builder.set_value_ownership(unboxed.value, Ownership::Borrowed);
    let class_id = ctx.emit_value(Op::ObjectClassId, vec![unboxed.value], None, PhpType::Int,
        Op::ObjectClassId.default_effects(), Some(expr.span));
    let cases = ids.into_iter().map(|value| crate::ir::SwitchCase { value, target: yes, args: vec![] }).collect();
    ctx.builder.terminate(Terminator::Switch { scrutinee: class_id.value, cases, default: no, default_args: vec![] });
    ctx.builder.position_at_end(yes);
    let receiver = borrow_receiver(ctx, object, expr.span);
    let value = lower_method_call_with_receiver(ctx, receiver, method, &[], Op::MethodCall, expr);
    store_value_into_temp(ctx, &temp, PhpType::Mixed, value, expr.span);
    branch_to(ctx, done);
    let yes_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(no);
    ctx.restore_initialized_slots(initial.clone());
    let receiver = borrow_receiver(ctx, object, expr.span);
    let value = lower_property_get_without_runtime_hooks(ctx, receiver, property, op, expr);
    store_value_into_temp(ctx, &temp, PhpType::Mixed, value, expr.span);
    branch_to(ctx, done);
    let no_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(done);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(&initial, yes_slots, true, no_slots, true));
    take_owned_temp(ctx, &temp, expr.span)
}

/// Calls the selected getter or reaches the physical-slot path after all class guards fail.
fn dispatch(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, method: &str,
    classes: &[String], op: Op, expr: &Expr,
) -> LoweredValue {
    let Some((class, rest)) = classes.split_first() else {
        return lower_property_get_without_runtime_hooks(ctx, object, property, op, expr);
    };
    let data = ctx.intern_class_name(class);
    let condition = ctx.emit_value(Op::InstanceOf, vec![object.value], Some(Immediate::Data(data)),
        PhpType::Bool, Op::InstanceOf.default_effects(), Some(expr.span));
    let yes = ctx.builder.create_named_block("property.getter", vec![]);
    let no = ctx.builder.create_named_block("property.getter.next", vec![]);
    let done = ctx.builder.create_named_block("property.getter.done", vec![]);
    let temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let initial = ctx.initialized_slots_snapshot();
    ctx.builder.terminate(Terminator::CondBr { cond: condition.value,
        then_target: yes, then_args: vec![], else_target: no, else_args: vec![] });
    ctx.builder.position_at_end(yes);
    let receiver = borrow_receiver(ctx, object, expr.span);
    // The successful guard proves this class view. Keep the common boxed owner alive,
    // and give the call its ordinary owned object lease instead of redispatching Mixed.
    let receiver = coerce_value_for_temp(ctx, receiver, &PhpType::Object(class.clone()), expr.span);
    let value = lower_method_call_with_receiver(ctx, receiver, method, &[], Op::MethodCall, expr);
    store_value_into_temp(ctx, &temp, PhpType::Mixed, value, expr.span);
    branch_to(ctx, done);
    let yes_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(no);
    ctx.restore_initialized_slots(initial.clone());
    let receiver = borrow_receiver(ctx, object, expr.span);
    let value = dispatch(ctx, receiver, property, method, rest, op, expr);
    store_value_into_temp(ctx, &temp, PhpType::Mixed, value, expr.span);
    branch_to(ctx, done);
    let no_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(done);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(&initial, yes_slots, true, no_slots, true));
    take_owned_temp(ctx, &temp, expr.span)
}

/// Lends the common owner to a mutually exclusive getter or physical read.
fn borrow_receiver(ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, span: Span) -> LoweredValue {
    let ty = ctx.builder.value_php_type(object.value);
    if !Ownership::php_type_needs_lifetime_tracking(&ty) { return object; }
    let value = ctx.emit_value(Op::Borrow, vec![object.value], None, ty, Op::Borrow.default_effects(), Some(span));
    ctx.builder.set_value_ownership(value.value, Ownership::Borrowed);
    value
}

/// Resolves a captured runtime name through the same hook path as a literal property read.
pub(super) fn lower_dynamic(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, name: LoweredValue, expr: &Expr,
) -> Option<LoweredValue> {
    let mut properties = std::collections::BTreeSet::new();
    let object_type = ctx.builder.value_php_type(object.value);
    if singular_object_class(&object_type).is_some_and(|(_, nullable)| nullable) { return None; }
    let known_class = singular_object_class(&object_type).map(|(class, _)| class);
    for (class, info) in ctx.classes {
        if known_class.is_some_and(|known| known != class) { continue; }
        for property in info.property_hooks.keys() {
            if !ctx.in_own_property_accessor(property)
                && known_class.is_none_or(|known|
                    property_is_accessible_for_ir(ctx, known, info, property))
                && info.methods.contains_key(&php_symbol_key(&property_hook_get_method(property))) {
                properties.insert(property.clone());
            }
        }
    }
    if properties.is_empty() { return None; }
    let staging = prepublish_call_result(ctx, &PhpType::Mixed, expr.span);
    let (object, object_owner) = root_owned_call_operand(ctx, object, expr.span);
    let (name, name_owner) = root_owned_call_operand(ctx, name, expr.span);
    let temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let done = ctx.builder.create_named_block("property.dynamic.getter.done", vec![]);
    let mut merged: Option<HashSet<LocalSlotId>> = None;
    for property in properties {
        let data = ctx.intern_string(&property);
        let expected = ctx.emit_value(Op::ConstStr, vec![], Some(Immediate::Data(data)), PhpType::Str,
            Op::ConstStr.default_effects(), Some(expr.span));
        let condition = ctx.emit_value(Op::StrictEq, vec![name.value, expected.value], None,
            PhpType::Bool, Op::StrictEq.default_effects(), Some(expr.span));
        let yes = ctx.builder.create_named_block("property.dynamic.getter", vec![]);
        let next = ctx.builder.create_named_block("property.dynamic.getter.next", vec![]);
        let initial = ctx.initialized_slots_snapshot();
        ctx.builder.terminate(Terminator::CondBr { cond: condition.value,
            then_target: yes, then_args: vec![], else_target: next, else_args: vec![] });
        ctx.builder.position_at_end(yes);
        let receiver = borrow_receiver(ctx, object, expr.span);
        let value = lower_property_get_without_native_dispatch(ctx, receiver, &property, Op::PropGet, expr);
        store_value_into_temp(ctx, &temp, PhpType::Mixed, value, expr.span);
        let state = ctx.initialized_slots_snapshot();
        merged = Some(match merged.take() { Some(previous) => previous.intersection(&state).copied().collect(),
            None => state });
        branch_to(ctx, done);
        ctx.builder.position_at_end(next);
        ctx.restore_initialized_slots(initial);
    }
    let receiver = borrow_receiver(ctx, object, expr.span);
    let name = borrow_receiver(ctx, name, expr.span);
    let value = lower_dynamic_property_fetch_without_runtime_hooks(
        ctx, receiver, name, PhpType::Mixed, PropertyFetchMode::Read, expr,
    );
    store_value_into_temp(ctx, &temp, PhpType::Mixed, value, expr.span);
    let fallback = ctx.initialized_slots_snapshot();
    branch_to(ctx, done);
    ctx.builder.position_at_end(done);
    ctx.restore_initialized_slots(merged.expect("a getter name was selected")
        .intersection(&fallback).copied().collect());
    let result = take_owned_temp(ctx, &temp, expr.span);
    stage_call_result(ctx, staging.as_ref(), result, expr.span);
    if let Some(owner) = name_owner { retire_owned_call_operand(ctx, owner, expr.span); }
    if let Some(owner) = object_owner { retire_owned_call_operand(ctx, owner, expr.span); }
    Some(take_prepublished_call_result(ctx, staging, result, expr.span))
}
