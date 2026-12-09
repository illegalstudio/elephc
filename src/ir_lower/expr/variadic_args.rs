//! Purpose:
//! Variadic containers and static call-spread expansion.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;
use crate::names::NameKind;

/// Lowers one source call argument, unwrapping named syntax while preserving source position.
pub(super) fn lower_call_source_arg(ctx: &mut LoweringContext<'_, '_>, arg: &Expr) -> crate::ir::ValueId {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => lower_expr(ctx, value).value,
        _ => lower_expr(ctx, arg).value,
    }
}

/// Builds the variadic tail array for a named-argument call plan.
pub(super) fn lower_named_variadic_tail_array(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    tail: &[crate::types::call_args::PlannedSourceValue],
    source_values: &[crate::ir::ValueId],
) -> LoweredValue {
    if tail.iter().any(|source| source.key().is_some()) {
        return lower_named_variadic_tail_hash(ctx, sig, tail, source_values);
    }
    let span = tail
        .first()
        .map(|arg| arg.expr().span)
        .unwrap_or_else(crate::span::Span::dummy);
    let count_metadata = crate::func_args::sig_collects_optional_arg_count(sig);
    let variadic_count = tail.iter().filter(|source| source.param_idx().is_none()).count()
        + usize::from(count_metadata);
    let array_ty = variadic_array_type(sig);
    let array = ctx.emit_value(
        Op::ArrayNew,
        Vec::new(),
        Some(Immediate::Capacity(variadic_count as u32)),
        array_ty.clone(),
        Op::ArrayNew.default_effects(),
        Some(span),
    );
    let elem_ty = indexed_array_literal_element_type(&array_ty);
    let by_ref_variadic = variadic_param_is_by_ref(sig);
    if count_metadata {
        let actual_count = named_plan_actual_arg_count(tail);
        push_func_args_count(ctx, array.value, &array_ty, &elem_ty, actual_count, span);
    }
    for source in tail {
        if source.param_idx().is_some() {
            continue;
        }
        let value = lower_variadic_tail_source_value(
            ctx,
            source.expr(),
            by_ref_variadic,
            Some(source_values[source.source_index()]),
            &array_ty,
        );
        ctx.emit_void(
            Op::ArrayPush,
            vec![array.value, value.value],
            None,
            Op::ArrayPush.default_effects(),
            Some(source.expr().span),
        );
        crate::ir_lower::stmt::release_indexed_array_write_operand(
            ctx,
            elem_ty.as_ref(),
            value,
            source.expr().span,
        );
    }
    array
}

