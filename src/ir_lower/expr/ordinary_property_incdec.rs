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
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }) { return None; }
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

/// Steps a captured old value that may hold a string or null with php's incdec kernel.
///
/// The parser spells every captured property update `new = old ± 1`, which is the whole operator
/// for an int or a float and is kept as written. A string, a null or a boxed value steps by the
/// shared kernel (`StrIncDec`, which answers an int or float payload at once and a string or null
/// by php's own rule), so `"Az"++` is `"Ba"` and `null--` stays null. The property was read once,
/// into `old`; the step and a postfix result both use that capture, so a magic getter has run
/// exactly once. A boxed capture is stepped on a copy: it is also the postfix result, and the
/// kernel steps a sole-owner int cell in place. Returns false for any other capture type.
pub(super) fn lower_kernel_step(
    ctx: &mut LoweringContext<'_, '_>, operation: &Expr, old: &str, new: &str, expr: &Expr,
) -> bool {
    let ExprKind::BinaryOp { op, .. } = &operation.kind else { return false; };
    if !ctx.has_local_slot(old) { return false; }
    let ty = ctx.local_type(old);
    let loaded = ctx.load_local(old, Some(expr.span));
    let (operand, owned) = match ty.codegen_repr() {
        PhpType::Mixed => (ctx.emit_owned_value(Op::MixedClone, vec![loaded.value], None,
            PhpType::Mixed, Op::MixedClone.default_effects(), Some(expr.span)), true),
        PhpType::Str => (loaded, false),
        PhpType::Void | PhpType::TaggedScalar => (ctx.box_value_as_mixed(loaded, ty, Some(expr.span)), true),
        _ => return false,
    };
    let increment = matches!(op, BinOp::Add);
    let one = lower_int_literal(ctx, 1, expr);
    let stepped = object_operators::lower_dynamic_object_binary(ctx, operand, op, one, expr, true,
        |ctx| lower_str_inc_dec(ctx, operand, increment, expr))
        .unwrap_or_else(|| lower_str_inc_dec(ctx, operand, increment, expr));
    if owned { crate::ir_lower::ownership::release_if_owned(ctx, operand, Some(expr.span)); }
    store_value_into_temp(ctx, new, PhpType::Mixed, stepped, expr.span);
    crate::ir_lower::scoped_writes::register_store(ctx, new, expr.span);
    true
}

/// Whether the old capture is statically a number, which `old ± 1` steps exactly.
pub(super) fn numeric_operand(ctx: &LoweringContext<'_, '_>, old: &str) -> bool {
    matches!(ctx.local_type(old).codegen_repr(),
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False)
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
