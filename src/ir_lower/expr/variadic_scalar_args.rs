//! Purpose:
//! Binds the arguments a declared scalar variadic (`string ...$r`, `?int ...$r`) collects: each
//! one is checked and converted as PHP converts a regular parameter, then stored.
//!
//! Called from:
//! - `call_arg_coercion`, for positional calls.
//! - `named_args` and `named_spreads`, for extra named arguments and static unpack overflow.
//!
//! Key details:
//! - The callee reads `array<string>` storage directly, so a boxed `mixed` value stored as is
//!   hands it a cell address. Storage moved to `array<mixed>` (a collector a descriptor can
//!   fill) keeps the converted scalar, boxed.
//! - PHP evaluates every argument before it checks any, and checks the regular parameters
//!   first. A tail whose binding can throw is therefore only recorded while the arguments are
//!   lowered (`PendingVariadicTail`), and is bound once the regular parameters were checked.
//! - Every owned value is published before the first check, so a refusal, a throwing
//!   `__toString()` or a deprecation handler that throws releases all of them. The container is
//!   only allocated once nothing can throw any more.
//! - A boxed local is only borrowed by its load, so it is pinned too: a later argument
//!   (`f($x, $x = "new")`) or a `__toString()` can replace it before its own check reads it.

use super::call_operand_owners::pin_evaluated_call_argument;
use super::scalar_param_guards::guard_variadic_argument;
use super::*;

/// One evaluated argument of a variadic tail.
pub(super) struct VariadicTailItem {
    /// The name an extra named argument is collected under.
    pub(super) key: Option<String>,
    pub(super) value: ValueId,
    /// The 1-based argument number PHP reports when it refuses the value.
    pub(super) argument: usize,
    pub(super) span: Span,
}

/// A tail that waits for the checks of the regular parameters.
pub(super) struct PendingVariadicTail {
    declared: PhpType,
    items: Vec<VariadicTailItem>,
    keyed: bool,
    span: Span,
}

/// Evaluates the positional arguments collected by a declared scalar variadic, in source order,
/// rooting (or pinning) each one that a later argument's evaluation could strand or free.
pub(super) fn evaluate_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    tail: &[Expr],
) -> Vec<VariadicTailItem> {
    let first = first_tail_argument(sig);
    tail.iter()
        .enumerate()
        .map(|(offset, arg)| {
            let value = lower_expr(ctx, arg);
            let value = if offset + 1 < tail.len() {
                pin_evaluated_call_argument(ctx, value, arg.span)
            } else {
                value
            };
            VariadicTailItem { key: None, value: value.value, argument: first + offset, span: arg.span }
        })
        .collect()
}

/// Returns the 1-based number of the first argument `sig`'s variadic collects.
pub(super) fn first_tail_argument(sig: &FunctionSig) -> usize {
    crate::types::call_args::regular_param_count(sig) + 1
}

/// Collects the evaluated sources of a named-argument plan that no regular parameter takes.
///
/// PHP numbers every extra named argument as the one after the last positional argument.
pub(super) fn planned_tail_items(
    sig: &FunctionSig,
    sources: &[crate::types::call_args::PlannedSourceValue],
    positional_before: usize,
    value_of: impl Fn(usize) -> ValueId,
) -> Vec<VariadicTailItem> {
    let mut argument = first_tail_argument(sig) + positional_before;
    sources
        .iter()
        .filter(|source| source.param_idx().is_none())
        .map(|source| {
            let item = VariadicTailItem {
                key: source.key().map(str::to_string),
                value: value_of(source.source_index()),
                argument,
                span: source.expr().span,
            };
            argument += usize::from(item.key.is_none());
            item
        })
        .collect()
}

/// Appends the collected tail to `operands`, or records it in `pending` when binding it can
/// throw and so has to wait for the regular parameters' checks.
///
/// `keyed` stores the tail as a hash, which holds the names of extra named arguments.
pub(super) fn place_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    declared: PhpType,
    mut items: Vec<VariadicTailItem>,
    keyed: bool,
    operands: &mut Vec<ValueId>,
    pending: &mut Option<PendingVariadicTail>,
    span: Span,
) {
    let can_throw = items.iter().any(|item| binding_can_throw(ctx, &declared, item.value));
    if can_throw {
        for item in &mut items {
            let value = lowered_value_from_id(ctx, item.value);
            item.value = pin_evaluated_call_argument(ctx, value, Span::dummy()).value;
        }
        *pending = Some(PendingVariadicTail { declared, items, keyed, span });
        return;
    }
    let tail = PendingVariadicTail { declared, items, keyed, span };
    operands.push(bind_tail(ctx, sig, tail).value);
}

/// Binds a tail that waited for the regular parameters' checks and appends it to `operands`.
pub(super) fn finish_pending_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    operands: &mut Vec<ValueId>,
    pending: Option<PendingVariadicTail>,
) {
    let Some(tail) = pending else { return };
    // By-reference property arguments are regular parameters: PHP checks them first too.
    super::call_arg_coercion::emit_property_type_guards_before(
        ctx, crate::types::call_args::regular_param_count(sig),
    );
    root_bound_operands(ctx, sig, operands);
    operands.push(bind_tail(ctx, sig, tail).value);
}

