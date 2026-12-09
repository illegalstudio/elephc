//! Purpose:
//! Keeps ordinary property incdec arithmetic out of PHP capture locals during EIR lowering.
//!
//! Called from:
//! - Assignment-expression lowering after native XML updates have declined.
//!
//! Key details:
//! - Preserves the parser's single old-value read, overflow checks, and stored prefix result.
//! - Only scalar old operands qualify, after their actual storage has been lowered.
//! - Native updates and non-canonical assignments stay on their original paths.

use super::*;
use super::array_cast_source::array_cast_source_type_for_ir;

/// Finds canonical arithmetic whose old capture can prove that no overloaded owner is involved.
pub(super) fn captured_arithmetic<'a>(
    target: &Expr, value: &'a Expr, result: Option<&Expr>, prelude: &'a [Stmt],
    conditional: Option<&str>,
) -> Option<(&'a Expr, &'a str)> {
    if conditional.is_some() || !matches!(target.kind,
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. }) { return None; }
    let ExprKind::Variable(name) = &value.kind else { return None; };
    if !crate::names::is_generated_local_name(name) || !name.contains("__elephc_incdec_new_") {
        return None;
    }
    let Some((last, earlier)) = prelude.split_last() else { return None; };
    let StmtKind::Assign { name: captured, value: operation } = &last.kind else { return None; };
    if captured != name { return None; }
    let ExprKind::BinaryOp { left, op: BinOp::Add | BinOp::Sub, right } = &operation.kind else { return None; };
    if !matches!(right.kind, ExprKind::IntLiteral(1)) { return None; }
    let ExprKind::Variable(old) = &left.kind else { return None; };
    if !crate::names::is_generated_local_name(old) || !old.contains("__elephc_incdec_old_") {
        return None;
    }
    if !matches!(earlier.last().map(|stmt| &stmt.kind),
        Some(StmtKind::Assign { name, value }) if name == old && value == target) { return None; }
    // Constant folding removes a prefix readback equal to the target.
    if !result.is_none_or(|result| result == target
        || matches!(&result.kind, ExprKind::Variable(name) if name == old)) { return None; }
    Some((operation, old))
}

/// The step of a captured `new = old ± 1`, spelled as a call: `__elephc_incdec_step(old, ±1)`.
///
/// A string, a null or a boxed capture steps by php's incdec kernel (`"Az"++` is `"Ba"`, `null--`
/// stays null). The call is the write's value, so the kernel result feeds the property store
/// directly, as the int and float `old ± 1` does, with no `new` capture local. The old value is
/// read from its capture, which a postfix result still reads, so the step works on a copy.
pub(super) fn captured_step_call(operation: &Expr, old: &str, target: &Expr) -> Option<Expr> {
    let ExprKind::BinaryOp { op, .. } = &operation.kind else { return None; };
    let span = operation.span;
    let delta = Expr::new(ExprKind::IntLiteral(if matches!(op, BinOp::Add) { 1 } else { -1 }), span);
    Some(Expr::new(ExprKind::FunctionCall {
        name: crate::names::Name::from_parts(crate::names::NameKind::FullyQualified, vec![STEP_CALL.to_string()]),
        args: vec![Expr::new(ExprKind::Variable(old.to_string()), span), delta, target.clone()],
    }, span))
}

/// Steps a captured old value into the `new` capture, for the shapes whose write cannot take the
/// step as its value (a prefix over a target whose result is not re-read from ordinary storage:
/// the generic path would evaluate a value with a diagnostic twice).
pub(super) fn lower_kernel_step(
    ctx: &mut LoweringContext<'_, '_>, operation: &Expr, old: &str, new: &str, expr: &Expr,
) -> bool {
    let ExprKind::BinaryOp { op, .. } = &operation.kind else { return false; };
    if !kernel_step_applies(ctx, old) { return false; }
    let loaded = ctx.load_local(old, Some(expr.span));
    let stepped = step_value(ctx, loaded, matches!(op, BinOp::Add), true, expr);
    store_value_into_temp(ctx, new, PhpType::Mixed, stepped, expr.span);
    crate::ir_lower::scoped_writes::register_store(ctx, new, expr.span);
    true
}

/// Whether the capture can hold a value only the incdec kernel steps exactly.
pub(super) fn kernel_step_applies(ctx: &LoweringContext<'_, '_>, old: &str) -> bool {
    ctx.has_local_slot(old) && matches!(ctx.local_type(old).codegen_repr(),
        PhpType::Mixed | PhpType::Str | PhpType::Void | PhpType::TaggedScalar
            | PhpType::Bool | PhpType::False)
}