/// Builds an associative variadic tail when unknown named args must keep string keys.
pub(super) fn lower_named_variadic_tail_hash(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    tail: &[crate::types::call_args::PlannedSourceValue],
    source_values: &[crate::ir::ValueId],
) -> LoweredValue {
    let span = tail
        .first()
        .map(|arg| arg.expr().span)
        .unwrap_or_else(crate::span::Span::dummy);
    let value_ty = variadic_tail_value_type(sig);
    let variadic_count = tail.iter().filter(|source| source.param_idx().is_none()).count();
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(value_ty.clone()),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(variadic_count as u32)),
        hash_ty,
        Op::HashNew.default_effects(),
        Some(span),
    );
    let mut next_positional_key = 0usize;
    let by_ref_variadic = variadic_param_is_by_ref(sig);
    for source in tail {
        if source.param_idx().is_some() {
            continue;
        }
        let key = if let Some(key) = source.key() {
            lower_string_literal(ctx, key, source.expr())
        } else {
            let key = emit_i64_at_span(ctx, next_positional_key as i64, source.expr().span);
            next_positional_key += 1;
            key
        };
        let value = lower_variadic_tail_source_value(
            ctx,
            source.expr(),
            by_ref_variadic,
            Some(source_values[source.source_index()]),
            &PhpType::Array(Box::new(value_ty.clone())),
        );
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

/// Rebuilds lowering metadata for an already emitted value.
pub(super) fn lowered_value_from_id(
    ctx: &LoweringContext<'_, '_>,
    value: crate::ir::ValueId,
) -> LoweredValue {
    LoweredValue {
        value,
        ir_type: ctx.builder.value_type(value),
    }
}

/// Lowers the operands a hand-built call to a user callable still owes after its regular
/// operands: the hidden argument count and the (empty) variadic collector.
///
/// A callee that reads `func_get_args()` (every method once the interpreter is linked) carries a
/// trailing hidden collector parameter. The ordinary call lowering fills it through
/// `lower_omitted_defaults_and_tail`; a call emitted directly as an EIR instruction (for example
/// the CData field-view of a by-reference return) must append the same operands or the backend
/// refuses it with an operand/parameter count mismatch.
pub(crate) fn lower_omitted_variadic_operands(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    positional_count: usize,
) -> Vec<crate::ir::ValueId> {
    let mut operands = Vec::new();
    if sig.variadic.is_some() {
        if crate::func_args::sig_has_hidden_argc_param(sig) {
            operands.push(emit_i64_at_span(ctx, positional_count as i64, crate::span::Span::dummy()).value);
        }
        operands.push(lower_variadic_tail_array(ctx, sig, &[], positional_count).value);
    }
    operands
}

/// Lowers the synthetic variadic tail array using the variadic parameter's storage type.
pub(super) fn lower_variadic_tail_array(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    tail: &[Expr],
    actual_count: usize,
) -> LoweredValue {
    let span = tail
        .first()
        .map(|arg| arg.span)
        .unwrap_or_else(crate::span::Span::dummy);
    let array_ty = variadic_array_type(sig);
    // `collect(...$hash)` into `function collect(...$args)`: a string key of the spread binds as a
    // named extra, so `$args` keeps it. The checker types such a variadic slot `iterable` (it may
    // hold a list or a hash); every source is evaluated first, in order, and the tail is built as
    // a hash when any of them is keyed, exactly like an array literal that spreads one.
    let mut prelowered: Option<Vec<SpreadItem>> = None;
    if variadic_param_is_iterable(sig)
        && !variadic_param_is_by_ref(sig)
        && tail.iter().any(is_spread_arg)
    {
        let mut lowered = Vec::with_capacity(tail.len());
        let mut any_keyed = false;
        for item in tail {
            if let ExprKind::Spread(inner) = &item.kind {
                let source = lower_expr(ctx, inner);
                // A bare `array` declaration (`array<mixed>`), a `mixed` and a union may hold a
                // hash at run time as well, so they take the keyed builder like an iterable.
                any_keyed |= match ctx.builder.value_php_type(source.value).codegen_repr() {
                    PhpType::AssocArray { .. } | PhpType::Iterable | PhpType::Mixed | PhpType::Union(_) => true,
                    PhpType::Array(element) => element.codegen_repr() == PhpType::Mixed,
                    _ => false,
                };
                lowered.push(SpreadItem::Spread(source));
            } else {
                let value = lower_array_reference_or_value(ctx, item);
                lowered.push(SpreadItem::Element(value));
            }
        }
        if any_keyed {
            let entries: Vec<(crate::span::Span, SpreadItem)> =
                tail.iter().map(|item| item.span).zip(lowered).collect();
            return lower_unpack_walk_variadic_tail(ctx, entries, span);
        }
        prelowered = Some(lowered);
    }
    let array = ctx.emit_value(
        Op::ArrayNew,
        Vec::new(),
        Some(Immediate::Capacity(
            (tail.len()
                + usize::from(crate::func_args::sig_collects_optional_arg_count(sig)))
                as u32,
        )),
        array_ty.clone(),
        Op::ArrayNew.default_effects(),
        Some(span),
    );
    let elem_ty = indexed_array_literal_element_type(&array_ty);
    let by_ref_variadic = variadic_param_is_by_ref(sig);
    if crate::func_args::sig_collects_optional_arg_count(sig) {
        push_func_args_count(
            ctx,
            array.value,
            &array_ty,
            &elem_ty,
            actual_count,
            span,
        );
    }
    for (index, item) in tail.iter().enumerate() {
        // `f($fixed, $extra, ...$rest)`: the spread's elements join the variadic after the plain
        // extras. The generic path handed every source argument over as one operand each, so the
        // call reached codegen with more operands than parameters and the build failed --
        // polyfill-mbstring's `mb_convert_variables()` forwarding `$var, ...$vars` is this shape.
        let lowered_item = prelowered.as_ref().map(|items| &items[index]);
        if let ExprKind::Spread(inner) = &item.kind {
            let source = match lowered_item {
                Some(SpreadItem::Spread(source)) => *source,
                _ => lower_expr(ctx, inner),
            };
            lower_indexed_array_spread_into_array(ctx, array, source, elem_ty.as_ref(), item.span);
            continue;
        }
        let prelowered_value = match lowered_item {
            Some(SpreadItem::Element(value)) => Some(value.value),
            _ => None,
        };
        let value = lower_variadic_tail_source_value(
            ctx,
            item,
            by_ref_variadic,
            prelowered_value,
            &array_ty,
        );
        ctx.emit_void(
            Op::ArrayPush,
            vec![array.value, value.value],
            None,
            Op::ArrayPush.default_effects(),
            Some(item.span),
        );
        crate::ir_lower::stmt::release_indexed_array_write_operand(ctx, elem_ty.as_ref(), value, item.span);
    }
    array
}

/// Computes the PHP positional count represented by a named call plan.
pub(super) fn named_plan_actual_arg_count(
    sources: &[crate::types::call_args::PlannedSourceValue],
) -> usize {
    let regular = sources
        .iter()
        .filter_map(|source| source.param_idx().map(|index| index + 1))
        .max()
        .unwrap_or(0);
    let surplus = sources
        .iter()
        .filter(|source| source.param_idx().is_none() && source.key().is_none())
        .count();
    regular + surplus
}

/// Appends the actual argument count as the first boxed Mixed collector element.
pub(crate) fn push_func_args_count(
    ctx: &mut LoweringContext<'_, '_>,
    array: crate::ir::ValueId,
    array_ty: &PhpType,
    elem_ty: &Option<PhpType>,
    actual_count: usize,
    span: crate::span::Span,
) {
    let count = emit_i64_at_span(ctx, actual_count as i64, span);
    let count = coerce_variadic_tail_value(ctx, count, array_ty, span);
    ctx.emit_void(
        Op::ArrayPush,
        vec![array, count.value],
        None,
        Op::ArrayPush.default_effects(),
        Some(span),
    );
    crate::ir_lower::stmt::release_indexed_array_write_operand(
        ctx,
        elem_ty.as_ref(),
        count,
        span,
    );
}

/// Lowers one value stored into a variadic tail container.
pub(super) fn lower_variadic_tail_source_value(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
    by_ref_variadic: bool,
    prelowered: Option<crate::ir::ValueId>,
    array_ty: &PhpType,
) -> LoweredValue {
    // `f(...[&$x, &$y])`: the planner expands a literal unpack into its items, so a `&$x` item
    // arrives here as the bare array-reference node. It IS the reference the call transports;
    // a by-value collector reads the variable it names.
    if let ExprKind::ArrayReference(inner) = &expr.kind {
        return lower_variadic_tail_source_value(ctx, inner, by_ref_variadic, prelowered, array_ty);
    }
    if by_ref_variadic {
        if let Some(value) = prelowered {
            return lowered_value_from_id(ctx, value);
        }
        if is_native_selection_reference_argument(ctx, expr) {
            let alias = stage_native_selection_reference(ctx, expr);
            return lower_invoker_ref_variadic_arg_marker(ctx, &alias, expr.span);
        }
        // A property the checker promoted to a reference property is not rewritten through a
        // temporary (`ref_place_args` leaves it to its own cell), so the collector transports
        // an alias of that cell exactly as the fixed by-reference parameters do. Without it the
        // value was pushed by copy and the callee's write never reached the property.
        if matches!(
            expr.kind,
            ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. }
        ) && super::call_arg_coercion::property_cell_serves_param(ctx, expr, &PhpType::Mixed)
        {
            let alias = crate::names::generated_local_name(&format!(
                "by_ref_variadic_property_arg_{}_{}",
                expr.span.line, expr.span.col
            ));
            crate::ir_lower::expr::property_access::lower_ref_assign_property(
                ctx, &alias, expr, expr.span,
            );
            return lower_invoker_ref_variadic_arg_marker(ctx, &alias, expr.span);
        }
        // An array element binds by reference like `$alias = &$items['k']`; the collector then
        // transports the alias, so the callee's write reaches the element.
        if matches!(expr.kind, ExprKind::ArrayAccess { .. }) {
            let alias = crate::names::generated_local_name(&format!(
                "by_ref_variadic_element_arg_{}_{}",
                expr.span.line, expr.span.col
            ));
            crate::ir_lower::expr::property_access::lower_ref_assign_array_elem(
                ctx, &alias, expr, expr.span,
            );
            return lower_invoker_ref_variadic_arg_marker(ctx, &alias, expr.span);
        }
        if let ExprKind::Variable(name) = &expr.kind {
            if ctx.boxed_reference_promotion_is_authorized(name, expr.span)
                && !ctx.is_ref_bound_local(name)
                && ctx.local_is_promotable_to_ref_cell(name)
            {
                ctx.promote_local_mixed_ref_cell(name, Some(expr.span));
            }
            return lower_invoker_ref_variadic_arg_marker(ctx, name, expr.span);
        }
        // A property by-reference rewrite stages `$temp = <place>` as the argument so the
        // read happens at this argument's source position. Execute it, then mark the hidden
        // local as the reference the collector transports.
        if let ExprKind::Assignment { target, .. } = &expr.kind {
            if let ExprKind::Variable(name) = &target.kind {
                if name.starts_with(crate::names::SYNTHETIC_PLACE_LOCAL_STEM) {
                    let assigned = lower_expr(ctx, expr);
                    if ctx.value_is_owning_temporary(assigned) {
                        crate::ir_lower::ownership::release_if_owned(ctx, assigned, Some(expr.span));
                    }
                    return lower_invoker_ref_variadic_arg_marker(ctx, name, expr.span);
                }
            }
        }
    }
    let value = prelowered
        .map(|value| lowered_value_from_id(ctx, value))
        .unwrap_or_else(|| lower_expr(ctx, expr));
    coerce_variadic_tail_value(ctx, value, array_ty, expr.span)
}