/// Publishes the operands bound so far, before something that can throw is evaluated.
///
/// The parameter checks leave what they converted (a `mixed`-to-string cast) unrooted, so a
/// string is first claimed as owned. By-reference operands are the caller's storage.
pub(super) fn root_bound_operands(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    operands: &mut [ValueId],
) {
    for (index, operand) in operands.iter_mut().enumerate() {
        if sig.ref_params.get(index).copied().unwrap_or(false) {
            continue;
        }
        *operand = root_converted_value(ctx, *operand).value;
    }
}

/// Publishes one value, claiming a converted string as owned first.
fn root_converted_value(ctx: &mut LoweringContext<'_, '_>, value: ValueId) -> LoweredValue {
    let claimed = super::call_operand_owners::claim_owned_string_operand(ctx, value, Span::dummy());
    let lowered = lowered_value_from_id(ctx, claimed);
    root_evaluated_call_argument(ctx, lowered, Span::dummy())
}

/// Splits a declared element into its scalar and whether it also takes `null`.
pub(super) fn split_nullable(declared: &PhpType) -> (PhpType, bool) {
    match declared {
        PhpType::Union(members) => (
            members.iter().find(|member| **member != PhpType::Void).cloned().unwrap_or(PhpType::Mixed),
            true,
        ),
        scalar => (scalar.clone(), false),
    }
}

/// How a statically typed argument reaches the declared scalar without a check.
enum StaticBinding {
    Keep,
    ToString,
    ToBool,
    ToFloat,
    ToInt,
}

/// Returns the conversion a value of static type `actual` takes, or `None` when only its
/// runtime value decides (a boxed value, a lossy float, a numeric string, an object).
fn static_binding(declared: &PhpType, actual: &PhpType) -> Option<StaticBinding> {
    let (scalar, nullable) = split_nullable(declared);
    let is_scalar = matches!(actual, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str);
    Some(match scalar {
        _ if *actual == PhpType::Void && nullable => StaticBinding::Keep,
        _ if !is_scalar => return None,
        _ if *actual == scalar => StaticBinding::Keep,
        PhpType::Str => StaticBinding::ToString,
        PhpType::Bool => StaticBinding::ToBool,
        PhpType::Float if matches!(actual, PhpType::Int | PhpType::Bool) => StaticBinding::ToFloat,
        PhpType::Int if *actual == PhpType::Bool => StaticBinding::ToInt,
        _ => return None,
    })
}

/// Returns whether binding `value` to the declared element can throw.
fn binding_can_throw(ctx: &LoweringContext<'_, '_>, declared: &PhpType, value: ValueId) -> bool {
    static_binding(declared, &ctx.builder.value_php_type(value).codegen_repr()).is_none()
}

/// Checks and converts every item in argument order, then stores them in a fresh container.
fn bind_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    tail: PendingVariadicTail,
) -> LoweredValue {
    let PendingVariadicTail { declared, items, keyed, span } = tail;
    let last_throwing = items.iter().rposition(|item| binding_can_throw(ctx, &declared, item.value));
    let mut bound = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let value = bind_item(ctx, sig, &declared, &item);
        // What this item was converted to has to survive the checks that still follow.
        let value = if last_throwing.is_some_and(|last| index < last) {
            root_converted_value(ctx, value.value)
        } else {
            value
        };
        bound.push((item.key, value, item.span));
    }
    if keyed {
        collect_hash(ctx, sig, bound, span)
    } else {
        collect_list(ctx, sig, bound, span)
    }
}

/// Checks one argument against the declared element and returns it converted.
fn bind_item(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    declared: &PhpType,
    item: &VariadicTailItem,
) -> LoweredValue {
    let value = lowered_value_from_id(ctx, item.value);
    let actual = ctx.builder.value_php_type(item.value).codegen_repr();
    let span = Some(item.span);
    match static_binding(declared, &actual) {
        Some(StaticBinding::Keep) => return value,
        Some(StaticBinding::ToString) => return coerce_to_string_at_span(ctx, value, span),
        Some(StaticBinding::ToBool) => return lower_truthy_bool(ctx, value, span),
        Some(StaticBinding::ToFloat) => return coerce_to_float_at_span(ctx, value, span),
        Some(StaticBinding::ToInt) => return cast_bool_to_int(ctx, value, item.span),
        None => {}
    }
    let boxed = if matches!(actual, PhpType::Mixed | PhpType::Union(_)) {
        value
    } else {
        let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, span);
        root_evaluated_call_argument(ctx, boxed, Span::dummy())
    };
    let (scalar, nullable) = split_nullable(declared);
    if !nullable {
        return bind_boxed_scalar(ctx, sig, declared, &scalar, boxed, item.argument);
    }
    bind_nullable(ctx, boxed, item.span, |ctx| {
        bind_boxed_scalar(ctx, sig, declared, &scalar, boxed, item.argument)
    })
}

