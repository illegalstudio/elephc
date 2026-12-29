//! Purpose:
//! Named spread bounds, associative reads, and variadic-tail setup.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Returns a static prefix length only for indexed array literals without nested spreads.
pub(super) fn static_indexed_variadic_prefix_len(prefix_expr: &Expr) -> Option<usize> {
    let ExprKind::ArrayLiteral(items) = &prefix_expr.kind else {
        return None;
    };
    if items.iter().any(|item| matches!(item.kind, ExprKind::Spread(_))) {
        return None;
    }
    Some(items.len())
}

/// Builds a variadic tail hash from static spread overflow plus later named variadics.
#[allow(clippy::too_many_arguments)]
pub(super) fn lower_named_spread_static_variadic_tail_hash(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    prefix_temp: &Expr,
    prefix_len: usize,
    regular_param_count: usize,
    plan: &crate::types::call_args::CallArgPlan,
    source_values: &[Option<crate::ir::ValueId>],
    first_named_pos: usize,
    span: crate::span::Span,
) -> LoweredValue {
    let value_ty = variadic_tail_value_type(sig);
    let prefix_tail_len = prefix_len.saturating_sub(regular_param_count);
    let named_tail_len = plan
        .source_values
        .iter()
        .filter(|source| source.source_index() >= first_named_pos && source.param_idx().is_none())
        .count();
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(value_ty.clone()),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity((prefix_tail_len + named_tail_len) as u32)),
        hash_ty,
        Op::HashNew.default_effects(),
        Some(span),
    );
    let array_ty = PhpType::Array(Box::new(value_ty.clone()));
    let mut next_positional_key = 0usize;
    for prefix_idx in regular_param_count..prefix_len {
        let key = emit_i64_at_span(ctx, next_positional_key as i64, span);
        next_positional_key += 1;
        let expr = spread_element_expr_for_ir(prefix_temp, prefix_idx, None, false, span);
        let value = lower_expr(ctx, &expr);
        let value = coerce_variadic_tail_value(ctx, value, &array_ty, span);
        ctx.emit_void(
            Op::HashSet,
            vec![hash.value, key.value, value.value],
            None,
            Op::HashSet.default_effects(),
            Some(span),
        );
    }
    for source in &plan.source_values {
        if source.source_index() < first_named_pos || source.param_idx().is_some() {
            continue;
        }
        let key = if let Some(key) = source.key() {
            lower_string_literal(ctx, key, source.expr())
        } else {
            let key = emit_i64_at_span(ctx, next_positional_key as i64, source.expr().span);
            next_positional_key += 1;
            key
        };
        let value = source_values[source.source_index()]
            .expect("named spread variadic source was not evaluated");
        let value = lowered_value_from_id(ctx, value);
        let value = coerce_variadic_tail_value(ctx, value, &array_ty, source.expr().span);
        ctx.emit_void(
            Op::HashSet,
            vec![hash.value, key.value, value.value],
            None,
            Op::HashSet.default_effects(),
            Some(source.expr().span),
        );
    }
    hash
}

/// Emits named-after-spread min/max checks against the already materialized prefix temp.
pub(super) fn emit_named_spread_bounds_guard(
    ctx: &mut LoweringContext<'_, '_>,
    spread: crate::ir::ValueId,
    check: &crate::types::call_args::SpreadBoundsCheck,
    span: crate::span::Span,
) {
    if check.min_len == 0 && check.max_len.is_none() {
        return;
    }
    let len = lower_spread_length(ctx, spread, span);
    emit_named_spread_min_len_guard(ctx, len.value, check.min_len, span);
    emit_named_spread_max_len_guard(
        ctx,
        len.value,
        check.max_len,
        check.max_len_param_name.as_deref(),
        span,
    );
}