/// The synthetic call a marked property `++`/`--` statement writes: `__elephc_incdec_step(read, ±1)`.
pub(crate) const STEP_CALL: &str = "__elephc_incdec_step";

/// Rewrites the value of a marked `p = p ± 1` statement to `__elephc_incdec_step(p, ±1)`.
pub(crate) fn marked_step_value(value: &Expr) -> Option<Expr> {
    let increment = crate::parser::ast::incdec_step_direction(value)?;
    let ExprKind::BinaryOp { left, .. } = &value.kind else { return None; };
    let delta = Expr::new(ExprKind::IntLiteral(if increment { 1 } else { -1 }), value.span);
    Some(Expr::new(ExprKind::FunctionCall {
        name: crate::names::Name::from_parts(crate::names::NameKind::FullyQualified, vec![STEP_CALL.to_string()]),
        args: vec![left.as_ref().clone(), delta],
    }, value.span))
}

/// Lowers `__elephc_incdec_step(read, ±1)`: the property is read once and stepped like php.
pub(super) fn lower_step_call(ctx: &mut LoweringContext<'_, '_>, args: &[Expr], expr: &Expr) -> LoweredValue {
    let old = lower_expr(ctx, &args[0]);
    if ctx.builder.insertion_block_is_terminated() { return old; }
    let increment = matches!(args[1].kind, ExprKind::IntLiteral(1));
    // A discarded statement keeps no copy of the old value, so a sole-owner int cell steps in
    // place; a read of a capture local is still needed by a postfix result, so it steps a copy.
    let keep_old = matches!(args[0].kind, ExprKind::Variable(_));
    let ty = ctx.builder.value_php_type(old.value).codegen_repr();
    let element = matches!(args.get(2).map(|target| &target.kind), Some(ExprKind::ArrayAccess { .. }));
    let guard = (matches!(ty, PhpType::Int | PhpType::TaggedScalar) || (element && ty == PhpType::Mixed))
        .then(|| integer_overflow_message(ctx, args.get(2).unwrap_or(&args[0]), increment))
        .flatten();
    // An element of a natively typed integer array holds raw integer words: its read narrows to
    // an int (a missing entry is 0) and the step stays raw behind the bound test, with no boxed
    // intermediate to retire.
    match guard {
        Some(message) if element && matches!(ty, PhpType::TaggedScalar | PhpType::Mixed) => {
            let narrowed = ctx.emit_value(Op::Cast, vec![old.value], Some(Immediate::CastTarget(IrType::I64)),
                PhpType::Int, Op::Cast.default_effects(), Some(expr.span));
            // The read of the capture boxed a tagged scalar: the narrowed word replaces that box.
            crate::ir_lower::ownership::release_if_owned(ctx, old, Some(expr.span));
            step_int_within_bound(ctx, narrowed, increment, &message, expr)
        }
        Some(message) if ty == PhpType::Int => step_int_within_bound(ctx, old, increment, &message, expr),
        Some(message) => {
            let stepped = step_value(ctx, old, increment, keep_old, expr);
            reject_float_result(ctx, stepped, &message, expr.span)
        }
        None => step_value(ctx, old, increment, keep_old, expr),
    }
}

