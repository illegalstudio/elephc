//! Purpose:
//! Preserve native XML selections along deferred property write receiver chains.
//!
//! Called from:
//! - Instance property assignment and property dimension write lowering.
//!
//! Key details:
//! - Deferred traversal materializes nodes only after assignment operands have run.
//! - Ordinary object reads retain their existing dispatch and ownership rules.

use super::*;

/// Keeps storage-only XML receiver fetches after assignment operands, including indexed hops.
pub(crate) fn defer_native_property_write_receiver(
    ctx: &LoweringContext<'_, '_>, expr: &Expr,
) -> bool {
    let storage = match &expr.kind {
        ExprKind::Variable(_) | ExprKind::This | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::PropertyAccess { object, .. } | ExprKind::DynamicPropertyAccess { object, .. } =>
            deferred_storage_chain(object),
        ExprKind::ArrayAccess { array, .. } => deferred_storage_chain(array),
        _ => false,
    };
    if !storage || !ctx.classes.contains_key("SimpleXMLElement") { return false; }
    let ty = super::super::array_cast_source::array_cast_source_type_for_ir(ctx, expr);
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        || is_opaque_property_object(ctx, &ty)
        || singular_object_class(&ty).is_some_and(|(class, _)|
            crate::types::builtin_classes::has_native_dimensions(class, ctx.classes))
}

/// Recognizes receiver paths whose computed operands have been stabilized by the parser.
fn deferred_storage_chain(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_) | ExprKind::This | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::PropertyAccess { object, .. } | ExprKind::DynamicPropertyAccess { object, .. } => deferred_storage_chain(object),
        ExprKind::ArrayAccess { array, .. } => deferred_storage_chain(array),
        _ => false,
    }
}

/// Evaluates writable receivers without converting missing XML selections to null.
pub(crate) fn lower_property_write_receiver(
    ctx: &mut LoweringContext<'_, '_>, expr: &Expr,
) -> LoweredValue {
    let receiver = lower_receiver(ctx, expr, elephc_builtin_contract::ObjectProperty::WriteSelect);
    // A receiver typed only as `object` or as an interface names no slot layout.
    box_opaque_property_receiver(ctx, receiver, expr.span)
}

/// Evaluates a writable receiver with the class view the checker recorded at `span`.
///
/// The view comes first: a receiver narrowed to a class keeps its slot layout, and only one that
/// stays bare `object` or an interface is boxed.
pub(crate) fn lower_refined_property_write_receiver(
    ctx: &mut LoweringContext<'_, '_>, expr: &Expr, span: Span,
) -> LoweredValue {
    let receiver = lower_receiver(ctx, expr, elephc_builtin_contract::ObjectProperty::WriteSelect);
    let receiver = crate::ir_lower::expr::refine_member_receiver_at_span(ctx, receiver, span);
    box_opaque_property_receiver(ctx, receiver, expr.span)
}

/// Creates reference selections without storing a second owner in the parent's write cache.
pub(crate) fn lower_property_reference_receiver(
    ctx: &mut LoweringContext<'_, '_>, expr: &Expr,
) -> LoweredValue {
    lower_receiver(ctx, expr, elephc_builtin_contract::ObjectProperty::ReferenceSelect)
}

/// Resolves each receiver hop using its enclosing selection's ownership protocol.
fn lower_receiver(
    ctx: &mut LoweringContext<'_, '_>, expr: &Expr,
    operation: elephc_builtin_contract::ObjectProperty,
) -> LoweredValue {
    // A function-scope `$GLOBALS['name']->prop = ...` / `$GLOBALS['name'][$k] = ...` selects
    // through program storage, not through the frame's projected `$GLOBALS` hash.
    if !ctx.in_main {
        if let ExprKind::ArrayAccess { array, index } = &expr.kind {
            if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
                if let ExprKind::StringLiteral(name) = &index.kind {
                    if ctx.top_level_env.contains_key(name)
                        || ctx.global_write_names.contains(name)
                    {
                        return ctx.load_program_global(name, expr.span);
                    }
                }
            }
        }
    }
    let parent_operation = elephc_builtin_contract::ObjectProperty::WriteSelect;
    match &expr.kind {
        ExprKind::PropertyAccess { object, property } => {
            let object = lower_receiver(ctx, object, parent_operation);
            select_named_operation(ctx, object, property, operation, expr)
        }
        ExprKind::DynamicPropertyAccess { object, property } => {
            let (object, property) = if matches!(object.kind, ExprKind::Variable(_)) {
                let name = super::super::super::scoped_writes::property_name(ctx, property, expr.span)
                    .unwrap_or_else(|| { let name = lower_expr(ctx, property); coerce_runtime_property_name(ctx, name, expr.span) });
                (lower_receiver(ctx, object, parent_operation), name)
            } else {
                let object = lower_receiver(ctx, object, parent_operation);
                let pins = pin_in_flight_owners(ctx, &[object.value], expr.span);
                let name = super::super::super::scoped_writes::property_name(ctx, property, expr.span)
                    .unwrap_or_else(|| { let name = lower_expr(ctx, property); coerce_runtime_property_name(ctx, name, expr.span) });
                unpin_in_flight_owners(ctx, pins, expr.span);
                (object, name)
            };
            select_dynamic_operation(ctx, object, property, operation, expr)
        }
        ExprKind::ArrayAccess { array, index } => {
            let array = lower_receiver(ctx, array, parent_operation);
            lower_native_dimension_write_select(ctx, array, index, expr)
        }
        _ => lower_expr(ctx, expr),
    }
}

