//! Purpose:
//! Lowers a clone in a program that can make objects lazy: PHP initializes the object first, and
//! the clone of a proxy is another proxy around the clone of its instance.
//!
//! Called from:
//! - `object_construction::lower_clone()` and `function_calls::lower_function_call_unviewed()`.
//!
//! Key details:
//! - The copy itself is the ordinary clone operation at the call site, so `__clone()` runs once,
//!   on the instance, and its visibility follows the calling scope.
//! - The shells of the proxies are created first, as PHP does: their handles come before the
//!   handle of the cloned instance.

use super::*;
use crate::ir_lower::expr::lazy_isset::release_evaluated_once;

/// Keeps a value in a hidden variable, answered as an expression and by name.
fn hold(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span) -> (Expr, String) {
    let ty = ctx.builder.value_php_type(value.value);
    let name = ctx.declare_hidden_temp(ty.clone());
    store_value_into_temp(ctx, &name, ty, value, span);
    (Expr::new(ExprKind::Variable(name.clone()), span), name)
}

/// Clones `object`, which may be lazy, and applies `properties` to the copy when they are given.
pub(super) fn lower_lazy_clone(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    properties: Option<&Expr>,
    expr: &Expr,
) -> LoweredValue {
    let span = expr.span;
    let result_ty = ctx.builder.value_php_type(object.value).codegen_repr();
    let call = |name: &str, args: Vec<Expr>| {
        Expr::new(ExprKind::FunctionCall { name: Name::unqualified(name), args }, span)
    };
    let (source, source_name) = hold(ctx, object, span);
    let mut held = vec![source_name];
    let properties = properties.map(|properties| {
        let value = lower_expr(ctx, properties);
        let (properties, name) = hold(ctx, value, span);
        held.push(name);
        properties
    });
    let shells = lower_expr(ctx, &call("__elephc_lazy_shells", vec![source.clone()]));
    let (shells, name) = hold(ctx, shells, span);
    held.push(name);
    let instance = lower_expr(ctx, &call("__elephc_lazy_cloned", vec![source]));
    let (instance, name) = hold(ctx, instance, span);
    held.push(name);
    ctx.cloning_initialized = true;
    let clone = match properties {
        Some(properties) => lower_expr(ctx, &call("clone", vec![instance, properties])),
        None => lower_expr(ctx, &Expr::new(ExprKind::Clone(Box::new(instance)), span)),
    };
    ctx.cloning_initialized = false;
    let (clone, name) = hold(ctx, clone, span);
    held.push(name);
    let result = lower_expr(ctx, &call("__elephc_lazy_wrap", vec![shells, clone]));
    for name in held.into_iter().rev() {
        release_evaluated_once(ctx, Some(name), span);
    }
    if matches!(result_ty, PhpType::Object(_)) {
        return coerce_value_for_temp(ctx, result, &result_ty, span);
    }
    result
}