/// php's `TypeError` text for `++`/`--` of an integer-typed property already at the end of the
/// integer range (`Cannot increment property A::$n of type int past its maximal value`), or
/// `None` when the target is not a declared property whose type cannot take the promoted float.
fn integer_overflow_message(ctx: &LoweringContext<'_, '_>, target: &Expr, increment: bool) -> Option<String> {
    if let ExprKind::ArrayAccess { array, .. } = &target.kind {
        return integer_element_message(ctx, array, Some(increment));
    }
    let (class, property, declared) = match &target.kind {
        ExprKind::PropertyAccess { object, property } => {
            let class = instance_object_class_for_ir(ctx, object)?;
            let info = ctx.classes.get(class.trim_start_matches('\\'))?;
            if !info.declared_properties.contains(property) { return None; }
            let declared = info.properties.iter().find(|(name, _)| name == property)?.1.clone();
            (info.property_declaring_classes.get(property).cloned().unwrap_or(class), property.clone(), declared)
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            let class = super::static_method_calls::static_receiver_class_name(ctx, receiver)?;
            let info = ctx.classes.get(class.as_str())?;
            if !info.declared_static_properties.contains(property) { return None; }
            let declared = info.static_properties.iter().find(|(name, _)| name == property)?.1.clone();
            (info.static_property_declaring_classes.get(property).cloned().unwrap_or(class), property.clone(), declared)
        }
        _ => return None,
    };
    // Only an integer (or nullable integer) declaration: a union that takes a string coerces the
    // promoted float, and one that takes a float keeps it.
    let integer_only = match &declared {
        PhpType::Int => true,
        PhpType::Union(members) => members.iter().all(|ty| matches!(ty, PhpType::Int | PhpType::Void))
            && members.iter().any(|ty| matches!(ty, PhpType::Int)),
        _ => false,
    };
    integer_only.then(|| format!("Cannot {} property {}::${} of type {} past its {} value",
        if increment { "increment" } else { "decrement" }, class.trim_start_matches('\\'), property,
        crate::types::diagnostic_names::php_type_name(&declared),
        if increment { "maximal" } else { "minimal" }))
}

/// php's `TypeError` text for an element write that would leave a natively typed integer array
/// (`public array<string,int> $map`): its entries are raw integer words that cannot hold the
/// float php promotes an overflowing step or sum to. `step` is `Some(increment)` for `++`/`--`
/// and `None` for a compound assignment. `None` when the container is not such a property.
pub(crate) fn integer_element_message(
    ctx: &LoweringContext<'_, '_>, container: &Expr, step: Option<bool>,
) -> Option<String> {
    let ExprKind::PropertyAccess { object, property } = &container.kind else { return None; };
    let class = instance_object_class_for_ir(ctx, object)?;
    integer_element_message_for(ctx, &class, property, step)
}

/// `integer_element_message` for a property already resolved to its receiver class.
pub(crate) fn integer_element_message_for(
    ctx: &LoweringContext<'_, '_>, class: &str, property: &str, step: Option<bool>,
) -> Option<String> {
    let info = ctx.classes.get(class.trim_start_matches('\\'))?;
    if !info.declared_properties.contains(property) { return None; }
    let declared = &info.properties.iter().find(|(name, _)| name == property)?.1;
    let name = |ty: &PhpType| crate::types::diagnostic_names::php_type_name(ty);
    let spelled = match declared {
        PhpType::AssocArray { key, value } if **value == PhpType::Int => format!("array<{},int>", name(key)),
        PhpType::Array(value) if **value == PhpType::Int => "array<int>".to_string(),
        _ => return None,
    };
    let owner = info.property_declaring_classes.get(property).cloned().unwrap_or_else(|| class.to_string());
    let owner = owner.trim_start_matches('\\');
    Some(match step {
        Some(true) => format!("Cannot increment element of property {owner}::${property} of type {spelled} past its maximal value"),
        Some(false) => format!("Cannot decrement element of property {owner}::${property} of type {spelled} past its minimal value"),
        None => format!("Cannot assign float to element of property {owner}::${property} of type {spelled}"),
    })
}

/// Rewrites the parser's element `++`/`--` capture over a natively typed integer array property
/// (`new = ++old` with the prelude `old = $o->p[k]`) so its value is the overflow-checked step
/// call, which throws the `TypeError` instead of storing a wrapped word. `None` for any other
/// value or container.
pub(crate) fn element_step_assignment(
    ctx: &LoweringContext<'_, '_>, value: &Expr, object: &Expr, property: &str, index: &Expr,
) -> Option<Expr> {
    let ExprKind::Assignment { target, value: operation, result_target, prelude, conditional_value_temp } = &value.kind
        else { return None; };
    let (ExprKind::PreIncrement(old) | ExprKind::PreDecrement(old)) = &operation.kind else { return None; };
    if !old.contains("__elephc_element_incdec_old_") || !crate::names::is_generated_local_name(old) { return None; }
    let increment = matches!(operation.kind, ExprKind::PreIncrement(_));
    let span = value.span;
    let container = Expr::new(ExprKind::PropertyAccess {
        object: Box::new(object.clone()), property: property.to_string(),
    }, span);
    integer_element_message(ctx, &container, Some(increment))?;
    let element = Expr::new(ExprKind::ArrayAccess {
        array: Box::new(container), index: Box::new(index.clone()),
    }, span);
    let delta = Expr::new(ExprKind::IntLiteral(if increment { 1 } else { -1 }), span);
    let step = Expr::new(ExprKind::FunctionCall {
        name: crate::names::Name::from_parts(crate::names::NameKind::FullyQualified, vec![STEP_CALL.to_string()]),
        args: vec![Expr::new(ExprKind::Variable(old.clone()), span), delta, element],
    }, span);
    Some(Expr::new(ExprKind::Assignment {
        target: target.clone(), value: Box::new(step), result_target: result_target.clone(),
        prelude: prelude.clone(), conditional_value_temp: conditional_value_temp.clone(),
    }, span))
}