/// Converts a collected `bool` to `int`. `coerce_to_int_at_span` leaves a literal `false` as it
/// is, and `array<mixed>` storage would then keep its `bool` tag.
fn cast_bool_to_int(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span) -> LoweredValue {
    ctx.emit_value(
        Op::Cast,
        vec![value.value],
        Some(Immediate::CastTarget(IrType::I64)),
        PhpType::Int,
        Op::Cast.default_effects(),
        Some(span),
    )
}

/// Yields `null` for a boxed `null` and what `bind` makes of any other value, boxed.
pub(super) fn bind_nullable(
    ctx: &mut LoweringContext<'_, '_>,
    boxed: LoweredValue,
    span: Span,
    bind: impl FnOnce(&mut LoweringContext<'_, '_>) -> LoweredValue,
) -> LoweredValue {
    let result = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let is_null = ctx.emit_value(
        Op::IsNull, vec![boxed.value], None, PhpType::Bool, Op::IsNull.default_effects(), Some(span),
    );
    let null_block = ctx.builder.create_named_block("variadic.nullable.null", Vec::new());
    let scalar_block = ctx.builder.create_named_block("variadic.nullable.scalar", Vec::new());
    let done = ctx.builder.create_named_block("variadic.nullable.done", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: scalar_block,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(null_block);
    let null = super::scalar_literals::lower_boxed_null(ctx, &Expr::new(ExprKind::Null, span));
    store_value_into_temp(ctx, &result, PhpType::Mixed, null, span);
    ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    ctx.builder.position_at_end(scalar_block);
    let converted = bind(ctx);
    store_value_into_temp(ctx, &result, PhpType::Mixed, converted, span);
    ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    ctx.builder.position_at_end(done);
    take_owned_temp(ctx, &result, span)
}

/// Emits PHP's runtime check of a published boxed value against `scalar`, then its conversion.
fn bind_boxed_scalar(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    declared: &PhpType,
    scalar: &PhpType,
    boxed: LoweredValue,
    argument: usize,
) -> LoweredValue {
    let span = ctx.call_site_span.unwrap_or_else(Span::dummy);
    let checked = guard_variadic_argument(ctx, sig, declared, scalar, boxed, argument, span);
    if let Some(Some(converted)) = checked {
        return converted;
    }
    match scalar {
        PhpType::Int => coerce_to_int_at_span(ctx, boxed, Some(span)),
        PhpType::Float => coerce_to_float_at_span(ctx, boxed, Some(span)),
        PhpType::Bool => lower_truthy_bool(ctx, boxed, Some(span)),
        _ => coerce_to_string_at_span(ctx, boxed, Some(span)),
    }
}

/// Stores the bound values in the variadic's list storage.
fn collect_list(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    bound: Vec<(Option<String>, LoweredValue, Span)>,
    span: Span,
) -> LoweredValue {
    let array_ty = variadic_array_type(sig);
    let elem_ty = indexed_array_literal_element_type(&array_ty);
    let array = ctx.emit_value(
        Op::ArrayNew,
        Vec::new(),
        Some(Immediate::Capacity(bound.len() as u32)),
        array_ty.clone(),
        Op::ArrayNew.default_effects(),
        Some(span),
    );
    for (_, value, item_span) in bound {
        let value = coerce_variadic_tail_value(ctx, value, &array_ty, item_span);
        ctx.emit_void(
            Op::ArrayPush,
            vec![array.value, value.value],
            None,
            Op::ArrayPush.default_effects(),
            Some(item_span),
        );
        crate::ir_lower::stmt::release_indexed_array_write_operand(ctx, elem_ty.as_ref(), value, item_span);
    }
    array
}

/// Stores the bound values in a hash: a name keeps its key, a positional value takes the next
/// index.
fn collect_hash(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    bound: Vec<(Option<String>, LoweredValue, Span)>,
    span: Span,
) -> LoweredValue {
    let value_ty = variadic_tail_value_type(sig);
    let array_ty = PhpType::Array(Box::new(value_ty.clone()));
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(bound.len() as u32)),
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(value_ty) },
        Op::HashNew.default_effects(),
        Some(span),
    );
    let elem_ty = indexed_array_literal_element_type(&array_ty);
    let mut next_positional_key = 0i64;
    for (name, value, item_span) in bound {
        let key = match name {
            Some(name) => lower_string_literal(ctx, &name, &Expr::new(ExprKind::Null, item_span)),
            None => {
                next_positional_key += 1;
                emit_i64_at_span(ctx, next_positional_key - 1, item_span)
            }
        };
        let value = coerce_variadic_tail_value(ctx, value, &array_ty, item_span);
        ctx.emit_void(
            Op::HashSet,
            vec![hash.value, key.value, value.value],
            None,
            Op::HashSet.default_effects(),
            Some(item_span),
        );
        // The table keeps its own copy of a string and its own reference to a box.
        crate::ir_lower::stmt::release_indexed_array_write_operand(ctx, elem_ty.as_ref(), value, item_span);
    }
    hash
}