/// Returns whether the synthetic variadic parameter slot is by-reference.
pub(super) fn variadic_param_is_by_ref(sig: &FunctionSig) -> bool {
    let Some(variadic_name) = sig.variadic.as_ref() else {
        return false;
    };
    sig.params
        .iter()
        .position(|(name, _)| name == variadic_name)
        .and_then(|index| sig.ref_params.get(index))
        .copied()
        .unwrap_or(false)
}

/// Returns whether the checker typed the variadic slot `iterable`: its storage may be a list or
/// a hash, because a named argument or a keyed spread can reach it.
pub(super) fn variadic_param_is_iterable(sig: &FunctionSig) -> bool {
    let Some(variadic_name) = sig.variadic.as_ref() else {
        return false;
    };
    sig.params
        .iter()
        .find(|(name, _)| name == variadic_name)
        .is_some_and(|(_, ty)| matches!(ty, PhpType::Iterable))
}

/// Returns the element type expected inside a variadic tail container.
pub(super) fn variadic_tail_value_type(sig: &FunctionSig) -> PhpType {
    if variadic_param_is_by_ref(sig) {
        return PhpType::Mixed;
    }
    let Some(variadic_name) = sig.variadic.as_ref() else {
        return PhpType::Mixed;
    };
    sig.params
        .iter()
        .find(|(name, _)| name == variadic_name)
        .map(|(_, ty)| match ty.codegen_repr() {
            PhpType::Array(elem_ty) => variadic_container_element_type(*elem_ty),
            other => variadic_container_element_type(other),
        })
        .unwrap_or(PhpType::Mixed)
}

