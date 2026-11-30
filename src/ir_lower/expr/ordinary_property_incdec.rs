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
pub(super) fn captured_step_call(operation: &Expr, old: &str) -> Option<Expr> {
    let ExprKind::BinaryOp { op, .. } = &operation.kind else { return None; };
    let span = operation.span;
    let delta = Expr::new(ExprKind::IntLiteral(if matches!(op, BinOp::Add) { 1 } else { -1 }), span);
    Some(Expr::new(ExprKind::FunctionCall {
        name: crate::names::Name::from_parts(crate::names::NameKind::FullyQualified, vec![STEP_CALL.to_string()]),
        args: vec![Expr::new(ExprKind::Variable(old.to_string()), span), delta],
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
    step_value(ctx, old, increment, matches!(args[0].kind, ExprKind::Variable(_)), expr)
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
