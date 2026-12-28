//! Purpose:
//! Binds the runtime elements of an unpacked array to a declared scalar variadic
//! (`int`, `float`, `bool` or `string ...$r`, and their nullable forms), converting each one the
//! way PHP does.
//!
//! Called from:
//! - `positional_spreads`, for the tail of a call whose spread source does not already hold
//!   the variadic's element type.
//! - `dynamic_spreads`, for the surplus values its boxed binder collected.
//!
//! Key details:
//! - The callee reads `array<string>` storage directly, so copying the boxed cells of a plain
//!   `array` into it hands the callee cell addresses. Every element is boxed, checked by
//!   `Op::ScalarParamGuard` (coercion, `strict_types`, deprecations, `TypeError`), then stored
//!   as the scalar.
//! - The argument number of a refused element is only known at run time: the guard takes it as
//!   an operand. Names all share the number after the last positional element.
//! - An override may declare another element type (`?string`, `mixed`); the receiver selects the
//!   binding before the loop.
//! - Packed scalar storage cannot hold a string key, so an unpacked name is refused with PHP's
//!   "Unknown named parameter" `Error`. A collector that a descriptor can fill is stored as
//!   `array<mixed>`, which can hold one, and keeps it.
//! - The collector, the source and the current element are published owners for the whole walk:
//!   a refusal, a throwing `__toString()` or error handler releases them.

use super::dynamic_spreads::{
    branch, compare_ints, conditional, initialize_owned_slot, initialize_slot, retire_slot,
    root_value, set_flag, throw_expression,
};
use super::variadic_scalar_args::{bind_nullable, split_nullable};
use super::*;

/// Returns the element a tail read from `source` must be converted to, or `None` when the
/// variadic is not a declared by-value scalar or `source` already is a list of that scalar.
pub(super) fn converted_tail_element(sig: &FunctionSig, source: &PhpType) -> Option<PhpType> {
    let element = crate::types::param_binding::runtime_scalar_variadic_element(sig)?;
    let stored = matches!(source.codegen_repr(), PhpType::Array(stored) if stored.codegen_repr() == element);
    (!stored || variadic_tail_value_type(sig).codegen_repr() != element).then_some(element)
}

/// Returns the element of a declared scalar variadic whose call only the boxed binder
/// (`dynamic_spreads`) can lower, or `None`.
///
/// The positional lowering takes one trailing spread that starts at the variadic, or one with a
/// static list type that also fills regular parameters. What is left unpacks a runtime array
/// into regular parameters, unpacks several sources, or unpacks a `Traversable`: PHP runs it to
/// its end before it checks what it yielded, so its values have to be collected first. So does an
/// array that may hold names: PHP refuses a positional value after a name before any check.
pub(super) fn runtime_bound_element(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> Option<PhpType> {
    let element = crate::types::param_binding::runtime_scalar_variadic_element(sig)?;
    if sig.ref_params.iter().any(|by_ref| *by_ref)
        || crate::types::call_args::has_named_args(args)
        || !args.iter().any(is_runtime_spread)
    {
        return None;
    }
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    let projected = crate::types::call_args::coalesce_planned_indexed_spreads_with_prefix(
        args, regular_param_count, |source| indexed_spread_source_type(ctx, source).is_some(),
    );
    let args = projected.as_deref().unwrap_or(args);
    let first = args.iter().position(is_spread_arg)?;
    let is_list = matches!(&args[first].kind, ExprKind::Spread(source) if is_values_call(ctx, source)
        || match spread_source_storage_type_for_ir(ctx, source).codegen_repr() {
            PhpType::Array(stored) => stored.codegen_repr() != PhpType::Mixed,
            PhpType::AssocArray { key, .. } => *key == PhpType::Int,
            _ => false,
        });
    let positional = is_list && first + 1 == args.len()
        && (first == regular_param_count
            || first < regular_param_count && single_trailing_indexed_spread_arg(ctx, args).is_some());
    (!positional).then_some(element)
}

/// Returns whether `source` calls the builtin `array_values()`, whose result holds no name. The
/// projection of an integer-keyed hash is such a call.
fn is_values_call(ctx: &LoweringContext<'_, '_>, source: &Expr) -> bool {
    matches!(&source.kind, ExprKind::FunctionCall { name, .. }
        if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("array_values")
            && !ctx.functions.contains_key(name.as_str()))
}

/// Returns whether `arg` unpacks a value whose elements are only known at run time.
fn is_runtime_spread(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::Spread(source) => match &source.kind {
            ExprKind::ArrayLiteral(items) => items.iter().any(is_runtime_spread),
            ExprKind::ArrayLiteralAssoc(_) => false,
            _ => true,
        },
        _ => false,
    }
}