/// Throws the compound-assignment `TypeError` when a boxed result of an element write promoted
/// to a float, else yields the value unchanged.
pub(crate) fn reject_float_element_result(
    ctx: &mut LoweringContext<'_, '_>, stored: LoweredValue, message: &str, span: Span,
) -> LoweredValue {
    reject_float_result(ctx, stored, message, span)
}

/// The capture statement `new = old ± 1` of an integer-typed property update, rewritten to take
/// its value from the overflow-checked step call, for the shapes whose write reads `new` back
/// (the optimizer forwards a just-written static into a prefix result, so `new` is kept).
pub(super) fn overflow_checked_new_stmt(ctx: &LoweringContext<'_, '_>, target: &Expr, stmt: &Stmt) -> Option<Stmt> {
    let StmtKind::Assign { name, value } = &stmt.kind else { return None; };
    if !name.contains("__elephc_incdec_new_") || !crate::names::is_generated_local_name(name) { return None; }
    let ExprKind::BinaryOp { left, op: BinOp::Add | BinOp::Sub, right } = &value.kind else { return None; };
    let ExprKind::Variable(old) = &left.kind else { return None; };
    if !old.contains("__elephc_incdec_old_") || !matches!(right.kind, ExprKind::IntLiteral(1)) { return None; }
    if !overflow_is_rejected(ctx, target, value) { return None; }
    let step = captured_step_call(value, old, target)?;
    Some(Stmt::new(StmtKind::Assign { name: name.clone(), value: step }, stmt.span))
}

/// Whether a captured `old ± 1` on `target` must raise php's overflow `TypeError` (see above).
pub(super) fn overflow_is_rejected(ctx: &LoweringContext<'_, '_>, target: &Expr, operation: &Expr) -> bool {
    let ExprKind::BinaryOp { op, .. } = &operation.kind else { return false; };
    integer_overflow_message(ctx, target, matches!(op, BinOp::Add)).is_some()
}

/// Branches to a block that throws `TypeError(message)` when `condition` holds, and continues in
/// the accepting block, with the initialized-slot state restored as at the branch.
fn throw_type_error_if(ctx: &mut LoweringContext<'_, '_>, condition: LoweredValue, message: &str,
    release: Option<LoweredValue>, span: Span)
{
    let initialized = ctx.initialized_slots_snapshot();
    let rejected = ctx.builder.create_named_block("incdec.overflow.rejected", vec![]);
    let accepted = ctx.builder.create_named_block("incdec.overflow.accepted", vec![]);
    ctx.builder.terminate(Terminator::CondBr { cond: condition.value,
        then_target: rejected, then_args: vec![], else_target: accepted, else_args: vec![] });
    ctx.builder.position_at_end(rejected);
    if let Some(value) = release { crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span)); }
    // A fixed-message throw that reads nothing from the frame, so a method holding it still inlines.
    let data = ctx.intern_string(message);
    ctx.emit_void(Op::ThrowTypeError, Vec::new(), Some(Immediate::Data(data)),
        Op::ThrowTypeError.default_effects(), Some(span));
    ctx.builder.terminate(Terminator::Unreachable);
    ctx.builder.position_at_end(accepted);
    ctx.restore_initialized_slots(initialized);
}

/// Throws php's `TypeError` when a boxed step promoted to a float, else yields the step.
fn reject_float_result(
    ctx: &mut LoweringContext<'_, '_>, stepped: LoweredValue, message: &str, span: Span,
) -> LoweredValue {
    if ctx.builder.value_php_type(stepped.value).codegen_repr() != PhpType::Mixed { return stepped; }
    let is_float = ctx.emit_value(Op::TypePredicate, vec![stepped.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Float)), PhpType::Bool,
        Op::TypePredicate.default_effects(), Some(span));
    throw_type_error_if(ctx, is_float, message, Some(stepped), span);
    stepped
}