/// Selects a named XML child while retaining the ordinary getter for other receiver classes.
pub(in crate::ir_lower::expr) fn select_named(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, expr: &Expr,
) -> LoweredValue {
    select_named_operation(ctx, object, property, elephc_builtin_contract::ObjectProperty::WriteSelect, expr)
}

/// Dispatches named native selections while keeping the ordinary getter fallback unchanged.
fn select_named_operation(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str,
    operation: elephc_builtin_contract::ObjectProperty, expr: &Expr,
) -> LoweredValue {
    crate::ir_lower::stmt::property_write_receiver::guard_mixed_write_hop(ctx, object, property, expr.span);
    let object = refine_member_receiver(ctx, object, expr);
    let object = box_opaque_property_receiver(ctx, object, expr.span);
    if let Some(method) = native_property_method_for_value(ctx, object.value, property, operation)
    {
        let name = Expr::new(ExprKind::StringLiteral(property.into()), expr.span);
        return lower_method_call_with_receiver(ctx, object, method, &[name], Op::MethodCall, expr);
    }
    let ty = ctx.builder.value_php_type(object.value);
    // php-src reads a C global in write context as a CData view over its storage, which is
    // how `$ffi->global->cdata = $x` reaches the C variable. Read context keeps `__get`'s
    // scalar projection through `lower_property_get_from_value`.
    if matches!(
        operation,
        elephc_builtin_contract::ObjectProperty::WriteSelect
            | elephc_builtin_contract::ObjectProperty::ReferenceSelect
    ) && matches!(
        ty.codegen_repr(),
        PhpType::Object(class) if class.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
    ) {
        let name = Expr::new(ExprKind::StringLiteral(property.into()), expr.span);
        return lower_method_call_with_receiver(
            ctx, object, "__elephc_global_write_target", &[name], Op::MethodCall, expr,
        );
    }
    if !property.starts_with("__elephc_") && ctx.classes.contains_key("SimpleXMLElement")
        && matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
    {
        return native_xml_reads::select_operation(ctx, object, property, operation, expr);
    }
    lower_property_get_from_value(ctx, object, property, Op::PropGet, expr)
}

/// Preserves write-context target reads in parser-generated compound and inc/dec preludes.
pub(in crate::ir_lower::expr) fn lower_property_write_prelude(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, stmt: &Stmt, assignment_span: Span,
) -> bool {
    if !ctx.classes.contains_key("SimpleXMLElement") { return false; }
    if !matches!(target.kind, ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }) {
        return false;
    }
    let StmtKind::Assign { name, value } = &stmt.kind else { return false; };
    // Scoped native updates own their receiver; ordinary fallback keeps an ordinary read.
    if name.starts_with(crate::parser::ast::SCOPED_WRITE_TEMP_PREFIX) { return false; }
    let read = if value == target { name.contains("__elephc_incdec_old_") } else {
        matches!(&value.kind, ExprKind::BinaryOp { left, .. } if left.as_ref() == target
            && value.span.line == assignment_span.line && value.span.col == assignment_span.col)
    };
    if !read { return false; }
    let selected = lower_property_write_receiver(ctx, target);
    let ty = ctx.builder.value_php_type(selected.value);
    // The published slot retains this value until the whole update finishes. Its ordinary
    // read lends the value to arithmetic rather than transferring the slot's owner.
    let temp = ctx.declare_hidden_temp(ty.clone());
    store_value_into_temp(ctx, &temp, ty, selected, stmt.span);
    let slot = ctx.local_slots[&temp];
    register_owned_call_operand(ctx, slot, stmt.span);
    let read = Expr::new(ExprKind::Variable(temp), target.span);
    let value = if value == target { read } else {
        let ExprKind::BinaryOp { op, right, .. } = &value.kind else { unreachable!(); };
        Expr::new(ExprKind::BinaryOp { left: Box::new(read), op: op.clone(), right: right.clone() }, value.span)
    };
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::Assign { name: name.clone(), value }, stmt.span));
    retire_owned_call_operand(ctx, slot, stmt.span);
    true
}

/// Preserves the ownership protocol for a native selection with an evaluated property name.
fn select_dynamic_operation(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, name: LoweredValue,
    operation: elephc_builtin_contract::ObjectProperty, expr: &Expr,
) -> LoweredValue {
    crate::ir_lower::stmt::property_write_receiver::guard_mixed_dynamic_write_hop(ctx, object, name, expr.span);
    let object = refine_member_receiver(ctx, object, expr);
    if operation == elephc_builtin_contract::ObjectProperty::ReferenceSelect {
        let object = box_opaque_property_receiver(ctx, object, expr.span);
        return native_xml_reads::dynamic(ctx, object, name, PropertyFetchMode::Read, false, Some(operation), expr);
    }
    let property = match &expr.kind {
        ExprKind::DynamicPropertyAccess { property, .. } => property.as_ref().clone(),
        ExprKind::PropertyAccess { property, .. } => Expr::new(ExprKind::StringLiteral(property.clone()), expr.span),
        _ => Expr::new(ExprKind::StringLiteral(String::new()), expr.span),
    };
    let result_type = dynamic_property_get_result_type(ctx, object.value, &property, expr);
    lower_dynamic_property_fetch_or_select(ctx, object, name, result_type,
        PropertyFetchMode::Read, false, true, expr)
}