/// Returns the runtime array type used for a variadic parameter slot.
pub(super) fn variadic_array_type(sig: &FunctionSig) -> PhpType {
    if variadic_param_is_by_ref(sig) {
        return PhpType::Array(Box::new(PhpType::Mixed));
    }
    let Some(variadic_name) = sig.variadic.as_ref() else {
        return PhpType::Array(Box::new(PhpType::Mixed));
    };
    sig.params
        .iter()
        .find(|(name, _)| name == variadic_name)
        .map(|(_, ty)| match ty.codegen_repr() {
            PhpType::Array(elem_ty) => {
                PhpType::Array(Box::new(variadic_container_element_type(*elem_ty)))
            }
            other => PhpType::Array(Box::new(variadic_container_element_type(other))),
        })
        .unwrap_or_else(|| PhpType::Array(Box::new(PhpType::Mixed)))
}

/// Maps checker-only variadic container markers to their stored element type.
pub(super) fn variadic_container_element_type(ty: PhpType) -> PhpType {
    if matches!(ty, PhpType::Iterable) {
        PhpType::Mixed
    } else {
        ty
    }
}

/// Converts a variadic tail value to its collector's element storage: a list becomes the hash
/// a declared `array<K, V>` element is compiled for, a value the declared parameter type coerces
/// (scalar casts) is coerced first, and any value is boxed for `array<mixed>`.
pub(super) fn coerce_variadic_tail_value(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    array_ty: &PhpType,
    span: crate::span::Span,
) -> LoweredValue {
    let PhpType::Array(elem_ty) = array_ty else {
        return value;
    };
    if let Some(hash_ty) = crate::types::packed_argument_hash_storage(
        &elem_ty,
        &ctx.builder.value_php_type(value.value),
    ) {
        // A list collected by `array<K, V> ...$xs` is rebuilt as the hash the callee reads.
        // `ArrayToHash` consumes one owner, so the source lends it a reference of its own and
        // an owning temporary is then released like any other consumed operand.
        let source = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
        let converted = ctx.emit_value(
            Op::ArrayToHash,
            vec![source.value],
            None,
            hash_ty,
            Op::ArrayToHash.default_effects(),
            Some(span),
        );
        if ctx.value_is_owning_temporary(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        }
        return converted;
    }
    let source_ty = ctx.builder.value_php_type(value.value).codegen_repr();
    if !param_accepts_object_without_string_coercion(ctx, elem_ty, &source_ty) {
        if let Some(cast) = crate::types::param_binding::scalar_param_cast(elem_ty, &source_ty) {
            return apply_scalar_param_cast(ctx, cast, value, elem_ty, Some(span));
        }
    }
    if elem_ty.codegen_repr() != PhpType::Mixed {
        return value;
    }
    if ctx.builder.value_php_type(value.value).codegen_repr() == PhpType::Mixed {
        return value;
    }
    ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span))
}

