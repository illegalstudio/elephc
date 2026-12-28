//! Purpose:
//! Special builtin argument normalization and scratch preservation.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Returns true when the call uses exactly one static empty indexed spread.
pub(super) fn is_empty_static_indexed_spread_arg(args: &[Expr]) -> bool {
    let [arg] = args else {
        return false;
    };
    let ExprKind::Spread(inner) = &arg.kind else {
        return false;
    };
    matches!(&inner.kind, ExprKind::ArrayLiteral(items) if items.is_empty())
}

/// Returns true when the callable signature accepts no visible operands.
pub(super) fn zero_arity_call_signature(name: &str, sig: Option<&FunctionSig>) -> bool {
    if let Some(sig) = sig {
        return is_zero_arity_signature(sig);
    }
    crate::types::builtin_call_sig(name)
        .as_ref()
        .is_some_and(is_zero_arity_signature)
}

/// Returns true when a signature has no regular or variadic parameters.
pub(super) fn is_zero_arity_signature(sig: &FunctionSig) -> bool {
    crate::types::call_args::regular_param_count(sig) == 0 && sig.variadic.is_none()
}

/// Lowers `settype($local, "type")` and updates subsequent local type facts.
pub(super) fn lower_static_settype(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != "settype" {
        return None;
    }
    let (var_arg, type_arg) = static_settype_arg_exprs(ctx, name, args)?;
    let target_ty = static_settype_target_type(&type_arg)?;
    if super::call_arg_coercion::is_native_selection_reference_argument(ctx, &var_arg) {
        let target = match target_ty {
            PhpType::Int => CastType::Int,
            PhpType::Float => CastType::Float,
            PhpType::Str => CastType::String,
            PhpType::Bool => CastType::Bool,
            _ => unreachable!("static settype targets are scalar"),
        };
        let selection = property_access::lower_property_reference_receiver(ctx, &var_arg);
        let converted = super::ternary_cast::lower_scalar_cast_value(ctx, &target, selection, expr);
        crate::ir_lower::ownership::release_if_owned(ctx, converted, Some(expr.span));
        return Some(emit_bool_literal(ctx, true, Some(expr.span)));
    }
    if matches!(&var_arg.kind, ExprKind::ArrayAccess { array, .. }
        if instance_object_class_for_ir(ctx, array)
            .is_some_and(|class| class.eq_ignore_ascii_case("WeakMap")))
    {
        let alias = weak_map_places::begin_entry_update(ctx, &var_arg, expr.span)
            .expect("resolved WeakMap entry has a managed alias");
        let result = lower_static_settype(ctx, name, &[alias, type_arg], expr)
            .expect("settype alias retains the same literal target type");
        weak_map_places::finish_entry_update(ctx);
        return Some(result);
    }
    let ExprKind::Variable(local_name) = &var_arg.kind else {
        return None;
    };
    if ctx.boxed_reference_promotion_is_authorized(local_name, var_arg.span)
        && !ctx.is_ref_bound_local(local_name)
        && ctx.local_is_promotable_to_ref_cell(local_name)
    {
        ctx.promote_local_mixed_ref_cell(local_name, Some(var_arg.span));
    }
    if ctx.source_mode != crate::source::SourceMode::Internal
        && ctx.semantic_profile.contains(elephc_semantics::StrictFeature::Locals)
    {
        // A target literal cannot establish a success-only type after a rejected mutation.
        let sig = call_signature(ctx, name, source_prefers_extension_builtin(name));
        let operands = lower_builtin_call_args(ctx, name, sig.as_ref(), args);
        return Some(emit_builtin_call_value(ctx, name, operands, PhpType::Bool, expr.span, None));
    }
    // A narrowed value view still occupies its boxed slot after an earlier conversion.
    // Every replacement must publish an EIR store and retire the previous occupant.
    let boxed_storage = ctx.local_slots.get(local_name)
        .is_some_and(|slot| ctx.builder.local_php_type(*slot).codegen_repr() == PhpType::Mixed);
    let checked_numeric = crate::semantics::conversions::checked_casts(ctx.semantic_profile, ctx.source_mode)
        && matches!(target_ty, PhpType::Int | PhpType::Float);
    let checked_storage = checked_numeric && !ctx.is_ref_bound_local(local_name);
    if checked_storage {
        // A catch can still observe the original kind. Keep both possible values in tagged
        // storage instead of reading the failed conversion through its success-only type.
        super::builtin_settype::preserve_binding(ctx, local_name);
    }
    if ctx.local_type(local_name).codegen_repr() == PhpType::Mixed || boxed_storage || checked_numeric {
        if boxed_storage {
            ctx.set_local_logical_type(local_name, PhpType::Mixed);
        }
        let target = match target_ty {
            PhpType::Int => CastType::Int,
            PhpType::Float => CastType::Float,
            PhpType::Str => CastType::String,
            PhpType::Bool => CastType::Bool,
            _ => unreachable!("static settype targets are scalar"),
        };
        let checked_local = checked_storage.then(|| local_name.clone());
        let cast = Expr::new(ExprKind::Cast { target, expr: Box::new(var_arg.clone()) }, expr.span);
        let assignment = Expr::new(ExprKind::Assignment {
            target: Box::new(var_arg), value: Box::new(cast), result_target: None,
            prelude: Vec::new(), conditional_value_temp: None,
        }, expr.span);
        let value = lower_expr(ctx, &assignment);
        if ctx.value_needs_release_after_use(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(expr.span));
        }
        if let Some(name) = checked_local { ctx.set_local_logical_type(&name, PhpType::Mixed); }
        return Some(emit_bool_literal(ctx, true, Some(expr.span)));
    }
    let sig = call_signature(ctx, name, source_prefers_extension_builtin(name));
    let operands = lower_builtin_call_args(ctx, name, sig.as_ref(), args);
    let result = emit_builtin_call_value(ctx, name, operands, PhpType::Bool, expr.span, None);
    ctx.set_local_type(local_name, target_ty);
    Some(result)
}