/// Emits the underflow branch for a named-after-spread bounds check.
pub(super) fn emit_named_spread_min_len_guard(
    ctx: &mut LoweringContext<'_, '_>,
    len: crate::ir::ValueId,
    min_len: usize,
    span: crate::span::Span,
) {
    if min_len == 0 {
        return;
    }
    let min = emit_i64_at_span(ctx, min_len as i64, span);
    let has_required_args = ctx.emit_value(
        Op::ICmp,
        vec![len, min.value],
        Some(Immediate::CmpPredicate(CmpPredicate::Sge)),
        PhpType::Bool,
        Op::ICmp.default_effects(),
        Some(span),
    );
    let ok = ctx.builder.create_named_block("call.named_spread.min.ok", Vec::new());
    let fatal = ctx.builder.create_named_block("call.named_spread.min.fatal", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: has_required_args.value,
        then_target: ok,
        then_args: Vec::new(),
        else_target: fatal,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(fatal);
    let message = ctx.intern_string("Fatal error: named argument spread length mismatch\n");
    ctx.builder.terminate(Terminator::Fatal { message });

    ctx.builder.position_at_end(ok);
}

/// Emits the overflow branch for a named-after-spread bounds check.
pub(super) fn emit_named_spread_max_len_guard(
    ctx: &mut LoweringContext<'_, '_>,
    len: crate::ir::ValueId,
    max_len: Option<usize>,
    param_name: Option<&str>,
    span: crate::span::Span,
) {
    let Some(max_len) = max_len else {
        return;
    };
    let max = emit_i64_at_span(ctx, max_len as i64, span);
    let within_bound = ctx.emit_value(
        Op::ICmp,
        vec![len, max.value],
        Some(Immediate::CmpPredicate(CmpPredicate::Sle)),
        PhpType::Bool,
        Op::ICmp.default_effects(),
        Some(span),
    );
    let ok = ctx.builder.create_named_block("call.named_spread.max.ok", Vec::new());
    let fatal = ctx.builder.create_named_block("call.named_spread.max.fatal", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: within_bound.value,
        then_target: ok,
        then_args: Vec::new(),
        else_target: fatal,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(fatal);
    let message = if let Some(param_name) = param_name {
        format!(
            "Fatal error: Named parameter ${} overwrites previous argument\n",
            param_name
        )
    } else {
        "Fatal error: named argument spread length mismatch\n".to_string()
    };
    let message = ctx.intern_string(&message);
    ctx.builder.terminate(Terminator::Fatal { message });

    ctx.builder.position_at_end(ok);
}

/// Lowers a single associative spread as named parameter reads by key.
pub(super) fn lower_assoc_spread_only_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> Option<Vec<crate::ir::ValueId>> {
    let [arg] = args else {
        return None;
    };
    let ExprKind::Spread(inner) = &arg.kind else {
        return None;
    };
    // A by-reference callee skips the runtime spread binder, so any array-typed source (not
    // only associative ones) must be read parameter by parameter here.
    let by_ref = sig.ref_params.iter().any(|by_ref| *by_ref);
    if sig.variadic.is_some()
        || !(is_assoc_spread_source(ctx, inner) || (by_ref && is_array_spread_source(ctx, inner)))
    {
        return None;
    }
    let spread = lower_expr(ctx, inner);
    let spread = root_evaluated_call_argument(ctx, spread, inner.span);
    let spread_type = ctx.builder.value_php_type(spread.value);
    let temp_name = ctx.declare_hidden_temp(spread_type.clone());
    store_value_into_temp(ctx, &temp_name, spread_type, spread, arg.span);
    let spread_expr = Expr::new(ExprKind::Variable(temp_name.clone()), inner.span);
    let mut operands = Vec::with_capacity(sig.params.len());
    for (idx, (param_name, _)) in sig.params.iter().enumerate() {
        let default = sig.defaults.get(idx).and_then(|default| default.as_ref());
        if by_ref && default.is_none() && idx < crate::types::call_args::required_param_count(sig) {
            // A required parameter with no key in the spread must throw ArgumentCountError
            // before the constructor runs, not bind null.
            let present = lower_expr(ctx, &Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(Expr::new(
                        ExprKind::FunctionCall {
                            name: Name::unqualified("array_key_exists"),
                            args: vec![
                                Expr::new(ExprKind::StringLiteral(param_name.to_string()), arg.span),
                                spread_expr.clone(),
                            ],
                        },
                        arg.span,
                    )),
                    op: BinOp::Or,
                    right: Box::new(Expr::new(
                        ExprKind::FunctionCall {
                            name: Name::unqualified("array_key_exists"),
                            args: vec![
                                Expr::new(ExprKind::IntLiteral(idx as i64), arg.span),
                                int_keyed_values_expr(&spread_expr, arg.span),
                            ],
                        },
                        arg.span,
                    )),
                },
                arg.span,
            ));
            let required = crate::types::call_args::required_param_count(sig);
            let message = match ctx.call_description.clone() {
                Some(callee) => format!(
                    "Too few arguments to function {callee}(), {idx} passed and exactly {required} expected"
                ),
                None => "Too few arguments for unpacked call".to_string(),
            };
            super::array_push_spread::require(ctx, present, "ArgumentCountError", &message, true, arg.span);
        }
        let param_expr = assoc_spread_param_expr(&spread_expr, idx, param_name, default, arg.span);
        if by_ref {
            // A by-reference parameter reads the spread through a ternary of reads, whose
            // merged type (e.g. a scalar union with the default) has no supported writeback
            // shape: stage it through a boxed Mixed cell, like an omitted default.
            let temp = ctx.declare_synthetic_php_local(PhpType::Mixed);
            let value = lower_expr(ctx, &param_expr);
            let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(arg.span));
            store_value_into_temp(ctx, &temp, PhpType::Mixed, boxed, arg.span);
            let variable = Expr::new(ExprKind::Variable(temp), arg.span);
            operands.push(lower_arg_with_signature(ctx, sig, idx, &variable));
        } else {
            operands.push(lower_arg_with_signature(ctx, sig, idx, &param_expr));
        }
    }
    Some(operands)
}