/// Returns true when a call argument uses unpacking syntax.
pub(super) fn is_spread_arg(arg: &Expr) -> bool {
    matches!(arg.kind, ExprKind::Spread(_))
}

/// Returns true when a call contains any static spread that EIR can flatten before lowering.
pub(super) fn has_static_call_spread_args(args: &[Expr]) -> bool {
    has_static_indexed_spread_args(args) || has_static_assoc_spread_args(args)
}

/// Returns true when a call contains an indexed-array spread that EIR can flatten statically.
pub(super) fn has_static_indexed_spread_args(args: &[Expr]) -> bool {
    args.iter().any(|arg| match &arg.kind {
        ExprKind::Spread(inner) => matches!(inner.kind, ExprKind::ArrayLiteral(_)),
        _ => false,
    })
}

/// Returns true when a call contains an associative-array spread literal that can be flattened.
pub(super) fn has_static_assoc_spread_args(args: &[Expr]) -> bool {
    args.iter().any(|arg| match &arg.kind {
        ExprKind::Spread(inner) => matches!(inner.kind, ExprKind::ArrayLiteralAssoc(_)),
        _ => false,
    })
}

/// Flattens every statically-known call spread before EIR operand materialization.
pub(super) fn expand_static_call_spread_args(args: &[Expr]) -> Vec<Expr> {
    let assoc_expanded = crate::types::call_args::expand_static_assoc_spread_args(args);
    expand_static_indexed_spread_args(&assoc_expanded)
}