/// Lowers the variadic tail of `...$spread`: every value after the first `offset`, checked and
/// converted to `element`. `first_position` is the 1-based argument number of the first value
/// `$spread` holds.
///
/// The result is an owned `variadic_array_type(sig)` list.
pub(super) fn lower_converted_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    element: &PhpType,
    spread: &Expr,
    offset: usize,
    first_position: usize,
) -> LoweredValue {
    let span = spread.span;
    let int = |value: usize| Expr::new(ExprKind::IntLiteral(value as i64), span);
    let null = Expr::new(ExprKind::Null, span);
    let array_ty = variadic_array_type(sig);
    // `array<mixed>` storage (a collector a descriptor can also fill) may hold names.
    let keeps_names = variadic_tail_value_type(sig).codegen_repr() != *element;

    let source_slot = root_value(ctx, spread);
    require_unpackable(ctx, spread, &source_slot);
    let tail = ctx.emit_owned_value(
        Op::ArrayNew, Vec::new(), Some(Immediate::Capacity(4)), array_ty.clone(),
        Op::ArrayNew.default_effects(), Some(span),
    );
    let tail_slot = ctx.declare_owned_hidden_temp(array_ty.clone());
    ctx.store_local(&tail_slot, tail, array_ty.clone(), Some(span));
    register_owned_call_operand(ctx, ctx.local_slots[&tail_slot], span);
    let seen_slot = initialize_slot(ctx, PhpType::Int, &int(0));
    let named_slot = initialize_slot(ctx, PhpType::Bool, &Expr::new(ExprKind::BoolLiteral(false), span));

    // PHP binds against the method it selected: an override may declare `?string` or `mixed`.
    let overrides = if keeps_names {
        super::scalar_param_guards::select_variadic_override(ctx, sig, element, span)
    } else {
        None
    };

    let source = ctx.load_local(&source_slot, Some(span));
    let (iterator, iterator_owner, _) = ctx.emit_iter_start(source, false, span);
    let key_slot = initialize_owned_slot(ctx, PhpType::Mixed, &null);
    let value_slot = initialize_owned_slot(ctx, PhpType::Mixed, &null);
    let header = ctx.builder.create_named_block("spread.tail.next", Vec::new());
    let body = ctx.builder.create_named_block("spread.tail.body", Vec::new());
    let exit = ctx.builder.create_named_block("spread.tail.exit", Vec::new());
    branch(ctx, header);
    ctx.builder.position_at_end(header);
    let next = ctx.emit_value(
        Op::IterNext, vec![iterator.value], None, PhpType::Bool,
        Op::IterNext.default_effects(), Some(span),
    );
    conditional(ctx, next.value, body, exit);

    ctx.builder.position_at_end(body);
    for (op, slot) in [(Op::IterCurrentValue, &value_slot), (Op::IterCurrentKey, &key_slot)] {
        let value = ctx.emit_value(
            op, vec![iterator.value], None, PhpType::Mixed, op.default_effects(), Some(span),
        );
        ctx.store_local(slot, value, PhpType::Mixed, Some(span));
    }
    if !keeps_names {
        refuse_name(ctx, &key_slot, span);
    }
    // PHP numbers every name as the argument after the last positional one, so only a positional
    // value advances the index.
    let index = ctx.load_local(&seen_slot, Some(span));
    let step = if keeps_names {
        let named = key_is_name(ctx, &key_slot, span);
        let zero = emit_i64_at_span(ctx, 0, span);
        compare_ints(ctx, named.value, zero.value, CmpPredicate::Eq, span)
    } else {
        emit_i64_at_span(ctx, 1, span)
    };
    let seen = ctx.emit_value(
        Op::IAdd, vec![index.value, step.value], None, PhpType::Int,
        Op::IAdd.default_effects(), Some(span),
    );
    ctx.store_local(&seen_slot, seen, PhpType::Int, Some(span));
    if offset > 0 {
        // The leading values were bound to regular parameters.
        let first_tail = emit_i64_at_span(ctx, offset as i64, span);
        let in_tail = compare_ints(ctx, index.value, first_tail.value, CmpPredicate::Sge, span);
        let bind = ctx.builder.create_named_block("spread.tail.bind", Vec::new());
        conditional(ctx, in_tail.value, bind, header);
        ctx.builder.position_at_end(bind);
    }
    if keeps_names {
        // Positional values are renumbered from 0; a string key promotes the list to a hash.
        renumber_positional_key(ctx, &key_slot, &named_slot, index, offset, span);
    }
    let first = emit_i64_at_span(ctx, first_position as i64, span);
    let position = ctx.emit_value(
        Op::IAdd, vec![index.value, first.value], None, PhpType::Int,
        Op::IAdd.default_effects(), Some(span),
    );
    if let Some((choice_slot, elements)) = &overrides {
        for (choice, element) in elements.iter().enumerate() {
            let selected = ctx.load_local(choice_slot, Some(span));
            let expected = emit_i64_at_span(ctx, choice as i64 + 1, span);
            let matches = compare_ints(ctx, selected.value, expected.value, CmpPredicate::Eq, span);
            let matched = ctx.builder.create_named_block("spread.tail.override", Vec::new());
            let next = ctx.builder.create_named_block("spread.tail.declared", Vec::new());
            conditional(ctx, matches.value, matched, next);
            ctx.builder.position_at_end(matched);
            let value = match element {
                Some(element) => bind_element(ctx, sig, element, &value_slot, position.value, span),
                None => ctx.load_local(&value_slot, Some(span)),
            };
            store_keyed_element(ctx, &tail_slot, &key_slot, value, span);
            branch(ctx, header);
            ctx.builder.position_at_end(next);
        }
    }
    let converted = bind_element(ctx, sig, element, &value_slot, position.value, span);
    if keeps_names {
        store_keyed_element(ctx, &tail_slot, &key_slot, converted, span);
    } else {
        let tail = ctx.load_local(&tail_slot, Some(span));
        ctx.emit_void(
            Op::ArrayPush, vec![tail.value, converted.value], None,
            Op::ArrayPush.default_effects(), Some(span),
        );
        crate::ir_lower::stmt::release_indexed_array_write_operand(ctx, Some(element), converted, span);
    }
    branch(ctx, header);

    ctx.builder.position_at_end(exit);
    retire_slot(ctx, &value_slot, span);
    retire_slot(ctx, &key_slot, span);
    if let Some(slot) = iterator_owner {
        ctx.retire_iter_start_owner(slot, span);
    }
    unregister_owned_call_operand(ctx, ctx.local_slots[&tail_slot], span);
    let tail = take_owned_temp(ctx, &tail_slot, span);
    // Retiring the source can run a destructor that throws, so the finished tail stays pinned.
    let pins = pin_in_flight_owners(ctx, &[tail.value], span);
    retire_slot(ctx, &source_slot, span);
    unpin_in_flight_owners(ctx, pins, span);
    tail
}