/// Builds `array_values(array_filter($spread, 'is_int', ARRAY_FILTER_USE_KEY))`: the spread's
/// integer-keyed entries in iteration order, which are the only ones unpacking binds positionally.
fn int_keyed_values_expr(spread_expr: &Expr, span: crate::span::Span) -> Expr {
    Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("array_values"),
            args: vec![Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified("array_filter"),
                    args: vec![
                        spread_expr.clone(),
                        Expr::new(ExprKind::StringLiteral("is_int".to_string()), span),
                        Expr::new(
                            ExprKind::ConstRef(Name::unqualified("ARRAY_FILTER_USE_KEY")),
                            span,
                        ),
                    ],
                },
                span,
            )],
        },
        span,
    )
}

/// Returns true for spread sources whose entries can feed per-parameter reads (any array shape).
fn is_array_spread_source(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(name) => matches!(
            ctx.local_types.get(name),
            Some(PhpType::AssocArray { .. } | PhpType::Array(_))
        ),
        ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_) | ExprKind::ArrayLiteralMixed(_) => {
            true
        }
        _ => matches!(
            infer_expr_type_syntactic(expr),
            PhpType::AssocArray { .. } | PhpType::Array(_)
        ),
    }
}



/// Builds an expression that reads one parameter from a mixed (assoc-or-indexed) spread.
///
/// PHP binds a spread's string keys to the matching named parameters and its integer-keyed
/// entries to positional parameters in iteration order (string keys never fill a positional
/// slot), so a parameter is read by name first and falls back to its positional rank among the
/// integer-keyed entries (`array_values(array_filter($spread, 'is_int', ARRAY_FILTER_USE_KEY))[index]`)
/// when the name is absent — previously only the name was read, which lost positional entries
/// of a mixed array (issue #3240 follow-up: a by-reference constructor parameter takes this path).
pub(super) fn assoc_spread_param_expr(
    spread_expr: &Expr,
    param_index: usize,
    param_name: &str,
    default: Option<&Expr>,
    span: crate::span::Span,
) -> Expr {
    let key = Expr::new(ExprKind::StringLiteral(param_name.to_string()), span);
    let access = Expr::new(
        ExprKind::ArrayAccess {
            array: Box::new(spread_expr.clone()),
            index: Box::new(key.clone()),
        },
        span,
    );
    // The param_index-th positional entry of the spread, if the spread is that long. Unpacking
    // binds only the integer-keyed entries positionally, in iteration order — string-keyed
    // entries never fill a positional slot — so filter on the key type before renumbering.
    let positional = Expr::new(
        ExprKind::ArrayAccess {
            array: Box::new(int_keyed_values_expr(spread_expr, span)),
            index: Box::new(Expr::new(
                ExprKind::IntLiteral(param_index as i64),
                span,
            )),
        },
        span,
    );
    let positional_exists = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("array_key_exists"),
            args: vec![
                Expr::new(ExprKind::IntLiteral(param_index as i64), span),
                int_keyed_values_expr(spread_expr, span),
            ],
        },
        span,
    );
    let by_name = Expr::new(
        ExprKind::Ternary {
            condition: Box::new(Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified("array_key_exists"),
                    args: vec![key, spread_expr.clone()],
                },
                span,
            )),
            then_expr: Box::new(access),
            else_expr: Box::new(Expr::new(
                ExprKind::Ternary {
                    condition: Box::new(positional_exists),
                    then_expr: Box::new(positional),
                    else_expr: Box::new(match default {
                        Some(default) => default.clone(),
                        None => Expr::new(ExprKind::Null, span),
                    }),
                },
                span,
            )),
        },
        span,
    );
    by_name
}

