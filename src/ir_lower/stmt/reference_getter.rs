//! Purpose:
//! Lowers writes through a by-reference `__get()`: `$o->p[] = $v`, `$o->p[$k] = $v`, deeper
//! element writes and `$x = &$o->p` on an undeclared or inaccessible property.
//!
//! Called from:
//! - `crate::ir_lower::stmt::lower_stmt()` before the ordinary property writers.
//!
//! Key details:
//! - The write goes through a hidden local bound to the reference `__get()` returns, which is
//!   released after the statement.
//! - As in PHP, the index and the value are evaluated before `__get()` runs.

use super::*;

/// Lowers a write that reaches a property through its class's by-reference `__get()`, and
/// returns whether the statement was one.
pub(super) fn lower(ctx: &mut LoweringContext<'_, '_>, stmt: &Stmt) -> bool {
    let span = stmt.span;
    match &stmt.kind {
        StmtKind::RefAssign { target, source } => {
            let ExprKind::PropertyAccess { object, property } = &source.kind else { return false; };
            if !uses_reference_getter(ctx, object, property) { return false; }
            let call = getter_call(object, property, source.span);
            crate::ir_lower::expr::lower_ref_assign_call(ctx, target, &call, span);
        }
        StmtKind::PropertyArrayPush { object, property, value } => {
            if !uses_reference_getter(ctx, object, property) { return false; }
            let mut temps = Vec::new();
            let value = evaluate_first(ctx, value, &mut temps);
            let alias = bind(ctx, object, property, span);
            lower_stmt(ctx, &Stmt::new(StmtKind::ArrayPush { array: alias.clone(), value }, span));
            temps.push(alias);
            release(ctx, temps, span);
        }
        StmtKind::PropertyArrayAssign { object, property, index, value } => {
            if !uses_reference_getter(ctx, object, property) { return false; }
            let mut temps = Vec::new();
            let index = evaluate_first(ctx, index, &mut temps);
            let value = evaluate_first(ctx, value, &mut temps);
            let alias = bind(ctx, object, property, span);
            lower_stmt(ctx, &Stmt::new(
                StmtKind::ArrayAssign { array: alias.clone(), index, value }, span));
            temps.push(alias);
            release(ctx, temps, span);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            let Some((object, property)) = property_root(target) else { return false; };
            if !uses_reference_getter(ctx, object, property) { return false; }
            let mut temps = Vec::new();
            let value = evaluate_first(ctx, value, &mut temps);
            let alias = bind(ctx, object, property, span);
            let target = with_root(target, &alias);
            lower_stmt(ctx, &Stmt::new(StmtKind::NestedArrayAssign { target, value }, span));
            temps.push(alias);
            release(ctx, temps, span);
        }
        _ => return false,
    }
    true
}

/// Returns whether a write to `$object->$property` goes through a by-reference `__get()`: the
/// property is undeclared or inaccessible here, and no object of the class can store it itself.
fn uses_reference_getter(ctx: &LoweringContext<'_, '_>, object: &Expr, property: &str) -> bool {
    let Some(class) = crate::ir_lower::expr::instance_object_class_for_ir(ctx, object) else {
        return false;
    };
    let class = class.trim_start_matches('\\').to_string();
    let Some(info) = ctx.classes.get(&class) else { return false; };
    let get = crate::names::php_symbol_key("__get");
    info.methods.get(&get).is_some_and(|sig| sig.by_ref_return)
        && !info.dynamic_property_hash_is_name_addressable()
        && !crate::types::checker::builtin_stdclass::is_stdclass(&class)
        && (info.visible_property(property).is_none()
            || !crate::ir_lower::expr::property_is_accessible_for_ir(ctx, &class, info, property))
}

/// Finds the property an element place hangs from, as in `$o->p[0][1]`.
fn property_root(target: &Expr) -> Option<(&Expr, &str)> {
    match &target.kind {
        ExprKind::ArrayAccess { array, .. } => property_root(array),
        ExprKind::PropertyAccess { object, property } => Some((object, property)),
        _ => None,
    }
}

/// Rebuilds an element place with its property root replaced by the local `alias`.
fn with_root(target: &Expr, alias: &str) -> Expr {
    match &target.kind {
        ExprKind::ArrayAccess { array, index } => Expr::new(ExprKind::ArrayAccess {
            array: Box::new(with_root(array, alias)),
            index: index.clone(),
        }, target.span),
        _ => Expr::new(ExprKind::Variable(alias.to_string()), target.span),
    }
}

/// Builds the explicit `$object->__get("property")` call.
fn getter_call(object: &Expr, property: &str, span: Span) -> Expr {
    Expr::new(ExprKind::MethodCall {
        object: Box::new(object.clone()),
        method: "__get".to_string(),
        args: vec![Expr::new(ExprKind::StringLiteral(property.to_string()), span)],
    }, span)
}

/// Binds a hidden local to the reference the getter returns.
fn bind(ctx: &mut LoweringContext<'_, '_>, object: &Expr, property: &str, span: Span) -> String {
    let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
    let call = getter_call(object, property, span);
    crate::ir_lower::expr::lower_ref_assign_call(ctx, &alias, &call, span);
    alias
}

/// Stores an operand with side effects in a hidden local, so it runs before the getter.
fn evaluate_first(
    ctx: &mut LoweringContext<'_, '_>, operand: &Expr, temps: &mut Vec<String>,
) -> Expr {
    if matches!(operand.kind, ExprKind::Variable(_) | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::BoolLiteral(_)
        | ExprKind::Null)
    {
        return operand.clone();
    }
    let temp = ctx.declare_synthetic_php_local(PhpType::Mixed);
    lower_assign(ctx, &temp, operand, operand.span);
    temps.push(temp.clone());
    Expr::new(ExprKind::Variable(temp), operand.span)
}

/// Releases the hidden locals of one write.
fn release(ctx: &mut LoweringContext<'_, '_>, names: Vec<String>, span: Span) {
    for name in names {
        let null = emit_null_value(ctx, Some(span));
        ctx.unset_local(&name, null, Some(span));
    }
}