/// Flattens static indexed array spreads into positional call arguments.
pub(super) fn expand_static_indexed_spread_args(args: &[Expr]) -> Vec<Expr> {
    let mut expanded = Vec::new();
    for arg in args {
        match &arg.kind {
            ExprKind::Spread(inner) => {
                if let ExprKind::ArrayLiteral(items) = &inner.kind {
                    expanded.extend(items.iter().map(|value| {
                        Expr::new(value.kind.clone(), arg.span)
                    }));
                } else {
                    expanded.push(arg.clone());
                }
            }
            _ => expanded.push(arg.clone()),
        }
    }
    expanded
}

/// Builds a keyed variadic tail through the call's own unpack walk, not the array literal's.
///
/// A positional entry after a named one is php's "Cannot use positional argument after named
/// argument during unpacking" Error, and a repeated name is "Named parameter overwrites".
pub(super) fn lower_unpack_walk_variadic_tail(
    ctx: &mut LoweringContext<'_, '_>,
    entries: Vec<(crate::span::Span, SpreadItem)>,
    span: crate::span::Span,
) -> LoweredValue {
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(entries.len() as u32)),
        hash_ty.clone(),
        Op::HashNew.default_effects(),
        Some(span),
    );
    let owner = publish_constructed_container(ctx, hash, span);
    let state = begin_descriptor_unpack(ctx, owner, hash_ty.clone(), span);
    let source_count = entries.len();
    for (item_span, entry) in entries {
        // Only a name from the SAME source rejects a positional entry; an element here is a
        // separate literal source the planner already expanded, so it never follows a name.
        reset_descriptor_unpack_named(ctx, &state, item_span);
        match entry {
            SpreadItem::Spread(source) => {
                lower_descriptor_unpack_source(ctx, &state, source, item_span, None, 0);
            }
            SpreadItem::Element(value) => {
                bind_descriptor_unpack_positional(ctx, &state, value, None, item_span);
            }
        }
    }
    let walked = take_published_container(ctx, owner, hash_ty.clone(), span);
    if source_count < 2 {
        return walked;
    }
    // php collects every positional entry of all the unpacked sources ahead of the named ones
    // (`h(...['a' => 1], ...[2])` gives `[2, 'a' => 1]`): the integer keys renumbered from zero,
    // then the names. The union of the two disjoint key sets keeps that order.
    let temp = ctx.declare_hidden_temp(hash_ty.clone());
    store_value_into_temp(ctx, &temp, hash_ty, walked, span);
    let kind_filter = |checker: &str| Expr::new(ExprKind::FunctionCall {
        name: Name::from_parts(NameKind::FullyQualified, vec!["array_filter".to_string()]),
        args: vec![
            Expr::new(ExprKind::Variable(temp.clone()), span),
            Expr::new(ExprKind::StringLiteral(checker.to_string()), span),
            Expr::new(ExprKind::IntLiteral(2), span),
        ],
    }, span);
    let positional = Expr::new(ExprKind::FunctionCall {
        name: Name::from_parts(NameKind::FullyQualified, vec!["array_values".to_string()]),
        args: vec![kind_filter("is_int")],
    }, span);
    let merged = Expr::new(ExprKind::BinaryOp {
        left: Box::new(positional),
        op: BinOp::Add,
        right: Box::new(kind_filter("is_string")),
    }, span);
    lower_expr(ctx, &merged)
}