/// Returns canonical `settype()` argument expressions for static local mutation lowering.
pub(super) fn static_settype_arg_exprs(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
) -> Option<(Expr, Expr)> {
    if args.len() != 2 || args.iter().any(is_spread_arg) {
        return None;
    }
    if !crate::types::call_args::has_named_args(args, ctx.semantic_profile) {
        return Some((args[0].clone(), args[1].clone()));
    }
    let sig = call_signature(ctx, name, source_prefers_extension_builtin(name))?;
    let call_span = args
        .first()
        .map(|arg| arg.span)
        .unwrap_or_else(crate::span::Span::dummy);
    let regular_param_count = crate::types::call_args::regular_param_count(&sig);
    let plan = crate::types::call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
        &sig,
        args,
        call_span,
        regular_param_count,
        false,
        true,
        &assoc_spread_sources(ctx, args),
        ctx.semantic_profile,
    )
    .ok()?;
    if plan.has_spread_args() || plan.regular_args.len() != 2 {
        return None;
    }
    let var_arg = planned_regular_arg_expr(&plan.regular_args[0])?.clone();
    let type_arg = planned_regular_arg_expr(&plan.regular_args[1])?.clone();
    Some((var_arg, type_arg))
}

/// Returns the source expression assigned to a planned regular parameter.
pub(super) fn planned_regular_arg_expr(
    arg: &crate::types::call_args::PlannedRegularArg,
) -> Option<&Expr> {
    match arg {
        crate::types::call_args::PlannedRegularArg::Source { expr, .. } => Some(expr),
        crate::types::call_args::PlannedRegularArg::Default(_)
        | crate::types::call_args::PlannedRegularArg::SpreadElement { .. } => None,
    }
}

/// Returns the PHP type named by a literal `settype()` second argument.
pub(super) fn static_settype_target_type(arg: &Expr) -> Option<PhpType> {
    let ExprKind::StringLiteral(name) = &arg.kind else {
        return None;
    };
    use elephc_semantics::settype_target::SettypeTarget;
    match SettypeTarget::parse(name).ok()? {
        SettypeTarget::Int => Some(PhpType::Int),
        SettypeTarget::Float => Some(PhpType::Float),
        SettypeTarget::String => Some(PhpType::Str),
        SettypeTarget::Bool => Some(PhpType::Bool),
        _ => None,
    }
}

/// Lowers static function callbacks for `preg_replace_callback()`.
pub(super) fn lower_preg_replace_callback_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    if args.len() != 3 {
        return lower_args_with_signature(ctx, sig, args);
    }
    if matches!(&args[1].kind, ExprKind::Closure { .. }) {
        let pattern = lower_expr(ctx, &args[0]);
        let callback = lower_preg_replace_callback_closure(ctx, &args[1])
            .expect("preg_replace_callback closure check must match lowering");
        let subject = lower_expr(ctx, &args[2]);
        let subject = persist_call_arg_if_string(ctx, subject, args[2].span);
        return vec![pattern.value, callback.value, subject.value];
    }
    let Some(callback) = preg_replace_static_callback(ctx, &args[1]) else {
        return lower_args_with_signature(ctx, sig, args);
    };
    let pattern = lower_expr(ctx, &args[0]);
    let callback = lower_string_literal(ctx, &callback, &args[1]);
    let subject = lower_expr(ctx, &args[2]);
    let subject = persist_call_arg_if_string(ctx, subject, args[2].span);
    vec![pattern.value, callback.value, subject.value]
}