/// Steps a raw integer by one for a declared integer destination: the bound is tested first, so
/// the step itself never overflows and stays a raw integer (no boxed promotion to a float).
fn step_int_within_bound(
    ctx: &mut LoweringContext<'_, '_>, old: LoweredValue, increment: bool, message: &str, expr: &Expr,
) -> LoweredValue {
    let bound = lower_int_literal(ctx, if increment { i64::MAX } else { i64::MIN }, expr);
    let at_bound = ctx.emit_value(Op::ICmp, vec![old.value, bound.value],
        Some(Immediate::CmpPredicate(CmpPredicate::Eq)), PhpType::Bool,
        Op::ICmp.default_effects(), Some(expr.span));
    throw_type_error_if(ctx, at_bound, message, None, expr.span);
    let one = lower_int_literal(ctx, 1, expr);
    let op = if increment { Op::IAdd } else { Op::ISub };
    ctx.emit_value(op, vec![old.value, one.value], None, PhpType::Int, op.default_effects(), Some(expr.span))
}

/// Steps an evaluated old value like php's `++`/`--`, the one lowering every site shares.
///
/// An int or a float is `old ± 1` (checked, overflowing to float). A string, a null or a boxed
/// value runs the kernel (`__rt_mixed_inc_dec` / `__rt_str_inc_dec`), whose result is a boxed
/// Mixed. `keep_old` retains a boxed operand first: the kernel steps a sole-owner int cell in
/// place, which would also change an old value the caller still reads (a postfix result).
pub(crate) fn step_value(
    ctx: &mut LoweringContext<'_, '_>, old: LoweredValue, increment: bool, keep_old: bool, expr: &Expr,
) -> LoweredValue {
    let op = if increment { BinOp::Add } else { BinOp::Sub };
    let ty = ctx.builder.value_php_type(old.value);
    let (operand, cloned) = match ty.codegen_repr() {
        // A retained second owner is enough: the kernel steps a cell in place only when it is the
        // sole owner, and a shared one is stepped into a fresh cell, so the old value survives.
        PhpType::Mixed if keep_old =>
            (crate::ir_lower::ownership::acquire_if_refcounted(ctx, old, Some(expr.span)), true),
        PhpType::Mixed | PhpType::Str => (old, false),
        PhpType::Void | PhpType::TaggedScalar | PhpType::Bool | PhpType::False =>
            (ctx.box_value_as_mixed(old, ty, Some(expr.span)), true),
        _ => {
            let one = lower_int_literal(ctx, 1, expr);
            return prepared_binary::lower_prepared_binary(ctx, old, &op, one, expr.span);
        }
    };
    let one = lower_int_literal(ctx, 1, expr);
    let stepped = object_operators::lower_dynamic_object_binary(ctx, operand, &op, one, expr, false,
        |ctx| lower_str_inc_dec(ctx, operand, increment, expr))
        .unwrap_or_else(|| lower_str_inc_dec(ctx, operand, increment, expr));
    if cloned { crate::ir_lower::ownership::release_if_owned(ctx, operand, Some(expr.span)); }
    else if ctx.value_is_owning_temporary(old) {
        crate::ir_lower::ownership::release_if_owned(ctx, old, Some(expr.span));
    }
    stepped
}

/// Reports php's "Increment/Decrement on type bool has no effect" warning for a bool that
/// `++`/`--` leaves unchanged, through the shared kernel so profile gating and handlers match.
pub(crate) fn bool_incdec_warning(
    ctx: &mut LoweringContext<'_, '_>, old: LoweredValue, increment: bool, expr: &Expr,
) {
    let ty = ctx.builder.value_php_type(old.value);
    let boxed = ctx.box_value_as_mixed(old, ty, Some(expr.span));
    let result = lower_str_inc_dec(ctx, boxed, increment, expr);
    crate::ir_lower::ownership::release_if_owned(ctx, result, Some(expr.span));
    crate::ir_lower::ownership::release_if_owned(ctx, boxed, Some(expr.span));
}

/// Whether the old capture is statically a number, which `old ± 1` steps exactly.
pub(super) fn numeric_operand(ctx: &LoweringContext<'_, '_>, old: &str) -> bool {
    matches!(ctx.local_type(old).codegen_repr(),
        PhpType::Int | PhpType::Float)
}

/// Tests the old capture after its getter ran, preserving opaque and object arithmetic lifetimes.
pub(super) fn scalar_operand(ctx: &LoweringContext<'_, '_>, old: &str) -> bool {
    scalar_storage(&ctx.local_type(old))
}

