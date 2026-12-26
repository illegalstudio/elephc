//! Purpose:
//! Lowers `isset($r[$k])` and `empty($r[$k])` for receivers whose value alone tells whether
//! php asks a user `ArrayAccess` object or reads an array, string or null.
//!
//! Called from:
//! - Lazy isset and empty lowering, before the plain silent element read.
//! - `native_xml_empty`, once its receiver guard has ruled out a SimpleXML object.
//!
//! Key details:
//! - Receiver and key are evaluated once and held, unwind-visible, until the decision is made:
//!   `offsetExists` may replace the variable that named the receiver.
//! - php compiles a plain variable receiver as an operand, so its key is evaluated first.
//! - ResourceBundle, ArrayObject and ArrayIterator answer `isset()` in their own handlers.

use super::array_access::{lower_array_access_with_missing_warning, ARRAY_ACCESS_INTERFACE};
use super::native_xml_empty::{capture, capture_as, is_isset, retire, Capture};
use super::*;

/// The internal classes whose `has_dimension` handler reads their storage for `isset()` instead
/// of answering what `offsetExists()` does: a stored null is not set.
const STORAGE_CLASSES: [&str; 2] = ["ArrayObject", "ArrayIterator"];

/// Returns whether only the runtime value of this receiver expression selects the protocol.
/// `$GLOBALS['name']` addresses program storage by name, never a container value.
pub(super) fn selects_receiver_at_runtime(ctx: &LoweringContext<'_, '_>, array: &Expr) -> bool {
    if matches!(&array.kind, ExprKind::Variable(name) if name == "GLOBALS") { return false; }
    let ty = array_cast_source::array_cast_source_type_for_ir(ctx, array);
    type_probes_offset_exists_at_runtime(ctx, &ty)
}

/// Lowers `construct(arg)` when only the runtime value of the receiver selects the protocol.
/// Returns `None` for every receiver whose static type already decides it.
pub(super) fn lower(
    ctx: &mut LoweringContext<'_, '_>, construct: &str, arg: &Expr, expr: &Expr,
) -> Option<LoweredValue> {
    let ExprKind::ArrayAccess { array, index } = &arg.kind else { return None; };
    if !selects_receiver_at_runtime(ctx, array) { return None; }
    let early_key = matches!(array.kind, ExprKind::Variable(_)).then(|| capture_key(ctx, index));
    let receiver = lower_receiver_silently(ctx, array);
    Some(lower_with_key(ctx, construct, receiver, early_key, index, arg, expr))
}

/// Applies the construct to an already evaluated receiver; the key is evaluated after it.
pub(super) fn lower_from_receiver(
    ctx: &mut LoweringContext<'_, '_>, construct: &str, receiver: LoweredValue,
    index: &Expr, arg: &Expr, expr: &Expr,
) -> LoweredValue {
    lower_with_key(ctx, construct, receiver, None, index, arg, expr)
}

/// Evaluates the container the way php's `BP_VAR_IS` fetch does: a typed property that is still
/// uninitialized, and every miss along the chain, silently reads as null.
pub(super) fn lower_receiver_silently(ctx: &mut LoweringContext<'_, '_>, array: &Expr) -> LoweredValue {
    let can_be_uninitialized = match &array.kind {
        ExprKind::PropertyAccess { object, property } => {
            property_expr_can_be_uninitialized(ctx, object, property)
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            static_property_can_be_uninitialized(ctx, receiver, property)
        }
        _ => false,
    };
    ctx.begin_quiet_undefined_reads(array);
    let value = if can_be_uninitialized {
        lower_null_coalesce_value(ctx, array)
    } else {
        match nullsafe_chain::lower_with_missing_warning(ctx, array, false) {
            Some(value) => value,
            None => lower_subscript_receiver_silently(ctx, array),
        }
    };
    ctx.end_quiet_undefined_reads();
    value
}

/// Holds the operands for the whole decision and releases them once it is made.
fn lower_with_key(
    ctx: &mut LoweringContext<'_, '_>, construct: &str, receiver: LoweredValue,
    early_key: Option<(Expr, Option<Capture>)>, index: &Expr, arg: &Expr, expr: &Expr,
) -> LoweredValue {
    // Owner records nest, so the operand captured last is retired first.
    let key_first = early_key.is_some();
    let receiver = capture(ctx, receiver, arg.span);
    let (key, key_owner) = early_key.unwrap_or_else(|| capture_key(ctx, index));
    let result = dispatch(ctx, construct, &receiver, &key, arg, expr);
    if key_first {
        retire(ctx, receiver, arg.span);
        if let Some(owner) = key_owner { retire(ctx, owner, arg.span); }
    } else {
        if let Some(owner) = key_owner { retire(ctx, owner, arg.span); }
        retire(ctx, receiver, arg.span);
    }
    result
}

/// Evaluates the key once. A literal is its own stable name; anything else is captured, so an
/// undefined key variable warns once although several protocols name it.
fn capture_key(ctx: &mut LoweringContext<'_, '_>, index: &Expr) -> (Expr, Option<Capture>) {
    if matches!(index.kind, ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_) | ExprKind::BoolLiteral(_) | ExprKind::Null)
    {
        return (index.clone(), None);
    }
    let value = lower_expr(ctx, index);
    let captured = capture(ctx, value, index.span);
    (Expr::new(ExprKind::Variable(captured.name.clone()), index.span), Some(captured))
}