/// Lowers a `preg_replace_callback()` closure with match-array parameter context.
pub(super) fn lower_preg_replace_callback_closure(
    ctx: &mut LoweringContext<'_, '_>,
    callback: &Expr,
) -> Option<LoweredValue> {
    let ExprKind::Closure {
        params,
        variadic,
        variadic_by_ref,
        return_type,
        body,
        captures,
        capture_refs,
        is_static,
        ..
    } = &callback.kind
    else {
        return None;
    };
    Some(lower_closure_with_context(
        ctx,
        params,
        variadic.as_deref(),
        *variadic_by_ref,
        return_type.as_ref(),
        body,
        captures,
        capture_refs,
        callback,
        &[PhpType::Array(Box::new(PhpType::Str))],
        None,
        None,
        *is_static,
    ))
}

/// Lowers an `xml_set_*_handler()` call in every argument shape. Static spreads
/// (`...[$p]`, `...['parser' => $p]`) are flattened first, so they reach the positional or
/// named path like plain arguments; a call left with dynamic spreads takes the named path
/// when it has named handlers (the shared spread plan, with the handler hints applied per
/// slot) and the generic signature lowering otherwise (positional arguments after an
/// unpack are a checker error, and a handler inside the unpacked array is not a literal
/// the hints could type).
pub(super) fn lower_xml_handler_setter_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let expanded = if has_static_call_spread_args(args) {
        Some(expand_static_call_spread_args(args, ctx.semantic_profile))
    } else {
        None
    };
    let args = expanded.as_deref().unwrap_or(args);
    let has_named = crate::types::call_args::has_named_args(args, ctx.semantic_profile);
    let has_spread = args.iter().any(is_spread_arg);
    if !has_named && !has_spread {
        lower_xml_handler_setter_args(ctx, name, sig, args)
    } else if has_named {
        lower_xml_handler_setter_named_args(ctx, name, sig, args)
    } else {
        lower_args_with_signature(ctx, sig, args)
    }
}

/// Lowers a positional `xml_set_*_handler()` call, typing each closure-literal handler's
/// unannotated parameters from the SAX event it receives (the checker hook validated the
/// body against the same hints); every other operand lowers through the registry signature.
pub(super) fn lower_xml_handler_setter_args(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let hints = crate::builtins::xml::handler_param_hints(name);
    args.iter()
        .enumerate()
        .map(|(index, arg)| {
            let value = lower_xml_handler_setter_arg(ctx, sig, &hints, index, arg);
            if index + 1 < args.len()
                && !sig.is_some_and(|sig| {
                    sig.ref_params.get(index).copied().unwrap_or(false)
                })
            {
                let lowered = lowered_value_from_id(ctx, value);
                root_evaluated_call_argument(ctx, lowered, arg.span).value
            } else {
                value
            }
        })
        .collect()
}