/// Stores `value` in the `array<mixed>` collector under the key in `key_slot`.
fn store_keyed_element(
    ctx: &mut LoweringContext<'_, '_>,
    tail_slot: &str,
    key_slot: &str,
    value: LoweredValue,
    span: Span,
) {
    let tail = ctx.load_local(tail_slot, Some(span));
    let key = ctx.load_local(key_slot, Some(span));
    crate::ir_lower::stmt::lower_mixed_key_array_set(ctx, tail_slot, tail, key, value, span, false);
}

/// Throws PHP's `TypeError` when the value of `source`, rooted in `slot`, cannot be unpacked.
/// A source whose static type is an array needs no check.
fn require_unpackable(ctx: &mut LoweringContext<'_, '_>, source: &Expr, slot: &str) {
    if matches!(
        spread_source_storage_type_for_ir(ctx, source).codegen_repr(),
        PhpType::Array(_) | PhpType::AssocArray { .. }
    ) {
        return;
    }
    let span = source.span;
    let value = ctx.load_local(slot, Some(span));
    let iterable = ctx.emit_value(
        Op::TypePredicate, vec![value.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Iterable)), PhpType::Bool,
        Op::TypePredicate.default_effects(), Some(span),
    );
    super::array_push_spread::require_iterable(ctx, iterable, slot, span);
}