/// Builds an expression that reads one materialized spread element from a hidden temp.
pub(super) fn spread_element_expr_for_ir(
    spread_expr: &Expr,
    element_idx: usize,
    param_name: Option<&str>,
    prefer_named_key: bool,
    span: crate::span::Span,
) -> Expr {
    let index = if prefer_named_key {
        param_name
            .map(|name| Expr::new(ExprKind::StringLiteral(name.to_string()), span))
            .unwrap_or_else(|| Expr::new(ExprKind::IntLiteral(element_idx as i64), span))
    } else {
        Expr::new(ExprKind::IntLiteral(element_idx as i64), span)
    };
    Expr::new(
        ExprKind::ArrayAccess {
            array: Box::new(spread_expr.clone()),
            index: Box::new(index),
        },
        span,
    )
}

/// Builds an expression that falls back to a default when a spread element is absent.
pub(super) fn spread_element_or_default_expr_for_ir(
    spread_expr: &Expr,
    element_idx: usize,
    param_name: Option<&str>,
    prefer_named_key: bool,
    default_expr: Expr,
    span: crate::span::Span,
) -> Expr {
    let condition = if prefer_named_key {
        if let Some(param_name) = param_name {
            Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified("array_key_exists"),
                    args: vec![
                        Expr::new(ExprKind::StringLiteral(param_name.to_string()), span),
                        spread_expr.clone(),
                    ],
                },
                span,
            )
        } else {
            spread_len_gt_expr_for_ir(spread_expr, element_idx, span)
        }
    } else {
        spread_len_gt_expr_for_ir(spread_expr, element_idx, span)
    };
    Expr::new(
        ExprKind::Ternary {
            condition: Box::new(condition),
            then_expr: Box::new(spread_element_expr_for_ir(
                spread_expr,
                element_idx,
                param_name,
                prefer_named_key,
                span,
            )),
            else_expr: Box::new(default_expr),
        },
        span,
    )
}

/// Builds `count($spread) > element_idx` for optional spread-slot defaults.
pub(super) fn spread_len_gt_expr_for_ir(
    spread_expr: &Expr,
    element_idx: usize,
    span: crate::span::Span,
) -> Expr {
    Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified("count"),
                    args: vec![spread_expr.clone()],
                },
                span,
            )),
            op: BinOp::Gt,
            right: Box::new(Expr::new(ExprKind::IntLiteral(element_idx as i64), span)),
        },
        span,
    )
}

/// Marks spread arguments whose source is known to be an associative array.
pub(super) fn assoc_spread_sources(ctx: &LoweringContext<'_, '_>, args: &[Expr]) -> Vec<bool> {
    crate::types::call_args::expand_static_assoc_spread_args(args)
        .iter()
        .map(|arg| match &arg.kind {
            ExprKind::Spread(inner) => is_assoc_spread_source(ctx, inner),
            _ => false,
        })
        .collect()
}

/// Returns true when a spread expression should feed named parameters by key.
pub(super) fn is_assoc_spread_source(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(name) => matches!(ctx.local_types.get(name), Some(PhpType::AssocArray { .. })),
        ExprKind::ArrayLiteralAssoc(_) | ExprKind::ArrayLiteralMixed(_) => true,
        _ => matches!(infer_expr_type_syntactic(expr), PhpType::AssocArray { .. }),
    }
}
