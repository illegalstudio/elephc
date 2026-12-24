//! Purpose:
//! Lowers runtime unpacks into the by-value variadic builtins whose backends read one operand
//! per argument (`var_dump`, `debug_zval_dump` and the `printf` family).
//!
//! Called from:
//! - Direct builtin call lowering and statically resolved builtin callables.
//!
//! Key details:
//! - The shared spread lowering packs surplus values into one array operand, as a user
//!   variadic expects. These backends would read that array as a single argument.
//! - The shared run-time binder evaluates and checks the arguments: it roots each one before
//!   the next is evaluated, and nothing is printed before all of them are bound.
//! - The formatters call their array-backed twins, which take the packed array as it is.

use super::*;
use super::array_push_spread::{finish_scope, walk_source};
use crate::builtins::semantics::BuiltinLowering;
use crate::ir::{RuntimeCallTarget, RuntimeFnId};

/// Lowers a call that unpacks a runtime array into one of the per-operand variadic builtins.
///
/// Returns `None` for any other builtin, for named arguments, and for literal unpacks, which
/// the ordinary path flattens into individual operands. The caller must already have excluded
/// user and extern functions of the same name.
pub(super) fn lower_variadic_builtin_spread(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !args.iter().any(is_spread_arg)
        || crate::types::call_args::has_named_args(args)
        || crate::types::call_args::expand_planned_positional_spreads(args).is_some()
    {
        return None;
    }
    let def = crate::builtins::registry::lookup(&php_symbol_key(name.trim_start_matches('\\')))?;
    let BuiltinLowering::Runtime(RuntimeCallTarget::Function(target)) = def.spec.semantics.lowering
    else {
        return None;
    };
    match target {
        RuntimeFnId::VarDump | RuntimeFnId::DebugZvalDump => {
            lower_dump_spread(ctx, def.name, sig?, args, expr.span)
        }
        RuntimeFnId::Sprintf => lower_format_spread(ctx, def.name, "vsprintf", sig?, args, expr),
        RuntimeFnId::Printf => lower_format_spread(ctx, def.name, "vprintf", sig?, args, expr),
        RuntimeFnId::Fprintf => lower_format_spread(ctx, def.name, "vfprintf", sig?, args, expr),
        _ => None,
    }
}

/// Binds every argument, then dumps the values one call at a time.
fn lower_dump_spread(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: &FunctionSig,
    args: &[Expr],
    span: Span,
) -> Option<LoweredValue> {
    begin_call_argument_evaluation(ctx);
    let operands = dynamic_spreads::lower_variadic_builtin_args(ctx, sig, args, name)
        .expect("a checked by-value variadic call binds at run time");
    // Root the bound values across the calls below; the scope releases them.
    let mut slots = Vec::with_capacity(operands.len());
    for operand in operands {
        let operand = lowered_value_from_id(ctx, operand);
        let ty = ctx.builder.value_php_type(operand.value);
        let slot = ctx.declare_synthetic_php_local(ty.clone());
        ctx.store_local(&slot, operand, ty, Some(span));
        publish_scoped_value_local(ctx, &slot, span);
        slots.push(slot);
    }
    let list = slots.pop().expect("the binder returns the surplus array last");
    for slot in slots {
        let value = ctx.load_local(&slot, Some(span));
        emit_builtin_call_value(ctx, name, vec![value.value], PhpType::Void, span, None);
    }
    walk_source(ctx, &list, span, |ctx, iterator| {
        let value = ctx.emit_value(
            Op::IterCurrentValue,
            vec![iterator.value],
            None,
            PhpType::Mixed,
            Op::IterCurrentValue.default_effects(),
            Some(span),
        );
        emit_builtin_call_value(ctx, name, vec![value.value], PhpType::Void, span, None);
    });
    let result = lower_expr(ctx, &Expr::new(ExprKind::Null, span));
    Some(finish_scope(ctx, result))
}

/// Lowers `sprintf($format, ...$values)` as the array-backed `twin` of the same formatter.
///
/// Both argument bindings below yield the twin's operands: the fixed parameters, then the
/// remaining values packed in order.
fn lower_format_spread(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    twin: &str,
    sig: &FunctionSig,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    // One trailing unpack of a list binds as it is. Any other shape needs the run-time binder:
    // a source without a static list type can hold argument names, a later argument could
    // change an earlier source, and an unpacked format that may not be a string is checked.
    let regular = crate::types::call_args::regular_param_count(sig);
    let first = args.iter().position(is_spread_arg)?;
    let ExprKind::Spread(source) = &args[first].kind else {
        return None;
    };
    let binds_directly = first + 1 == args.len()
        && first <= regular
        && match indexed_spread_source_type(ctx, source) {
            Some(PhpType::Array(element)) => first == regular || *element == PhpType::Str,
            _ => false,
        };
    begin_call_argument_evaluation(ctx);
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    let operands = if binds_directly {
        lower_positional_spread_args_with_signature(ctx, sig, args, Some(name), false, None, false)
    } else {
        dynamic_spreads::lower_variadic_builtin_args(ctx, sig, args, name)
    };
    ctx.call_site_span = previous_call_site;
    let Some(mut operands) = operands else {
        finish_call_argument_evaluation(ctx, &mut []);
        return None;
    };
    let php_type = registry_builtin_result_type(ctx, name, args, &operands, expr.span)
        .unwrap_or_else(|| call_return_type(ctx, name, &operands));
    let intermediates = finish_call_argument_evaluation(ctx, &mut operands);
    let call = emit_builtin_call_value(ctx, twin, operands, php_type, expr.span, None);
    retire_call_argument_intermediates(ctx, &intermediates);
    Some(call)
}