/// Lowers an `xml_set_*_handler()` call written with named arguments: every source is
/// evaluated in SOURCE order with the same per-slot handler typing as the positional path
/// (a closure literal bound to `start_handler:` takes the start-element hints wherever it
/// is written), then the operands are assembled in signature order. A dynamic unpack
/// before the named handlers (`...$args, start_handler: ...`) goes through the shared
/// spread plan with the same per-slot typing; a plan the planner rejects falls back to
/// the generic signature lowering.
pub(super) fn lower_xml_handler_setter_named_args(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let Some(sig) = sig else {
        return lower_args_with_signature(ctx, None, args);
    };
    let call_span = args
        .first()
        .map(|arg| arg.span)
        .unwrap_or_else(crate::span::Span::dummy);
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    let Ok(plan) = crate::types::call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
        sig,
        args,
        call_span,
        regular_param_count,
        false,
        true,
        &assoc_spread_sources(ctx, args),
        ctx.semantic_profile,
    ) else {
        return lower_args_with_signature(ctx, Some(sig), args);
    };
    let hints = crate::builtins::xml::handler_param_hints(name);
    let has_spread_slots = plan.regular_args.iter().any(|arg| {
        matches!(arg, crate::types::call_args::PlannedRegularArg::SpreadElement { .. })
    });
    if plan.has_spread_args() || has_spread_slots {
        let assoc_spread_sources = assoc_spread_sources(ctx, args);
        let mut hinted = |ctx: &mut LoweringContext<'_, '_>, param_idx: usize, expr: &Expr| {
            param_idx
                .checked_sub(1)
                .and_then(|slot| hints.get(slot))
                .and_then(|hint| lower_xml_handler_closure(ctx, expr, hint))
        };
        if let Some(operands) =
            lower_named_args_with_spread_plan_hinted(ctx, sig, &plan, &assoc_spread_sources, &mut hinted)
        {
            return operands;
        }
        // An associative dynamic unpack (`...$named` with string keys) is what the shared
        // spread-plan lowering declines; the plan's normalized form reads each parameter
        // out of the unpacked array by key, in signature order, so the closure literals
        // are still right there for the per-slot typing.
        let normalized = plan.normalized_args();
        if normalized.len() == plan.regular_args.len() {
            return normalized
                .iter()
                .enumerate()
                .map(|(param_idx, arg)| lower_xml_handler_setter_arg(ctx, Some(sig), &hints, param_idx, arg))
                .collect();
        }
        return lower_args_with_signature(ctx, Some(sig), args);
    }
    let mut source_values = Vec::with_capacity(plan.source_args.len());
    for (source_index, source_arg) in plan.source_args.iter().enumerate() {
        // `Regular.expr` is the named argument's value, already unwrapped by the planner.
        let planned = plan
            .source_values
            .iter()
            .find(|source| source.source_index() == source_index)
            .and_then(|source| Some((source.param_idx()?, source.expr())));
        let value = match planned {
            Some((param_idx, expr)) => {
                lower_xml_handler_setter_arg(ctx, Some(sig), &hints, param_idx, expr)
            }
            None => lower_call_source_arg(ctx, source_arg),
        };
        if source_index + 1 < plan.source_args.len()
            && !planned.is_some_and(|(param_idx, _)| {
                sig.ref_params.get(param_idx).copied().unwrap_or(false)
            })
        {
            let lowered = lowered_value_from_id(ctx, value);
            source_values.push(
                root_evaluated_call_argument(ctx, lowered, source_arg.span).value,
            );
        } else {
            source_values.push(value);
        }
    }
    plan.regular_args
        .iter()
        .map(|arg| match arg {
            crate::types::call_args::PlannedRegularArg::Source { source_index, .. } => {
                source_values[*source_index]
            }
            crate::types::call_args::PlannedRegularArg::Default(default) => {
                lower_expr(ctx, default).value
            }
            crate::types::call_args::PlannedRegularArg::SpreadElement { .. } => {
                unreachable!("spread slots fall back to the generic lowering before any source is lowered")
            }
        })
        .collect()
}

/// Lowers one setter operand bound to parameter `param_idx` (0 = `$parser`): a closure
/// literal at a handler slot is typed from that event's hints, anything else lowers
/// through the registry signature.
fn lower_xml_handler_setter_arg(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    hints: &[Vec<PhpType>],
    param_idx: usize,
    arg: &Expr,
) -> crate::ir::ValueId {
    let hint = param_idx.checked_sub(1).and_then(|slot| hints.get(slot));
    if let Some(value) = hint.and_then(|hint| lower_xml_handler_closure(ctx, arg, hint)) {
        return value;
    }
    match sig {
        Some(sig) if param_idx < crate::types::call_args::regular_param_count(sig) => {
            lower_arg_with_signature(ctx, sig, param_idx, arg)
        }
        _ => lower_expr(ctx, arg).value,
    }
}

/// Lowers a closure-literal handler with its unannotated parameters typed from `hint`,
/// after the same substitution the checker hook applied (a bare `array` annotation at an
/// array-hinted slot takes the hint — `crate::builtins::xml::handler_closure_params`), so
/// the closure's signature is the one its body was checked against. Any other handler
/// expression returns `None`.
fn lower_xml_handler_closure(
    ctx: &mut LoweringContext<'_, '_>,
    arg: &Expr,
    hint: &[PhpType],
) -> Option<crate::ir::ValueId> {
    let ExprKind::Closure {
        params,
        variadic,
        variadic_by_ref,
        return_type,
        body,
        captures,
        capture_refs,
        is_static,
        ..
    } = &arg.kind
    else {
        return None;
    };
    let params = crate::builtins::xml::handler_closure_params(params, hint);
    Some(
        lower_closure_with_context(
            ctx,
            &params,
            variadic.as_deref(),
            *variadic_by_ref,
            return_type.as_ref(),
            body,
            captures,
            capture_refs,
            arg,
            hint,
            None,
            None,
            *is_static,
        )
        .value,
    )
}