/// Captures a boxed scalar union without widening a generated PHP local to Mixed storage.
pub(super) fn lower_old_capture(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, stmt: &Stmt, old: &str, span: Span,
) -> Option<crate::ir::LocalSlotId> {
    let StmtKind::Assign { name, value } = &stmt.kind else { return None; };
    if name != old || value != target || ctx.has_local_slot(old) { return None; }
    // Receiver/name preludes have already run, so declared property types are available here.
    let ty = declared_snapshot_type(ctx, value);
    if !scalar_storage(&ty) || ty.codegen_repr() != PhpType::Mixed { return None; }
    let value = lower_expr(ctx, value);
    // Clone the scalar cell, as a PHP assignment does: a setter or a reference alias may
    // replace the property's cell while the postfix result must keep the old payload.
    let value = crate::ir_lower::ownership::copy_assignment_value(ctx, value, Some(span));
    let ty = ctx.builder.value_php_type(value.value);
    let slot = ctx.declare_local_with_kind(old, ty.clone(), crate::ir::LocalKind::HiddenTemp);
    ctx.store_local(old, value, ty, Some(span));
    ctx.mark_local_initialized(old);
    register_owned_call_operand(ctx, slot, span);
    Some(slot)
}

/// Keeps nullable scalar declarations before the general expression query erases their storage.
fn declared_snapshot_type(ctx: &LoweringContext<'_, '_>, value: &Expr) -> PhpType {
    if let ExprKind::PropertyAccess { object, property } = &value.kind {
        if let Some(class) = instance_object_class_for_ir(ctx, object) {
            if !crate::types::builtin_classes::has_native_dimensions(&class, ctx.classes) {
                if let Some((_, ty)) = ctx.classes.get(class.trim_start_matches('\\'))
                    .and_then(|class| class.properties.iter().find(|(name, _)| name == property)) {
                    return ty.clone();
                }
            }
        }
    }
    array_cast_source_type_for_ir(ctx, value)
}

/// Acquires a borrowed postfix result before retiring its expression-scoped scalar snapshot.
pub(super) fn finish_old_capture(
    ctx: &mut LoweringContext<'_, '_>, slot: Option<crate::ir::LocalSlotId>,
    result: LoweredValue, span: Span,
) -> LoweredValue {
    let Some(slot) = slot else { return result; };
    if ctx.builder.insertion_block_is_terminated() { return result; }
    let result = if ctx.value_is_owning_temporary(result) { result } else {
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, result, Some(span))
    };
    retire_owned_call_operand(ctx, slot, span);
    result
}

/// A folded prefix can reread ordinary storage after weak property coercion, without user code.
pub(super) fn plain_prefix_readback(ctx: &LoweringContext<'_, '_>, target: &Expr) -> bool {
    let (object, property) = match &target.kind {
        ExprKind::PropertyAccess { object, property } => (object.as_ref(), property.as_str()),
        ExprKind::DynamicPropertyAccess { object, property } => {
            let ExprKind::StringLiteral(property) = &property.kind else { return false; };
            (object.as_ref(), property.as_str())
        }
        _ => return false,
    };
    let ty = array_cast_source_type_for_ir(ctx, object);
    let Some((class, _)) = property_access::singular_object_class(&ty) else { return false; };
    let Some(info) = ctx.classes.get(class) else { return false; };
    if !info.properties.iter().any(|(name, _)| name == property)
        || info.property_hooks.get(property).is_some_and(|hooks| hooks.any()) { return false; }
    // A runtime subclass may provide magic access after an unset. Keep that original
    // captured-result path rather than introducing an observable second getter call.
    !ctx.classes.iter().any(|(candidate, info)| {
        if !info.methods.contains_key("__get") && !info.methods.contains_key("__set") { return false; }
        let mut ancestor = Some(candidate.as_str());
        while let Some(name) = ancestor {
            if name == class { return true; }
            ancestor = ctx.classes.get(name).and_then(|info| info.parent.as_deref());
        }
        false
    })
}

/// Scalar declarations and their nullable unions cannot hide an overloaded object owner.
fn scalar_storage(ty: &PhpType) -> bool {
    match ty {
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str
        | PhpType::Void | PhpType::TaggedScalar => true,
        PhpType::Union(members) => !members.is_empty() && members.iter().all(scalar_storage),
        _ => false,
    }
}
