//! Purpose:
//! Lowers a mutating array builtin whose by-reference `$array` operand is a program global of
//! unknown type: checks that the global holds an array, then runs the builtin on its own cell.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls::lower_function_call()`, before the builtin paths,
//!   so the rewritten call re-enters them with an ordinary reference local.
//!
//! Key details:
//! - Only calls the checker recorded (`Checker::boxed_global_array_env`) are rewritten. It
//!   checked them as if the global were a declared `array`, so the alias has that type here.
//! - The alias borrows the global's symbol, so the builtin's write-back reaches the global.
//! - PHP evaluates every argument before it checks the array, so later arguments run first and
//!   their values are kept. They may also replace the global, which the check then sees.
//! - A value that is not an array raises PHP's `TypeError` before anything is mutated.

use super::*;

/// Lowers `builtin($global, ...)` through a hidden `array` reference to the global.
///
/// Returns `None` for every call the checker did not record.
pub(super) fn lower_boxed_global_array_call(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let key = php_symbol_key(canonical.trim_start_matches('\\'));
    let def = crate::builtins::registry::lookup(&key)?;
    if !def.ref_params.first().copied().unwrap_or(false)
        || def.params.first().is_none_or(|(param, _)| param != "array")
        || ctx.functions.contains_key(canonical)
    {
        return None;
    }
    let place = match &args.first()?.kind {
        ExprKind::NamedArg { value, .. } => value.as_ref(),
        _ => &args[0],
    };
    let ExprKind::Variable(name) = &place.kind else {
        return None;
    };
    if !ctx.boxed_reference_promotion_is_authorized(name, place.span)
        || !ctx.name_binds_global_ref_cell(name)
    {
        return None;
    }
    let alias = ctx.stage_global_reference(name, PhpType::php_array(), place.span)?;
    let mut call_args = args.to_vec();
    let scoped = stage_later_arguments(ctx, &mut call_args);
    let value = ctx.load_local(&alias, Some(place.span));
    let boundary = crate::types::object_boundary::ObjectBoundary {
        classes: Vec::new(),
        nullable: false,
        array: true,
    };
    let prefix = format!("{key}(): Argument #1 ($array) must be of type array, ");
    crate::ir_lower::object_boundary_checks::guard_runtime_object_value(
        ctx, value, &boundary, Expr::string_lit(prefix), " given", false, place.span,
    );
    let variable = Expr::new(ExprKind::Variable(alias), place.span);
    match &mut call_args[0].kind {
        ExprKind::NamedArg { value, .. } => **value = variable,
        _ => call_args[0] = variable,
    }
    let result = lower_function_call(ctx, &Name::from(canonical), &call_args, expr);
    Some(if scoped { array_push_spread::finish_scope(ctx, result) } else { result })
}

/// Evaluates the arguments after the array in source order and replaces them with their values.
///
/// Arguments after the last one that can run code stay in place. Returns whether an argument
/// scope was opened, which the caller closes once the builtin has returned.
fn stage_later_arguments(ctx: &mut LoweringContext<'_, '_>, args: &mut [Expr]) -> bool {
    let Some(last) = args.iter().skip(1).rposition(|arg| {
        let operand = argument_operand(arg);
        !is_inert(operand) && !matches!(operand.kind, ExprKind::Variable(_))
    }) else {
        return false;
    };
    begin_call_argument_evaluation(ctx);
    for arg in args.iter_mut().skip(1).take(last + 1) {
        // A later argument runs code, so a closure must take its captures now.
        let operand = argument_operand(arg);
        if is_inert(operand)
            && !matches!(operand.kind, ExprKind::Closure { .. } | ExprKind::FirstClassCallable(_))
        {
            continue;
        }
        let slot = array_push_spread::stage_value(ctx, argument_operand(arg));
        let operand = match &mut arg.kind {
            ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => value.as_mut(),
            _ => arg,
        };
        *operand = Expr::new(ExprKind::Variable(slot), operand.span);
    }
    true
}

/// Returns the value expression inside a named or spread argument.
fn argument_operand(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => value,
        _ => arg,
    }
}

/// Returns whether evaluating `expr` runs no user code. Closures and first-class callables count
/// as inert so a final callback stays in place and the builtin still sees which function it names.
fn is_inert(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::StringLiteral(_)
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
            | ExprKind::ConstRef(_)
            | ExprKind::Closure { .. }
            | ExprKind::FirstClassCallable(_)
    )
}