/// Branches on the held receiver: `ArrayAccess` calls for an object php would ask, the plain
/// silent read for everything else.
fn dispatch(
    ctx: &mut LoweringContext<'_, '_>, construct: &str, receiver: &Capture, key: &Expr,
    arg: &Expr, expr: &Expr,
) -> LoweredValue {
    let span = arg.span;
    let object = Expr::new(ExprKind::Variable(receiver.name.clone()), span);
    let ty = ctx.local_type(&receiver.name);
    if !type_probes_offset_exists_at_runtime(ctx, &ty) {
        // Lowering the receiver settled its type after all.
        return lower_decided(ctx, construct, &object, key, arg, expr);
    }
    let condition = asks_offset_exists(ctx, &object, is_isset(construct), span);
    let condition = lower_expr(ctx, &condition);
    let asked = ctx.builder.create_named_block("dimension.construct.object", vec![]);
    let plain = ctx.builder.create_named_block("dimension.construct.plain", vec![]);
    let merge = ctx.builder.create_named_block("dimension.construct.merge", vec![]);
    let temp = ctx.declare_hidden_temp(PhpType::Bool);
    let initial = ctx.initialized_slots_snapshot();
    ctx.builder.terminate(Terminator::CondBr { cond: condition.value,
        then_target: asked, then_args: vec![], else_target: plain, else_args: vec![] });

    ctx.builder.position_at_end(asked);
    let value = lower_expr(ctx, &object);
    let narrowed = capture_as(ctx, value, PhpType::Object(ARRAY_ACCESS_INTERFACE.to_string()), span);
    let narrowed_object = Expr::new(ExprKind::Variable(narrowed.name.clone()), span);
    let value = if is_isset(construct) {
        let exists = lazy_isset::synthetic_method_call(&narrowed_object, "offsetExists", key, span);
        let exists = lower_expr(ctx, &exists);
        ctx.truthy_consuming(exists, Some(span))
    } else {
        lazy_isset::lower_array_access_object_empty(
            ctx, &narrowed_object, false, key, construct, expr, arg)
    };
    store_value_into_temp(ctx, &temp, PhpType::Bool, value, span);
    retire(ctx, narrowed, span);
    branch_to(ctx, merge);
    let asked_slots = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(plain);
    ctx.restore_initialized_slots(initial.clone());
    let value = lower_plain(ctx, construct, &object, key, arg, expr);
    store_value_into_temp(ctx, &temp, PhpType::Bool, value, span);
    branch_to(ctx, merge);
    let plain_slots = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(&initial,
        asked_slots, true, plain_slots, true));
    take_owned_temp(ctx, &temp, span)
}

/// Applies the statically selected protocol to operands that are already held.
fn lower_decided(
    ctx: &mut LoweringContext<'_, '_>, construct: &str, object: &Expr, key: &Expr,
    arg: &Expr, expr: &Expr,
) -> LoweredValue {
    let access = Expr::new(ExprKind::ArrayAccess {
        array: Box::new(object.clone()), index: Box::new(key.clone()),
    }, arg.span);
    let decided = if is_isset(construct) {
        lower_lazy_isset_operand(ctx, &access)
    } else {
        lazy_isset::lower_lazy_empty_without_native(ctx, construct, &[access], expr)
    };
    decided.unwrap_or_else(|| lower_plain(ctx, construct, object, key, arg, expr))
}

/// Tests the element a silent read of the held receiver answers.
fn lower_plain(
    ctx: &mut LoweringContext<'_, '_>, construct: &str, object: &Expr, key: &Expr,
    arg: &Expr, expr: &Expr,
) -> LoweredValue {
    let value = lower_array_access_with_missing_warning(ctx, object, key, arg, false);
    if is_isset(construct) {
        lazy_isset::probe_value_is_set(ctx, value, arg)
    } else {
        lazy_isset::lower_empty_of_probed_value(ctx, value, construct, expr)
    }
}

/// Builds the test for "php asks this value's `offsetExists`".
///
/// For `isset()`, an `ArrayObject` or `ArrayIterator` is asked only when its class overrides
/// `offsetExists`; otherwise the element read answers, which sees a stored null as not set.
/// `empty()` needs no such split, because it tests the value in either case.
fn asks_offset_exists(ctx: &LoweringContext<'_, '_>, object: &Expr, isset: bool, span: Span) -> Expr {
    let condition = array_access::asks_offset_exists_condition(ctx, object, span);
    if !isset { return condition; }
    let storage = STORAGE_CLASSES.iter().filter(|class| ctx.classes.contains_key(**class))
        .map(|class| array_access::instance_of(object, class, span))
        .reduce(|left, right| combine(left, BinOp::Or, right, span));
    let Some(storage) = storage else { return condition; };
    let inherits = Expr::new(ExprKind::Not(Box::new(storage)), span);
    let answers_itself = storage_classes_overriding_offset_exists(ctx).iter()
        .map(|class| array_access::instance_of(object, class, span))
        .fold(inherits, |left, right| combine(left, BinOp::Or, right, span));
    combine(condition, BinOp::And, answers_itself, span)
}

/// Joins two side-effect-free conditions.
fn combine(left: Expr, op: BinOp, right: Expr, span: Span) -> Expr {
    Expr::new(ExprKind::BinaryOp { left: Box::new(left), op, right: Box::new(right) }, span)
}

/// Lists, in a stable order, the user classes below a storage class that declare their own
/// `offsetExists`; their subclasses match through `instanceof`.
fn storage_classes_overriding_offset_exists(ctx: &LoweringContext<'_, '_>) -> Vec<String> {
    let key = php_symbol_key("offsetExists");
    let mut names: Vec<String> = ctx.classes.iter()
        .filter(|(name, info)| !info.is_internal
            && info.method_declaring_classes.get(&key).is_some_and(|owner| same_php_class_name(owner, name))
            && STORAGE_CLASSES.iter().any(|storage| class_extends_class(ctx, name, storage)))
        .map(|(name, _)| name.clone())
        .collect();
    names.sort();
    names
}