/// Returns the userland callback name accepted by the current regex runtime helper.
pub(super) fn preg_replace_static_callback(
    ctx: &LoweringContext<'_, '_>,
    callback: &Expr,
) -> Option<String> {
    match &callback.kind {
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            Some(name.as_str().to_string())
        }
        ExprKind::Variable(name) => match ctx.static_callable_local(name)? {
            StaticCallableBinding::UserFunction(function_name) => Some(function_name),
            _ => None,
        },
        _ => None,
    }
}

/// Lowers simple positional `date` operands while stabilizing the format string before timestamp evaluation.
pub(super) fn lower_date_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    if args.len() != 2
        || crate::types::call_args::has_named_args(args, ctx.semantic_profile)
        || args.iter().any(is_spread_arg)
    {
        return lower_args_with_signature(ctx, sig, args);
    }
    let source = lower_expr(ctx, &args[0]);
    // Rooting copies an owned or replaceable format and retires its producer. Only an unrooted
    // format still needs the plain copy; copying an owned one would leak the original.
    let rooted = root_evaluated_call_argument(ctx, source, args[0].span);
    let format = if rooted.value == source.value {
        persist_call_arg_if_string(ctx, source, args[0].span)
    } else {
        rooted
    };
    vec![format.value, lower_expr(ctx, &args[1]).value]
}

/// Roots JSON sources and owns boxed string conversions on normal and exceptional paths.
pub(super) fn lower_json_source_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    if args.is_empty()
        || crate::types::call_args::has_named_args(args, ctx.semantic_profile)
        || args.iter().any(is_spread_arg)
    {
        let mut operands = lower_args_with_signature(ctx, sig, args);
        own_json_source_conversion(ctx, &mut operands, args.first().map(|arg| arg.span));
        return operands;
    }
    let source = lower_expr(ctx, &args[0]);
    let source = root_evaluated_call_argument(ctx, source, args[0].span);
    let source = if source.ir_type == IrType::Str {
        ctx.emit_owned_value(
            Op::StrPersist,
            vec![source.value],
            None,
            PhpType::Str,
            Op::StrPersist.default_effects(),
            Some(args[0].span),
        )
    } else {
        source
    };
    let source = root_evaluated_call_argument(ctx, source, args[0].span);
    let mut operands = Vec::with_capacity(args.len());
    operands.push(source.value);
    for arg in &args[1..] {
        let value = lower_expr(ctx, arg);
        operands.push(root_evaluated_call_argument(ctx, value, arg.span).value);
    }
    if ctx.builtin_source_mode() != crate::source::SourceMode::Internal
        && (ctx.semantic_profile.contains(elephc_semantics::StrictFeature::Coercions)
            || ctx.semantic_profile.contains(elephc_semantics::StrictFeature::Nullability))
    {
        if let Some(sig) = sig { operands = coerce_operands_to_params(ctx, sig, operands); }
    }
    own_json_source_conversion(ctx, &mut operands, Some(args[0].span));
    operands
}

/// Makes a detached Mixed-to-string buffer visible to ordinary call cleanup and unwinding.
fn own_json_source_conversion(
    ctx: &mut LoweringContext<'_, '_>,
    operands: &mut [crate::ir::ValueId],
    span: Option<crate::span::Span>,
) {
    let (Some(source), Some(span)) = (operands.first_mut(), span) else { return; };
    if !matches!(ctx.builder.value_php_type(*source).codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return;
    }
    // Conversion can invoke __toString. All source-order arguments are already evaluated,
    // and their owners remain published if conversion throws before the JSON call starts.
    let string = ctx.emit_owned_value(
        Op::Cast,
        vec![*source],
        Some(Immediate::CastTarget(IrType::Str)),
        PhpType::Str,
        Op::Cast.default_effects(),
        Some(span),
    );
    *source = root_evaluated_call_argument(ctx, string, span).value;
}

/// Emits `StrPersist` for already-string call operands before later arguments can reuse string scratch storage.
pub(super) fn persist_call_arg_if_string(
    ctx: &mut LoweringContext<'_, '_>,
    source: LoweredValue,
    span: crate::span::Span,
) -> LoweredValue {
    if source.ir_type != IrType::Str {
        return source;
    }
    ctx.emit_value(
        Op::StrPersist,
        vec![source.value],
        None,
        PhpType::Str,
        Op::StrPersist.default_effects(),
        Some(span),
    )
}