/// Returns whether the key in `key_slot` is a name (a string key).
fn key_is_name(ctx: &mut LoweringContext<'_, '_>, key_slot: &str, span: Span) -> LoweredValue {
    let key = ctx.load_local(key_slot, Some(span));
    ctx.emit_value(
        Op::TypePredicate, vec![key.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::String)), PhpType::Bool,
        Op::TypePredicate.default_effects(), Some(span),
    )
}

/// Throws PHP's `Error` for a name no parameter takes: packed storage cannot hold it.
fn refuse_name(ctx: &mut LoweringContext<'_, '_>, key_slot: &str, span: Span) {
    let named = key_is_name(ctx, key_slot, span);
    let refused = ctx.builder.create_named_block("spread.tail.named", Vec::new());
    let positional = ctx.builder.create_named_block("spread.tail.positional", Vec::new());
    conditional(ctx, named.value, refused, positional);
    ctx.builder.position_at_end(refused);
    let message = super::enum_argument_guards::concat(
        Expr::new(ExprKind::StringLiteral("Unknown named parameter $".to_string()), span),
        Expr::new(ExprKind::Variable(key_slot.to_string()), span),
        span,
    );
    throw_expression(ctx, "Error", message, span);
    ctx.builder.position_at_end(positional);
}

/// Replaces a positional value's source key with its index in the tail, and leaves a name as it
/// is. PHP refuses a positional value after a name.
fn renumber_positional_key(
    ctx: &mut LoweringContext<'_, '_>,
    key_slot: &str,
    named_slot: &str,
    index: LoweredValue,
    offset: usize,
    span: Span,
) {
    let named = key_is_name(ctx, key_slot, span);
    let name = ctx.builder.create_named_block("spread.tail.named", Vec::new());
    let positional = ctx.builder.create_named_block("spread.tail.positional", Vec::new());
    let done = ctx.builder.create_named_block("spread.tail.keyed", Vec::new());
    conditional(ctx, named.value, name, positional);
    ctx.builder.position_at_end(name);
    set_flag(ctx, named_slot, span);
    branch(ctx, done);
    ctx.builder.position_at_end(positional);
    let after_name = ctx.load_local(named_slot, Some(span));
    super::array_push_spread::require(
        ctx, after_name, "Error",
        "Cannot use positional argument after named argument during unpacking", false, span,
    );
    let offset = emit_i64_at_span(ctx, offset as i64, span);
    let position = ctx.emit_value(
        Op::ISub, vec![index.value, offset.value], None, PhpType::Int,
        Op::ISub.default_effects(), Some(span),
    );
    store_value_into_temp(ctx, key_slot, PhpType::Mixed, position, span);
    branch(ctx, done);
    ctx.builder.position_at_end(done);
}

/// Checks the boxed element in `value_slot` against the variadic's declared scalar and returns
/// it converted; a nullable one keeps `null` and returns a boxed value. `position` is its 1-based argument number, printed by a refusal.
fn bind_element(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    element: &PhpType,
    value_slot: &str,
    position: ValueId,
    span: Span,
) -> LoweredValue {
    let value = ctx.load_local(value_slot, Some(span));
    let (scalar, nullable) = split_nullable(element);
    if !nullable {
        return bind_scalar_element(ctx, sig, element, &scalar, value_slot, position, span);
    }
    bind_nullable(ctx, value, span, |ctx| {
        bind_scalar_element(ctx, sig, element, &scalar, value_slot, position, span)
    })
}

/// Does what [`bind_element`] does for a value that has to be a `scalar`; `declared` is the type
/// a refusal names.
fn bind_scalar_element(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    declared: &PhpType,
    scalar: &PhpType,
    value_slot: &str,
    position: ValueId,
    span: Span,
) -> LoweredValue {
    let value = ctx.load_local(value_slot, Some(span));
    let call_span = ctx.call_site_span.unwrap_or(span);
    let converted = super::scalar_param_guards::guard_variadic_element(
        ctx, sig, declared, scalar, value, position, call_span,
    );
    if let Some(converted) = converted {
        return converted;
    }
    let value = ctx.load_local(value_slot, Some(span));
    if *scalar == PhpType::Bool {
        lower_truthy_bool(ctx, value, Some(span))
    } else {
        coerce_to_string_at_span(ctx, value, Some(call_span))
    }
}
