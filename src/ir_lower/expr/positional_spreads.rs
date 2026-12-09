//! Purpose:
//! Positional spread lowering and arity guards.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.
//! - A source without a static list type keeps the concrete list it was lowered as; anything
//!   else at the variadic boundary is boxed for the runtime slice (`spread_temp_type`).

use super::*;
use crate::names::NameKind;

/// Lowers one trailing indexed spread in a fixed-arity positional call.
pub(super) fn lower_positional_spread_args_with_signature(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    builtin_name: Option<&str>,
    capture_values: bool,
    capture_output: Option<&(usize, PhpType)>,
    unrecorded_sources: bool,
) -> Option<Vec<crate::ir::ValueId>> {
    // Keep generic source planning intact. Only by-value indexed tails can be
    // materialized into one array without losing references or named keys.
    let projected = (!sig.ref_params.iter().any(|by_ref| *by_ref))
        .then(|| crate::types::call_args::coalesce_planned_indexed_spreads_with_prefix(
            args, if sig.variadic.is_some() {
                crate::types::call_args::regular_param_count(sig)
            } else { usize::MAX },
            |source| indexed_spread_source_type(ctx, source).is_some(),
        ))
        .flatten();
    let args = projected.as_deref().unwrap_or(args);
    let spread_idx = trailing_spread_arg_index(args)?;
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    if spread_idx > regular_param_count {
        return None;
    }
    let first_spread_param_idx = spread_idx;
    let required_len = required_positional_spread_len(sig, first_spread_param_idx, regular_param_count);
    let ExprKind::Spread(inner) = &args[spread_idx].kind else {
        return None;
    };
    if static_indexed_spread_len(inner).is_some_and(|len| len >= required_len) {
        return None;
    }

    // A variadic-only callee whose collector is `iterable` takes a keyed source as a HASH tail
    // (`collect(...$args)` forwarding a relay's own `...$args`). This path slices the source as an
    // indexed array, which reads a hash's buckets as slots, so the generic tail builder (it
    // spreads each source by its runtime shape) lowers that call instead.
    // An untyped collector is the same: `count_args(...$values)` over a declared `array` that
    // holds `[5 => 1, 9 => 2]`, or a list a by-reference unpack promoted to a hash, crashed here.
    if regular_param_count == 0
        && (super::variadic_args::variadic_param_is_iterable(sig)
            || variadic_param_is_untyped(sig))
        && !super::variadic_args::variadic_param_is_by_ref(sig)
        && indexed_spread_source_type(ctx, inner).is_some_and(|ty| match &ty {
            PhpType::Array(element) => element.codegen_repr() == PhpType::Mixed,
            PhpType::Iterable | PhpType::Mixed | PhpType::Union(_) => true,
            _ => false,
        })
    {
        return None;
    }

    // PHP checks parameter types at the callee, after every argument (the spread source
    // included) was evaluated: the prefix stays boxed and is checked once the spread is read.
    // A call through a callable alias (`$f = 'take'; $f($v, ...$rows)`) has no checker record
    // for its prefix, so the prefix is then checked from its values.
    let previous_deferral = ctx.scalar_guard_deferral;
    if !capture_values {
        ctx.scalar_guard_deferral = Some((ctx.expression_depth, unrecorded_sources));
    }
    // The prefix's class checks wait with its scalar checks, so the prefix is checked in
    // parameter order once the spread was read.
    super::call_arg_coercion::begin_deferred_object_param_checks(ctx);
    let mut operands = Vec::with_capacity(regular_param_count);
    for (index, arg) in args[..spread_idx].iter().enumerate() {
        let previous = capture_output.filter(|(output, _)| *output == index && !capture_values)
            .and_then(|(_, ty)| prepare_captured_output_argument(ctx, arg, ty));
        let value = lower_arg_with_signature_options(ctx, sig, index, arg, capture_values);
        if let Some((name, ty)) = previous { ctx.set_local_logical_type(&name, ty); }
        if capture_values || sig.ref_params.get(index).copied().unwrap_or(false) {
            operands.push(value);
        } else {
            let lowered = lowered_value_from_id(ctx, value);
            operands.push(root_evaluated_call_argument(ctx, lowered, arg.span).value);
        }
    }
    ctx.scalar_guard_deferral = previous_deferral;
    let prefix_object_checks = super::call_arg_coercion::finish_deferred_object_param_checks(ctx);

    // A hash-typed variable spread ahead of a variadic reads like a gradual source: its string
    // keys name parameters, which an indexed reading would drop (`k(...$hash)` into
    // `k($a, ...$v)` reached codegen with one operand for two parameters).
    let known_spread_type = indexed_spread_source_type(ctx, inner).or_else(|| {
        let ExprKind::Variable(name) = &inner.kind else { return None };
        (sig.variadic.is_some()
            && regular_param_count > 0
            && matches!(ctx.local_type(name).codegen_repr(), PhpType::AssocArray { .. }))
        .then_some(PhpType::Mixed)
    });
    let converts = spread_scalar_element(sig, spread_idx, regular_param_count)
        .is_some_and(|element| proven_scalar_hash(ctx, inner, &element));
    if known_spread_type.is_none()
        && !converts
        && !(sig.variadic.is_some() && spread_idx >= regular_param_count)
    {
        return None;
    }
    let (spread, known_spread_type, may_carry_names) =
        match lower_converted_hash_values(ctx, sig, inner, spread_idx, regular_param_count) {
            Some((spread, list)) => (spread, Some(list), false),
            None => {
                // An `array<T>` with a concrete element type was inferred from a list and has
                // integer keys. `array<mixed>` is what a bare `array` DECLARATION types as, and
                // that value may be a hash at run time: `function f(array $args) { return new
                // $c(...$args); }` handed a `['b' => 'n']` bound nothing by name. So it takes the
                // named probe like any gradual source.
                let may_carry_names = !matches!(
                    &known_spread_type,
                    Some(PhpType::Array(element)) if element.codegen_repr() != PhpType::Mixed
                );
                let spread = lower_expr(ctx, inner);
                match convert_int_keyed_hash_spread(
                    ctx, sig, spread, inner.span, spread_idx, regular_param_count,
                ) {
                    Some((values, list)) => (values, Some(list), false),
                    // No checker record: an object source (a generator, an `iterable` the checker
                    // left untyped) unpacks the values it yields, so it is read as that array
                    // before the unbox that would take it for array storage.
                    None if known_spread_type.is_none() => {
                        let source_type = ctx.builder.value_php_type(spread.value).codegen_repr();
                        if matches!(source_type, PhpType::Object(_) | PhpType::Iterable) {
                            let list = super::indexed_array_literals::iterable_spread_source_to_array(
                                ctx, spread, true, args[spread_idx].span,
                            );
                            (list, None, may_carry_names)
                        } else {
                            (spread, None, may_carry_names)
                        }
                    }
                    None => {
                        // A `callable` source is a DESCRIPTOR, not an array. Boxing it hands the
                        // element reads to the gradual path, which rebuilds slot 0 (the bound
                        // receiver) and slot 1 (the bare method name) from the descriptor.
                        // An `iterable` is a bare list-or-hash pointer; boxing it records which.
                        // A source that may carry names AND is already a hash is boxed too: the
                        // narrowing below lists a typed hash through `array_values()`, which
                        // would throw away the string keys the per-parameter name probes read
                        // (`ReflectionAttribute::newInstance()`'s `new $this->__name(...$this->__args)`).
                        let callable_source = matches!(known_spread_type, Some(PhpType::Callable));
                        let iterable_source = matches!(known_spread_type, Some(PhpType::Iterable));
                        let keyed_hash_source = may_carry_names
                            && ctx.builder.value_type(spread.value) == IrType::Heap(IrHeapKind::Hash);
                        // An `iterable` is an array or a Traversable (a generator): both unpack as
                        // the values they yield, so it becomes that array here rather than a boxed
                        // cell the array narrowing below would read a generator object through.
                        let spread = if iterable_source {
                            super::indexed_array_literals::iterable_spread_source_to_array(
                                ctx, spread, true, args[spread_idx].span,
                            )
                        } else {
                            spread
                        };
                        let spread = if callable_source || keyed_hash_source {
                            ctx.box_value_as_mixed(spread, PhpType::Mixed, Some(args[spread_idx].span))
                        } else {
                            spread
                        };
                        let spread = narrow_gradual_indexed_spread_source(
                            ctx, spread, args[spread_idx].span, None,
                        );
                        let spread_type = ctx.builder.value_php_type(spread.value);
                        (spread, Some(spread_type), may_carry_names)
                    }
                }
            }
        };
    let spread = root_evaluated_call_argument(ctx, spread, inner.span);
    let spread_type = spread_temp_type(ctx, known_spread_type, spread.value);
    let temp_name = ctx.declare_hidden_temp(spread_type.clone());
    store_value_into_temp(ctx, &temp_name, spread_type, spread, args[spread_idx].span);
    let spread_expr = Expr::new(ExprKind::Variable(temp_name), inner.span);
    let spread_value = lower_expr(ctx, &spread_expr);
    // The prefix parameters come before the unpacked ones, so their checks run before the
    // unpacked count is checked, as PHP's parameter-order binding does.
    if (!capture_values || !prefix_object_checks.is_empty()) && spread_idx > 0 {
        let sources = args[..spread_idx]
            .iter()
            .map(|arg| if unrecorded_sources {
                super::scalar_param_guards::GuardSource::Unrecorded
            } else {
                super::scalar_param_guards::GuardSource::Recorded(arg.span)
            })
            .collect::<Vec<_>>();
        let sources = (!capture_values).then_some(sources.as_slice());
        operands = super::call_arg_coercion::coerce_operands_to_params_with_checks(
            ctx, sig, operands, sources, true, &prefix_object_checks,
        );
        // A deferred check converts without rooting its result (a `Stringable`'s string), but
        // the spread elements and defaults lowered next can still throw: root what it made.
        for (index, arg) in args[..spread_idx].iter().enumerate() {
            if capture_values || sig.ref_params.get(index).copied().unwrap_or(false) {
                continue;
            }
            let lowered = lowered_value_from_id(ctx, operands[index]);
            operands[index] = root_evaluated_call_argument(ctx, lowered, arg.span).value;
        }
    }
    if let Some(name) = builtin_name {
        emit_builtin_spread_arity_guard(
            ctx, spread_value.value, required_len,
            sig.variadic.is_none().then_some(regular_param_count - spread_idx),
            name, args[spread_idx].span,
        );
    } else {
        emit_positional_spread_min_len_guard(
            ctx, spread_value.value, required_len, args[spread_idx].span,
        );
    }

    // Spread elements have no checker record of their own: leave a boxed element for the
    // scalar-parameter check, which runs from its value after every element was read.
    if !capture_values {
        ctx.scalar_guard_deferral = Some((ctx.expression_depth, true));
    }
    for param_idx in first_spread_param_idx..regular_param_count {
        let element_idx = param_idx - first_spread_param_idx;
        let default = sig.defaults.get(param_idx).and_then(|default| default.as_ref());
        // Unpacking is decided PER KEY at runtime: a string key names a parameter, an integer key
        // fills the next position, in the same array. This module is chosen whenever the source's
        // type is `array`/`mixed` -- which a function declared `: array` satisfies whatever keys
        // it returns -- so reading positionally ONLY dropped every name the source carried.
        //
        // MEASURED: `new Target(...namedArgs())`, where `namedArgs(): array` returns
        // `['name' => 'fromCall', 'description' => 'desc']`, left both parameters at their
        // defaults while php bound both. That is `ReflectionAttribute::newInstance()`'s
        // `new $this->__name(...$this->__args)`, so every `#[AsCommand(name: 'x')]` was
        // constructed empty and Symfony's console reported
        // `AsCommand::__construct(): Argument #1 ($name) must be of type string, array given`.
        //
        // The element builders ask for the name first and fall back to the position, so a packed
        // list still reads exactly as it did.
        // Only pay for the named probe when the source COULD carry names. A packed `array<T>`
        // cannot, and asking anyway added an `array_key_exists` call and a ternary to every spread
        // parameter in the program -- 26 MB of extra assembly on the Symfony build.
        let param_name = may_carry_names
            .then(|| sig.params.get(param_idx).map(|(name, _)| name.as_str()))
            .flatten();
        // PHP binds the supplied parameters before it evaluates an omitted default, so the
        // values read so far (the prefix and the unpacked elements) are checked, and rooted,
        // before a default that can throw (`int $n = 1 % 0`) may run.
        if !capture_values
            && element_idx >= required_len
            && default.is_some_and(|default| !super::call_arg_coercion::default_is_inert(default))
        {
            check_bound_operands_before_default(ctx, sig, &mut operands, args[spread_idx].span);
        }
        let expr = if let Some(default) = default {
            if element_idx < required_len {
                spread_element_expr_for_ir(
                    &spread_expr,
                    element_idx,
                    param_name,
                    may_carry_names,
                    args[spread_idx].span,
                )
            } else {
                spread_element_or_default_expr_for_ir(
                    &spread_expr,
                    element_idx,
                    param_name,
                    may_carry_names,
                    default.clone(),
                    args[spread_idx].span,
                )
            }
        } else {
            spread_element_expr_for_ir(
                &spread_expr,
                element_idx,
                param_name,
                may_carry_names,
                args[spread_idx].span,
            )
        };
        operands.push(lower_arg_with_signature_options(ctx, sig, param_idx, &expr, capture_values));
    }
    ctx.scalar_guard_deferral = previous_deferral;

    if sig.variadic.is_some() {
        let tail_offset = regular_param_count.saturating_sub(spread_idx);
        let actual_count = positional_spread_actual_count_expr(
            &spread_expr,
            spread_idx,
            args[spread_idx].span,
        );
        if crate::func_args::sig_has_hidden_argc_param(sig) {
            operands.push(lower_expr(ctx, &actual_count).value);
        }
        let tail = if crate::func_args::sig_collects_optional_arg_count(sig) {
            let tail = positional_spread_tail_expr(
                &spread_expr,
                tail_offset,
                args[spread_idx].span,
            );
            let tail = Expr::new(
                ExprKind::ArrayLiteral(vec![
                    actual_count,
                    Expr::new(ExprKind::Spread(Box::new(tail)), args[spread_idx].span),
                ]),
                args[spread_idx].span,
            );
            lower_expr(ctx, &tail)
        } else {
            lower_positional_spread_tail(
                ctx,
                sig,
                &spread_expr,
                tail_offset,
                args[spread_idx].span,
            )
        };
        let tail = coerce_spread_variadic_array(ctx, sig, tail, args[spread_idx].span);
        operands.push(tail.value);
    }

    Some({
        let sources = vec![super::scalar_param_guards::GuardSource::Unrecorded; operands.len()];
        coerce_operands_to_params_guarded(ctx, sig, operands, Some(&sources), true)
    })
}

/// Checks the operands a positional spread call has bound so far, then roots them, before an
/// omitted default that can throw is evaluated.
///
/// The deferral left the unpacked elements boxed and unchecked; their checks run here from the
/// values (the elements have no checker record), so a refused element throws its `TypeError`
/// before the default. A converted string is rooted with the rest while the default runs.
fn check_bound_operands_before_default(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    operands: &mut Vec<ValueId>,
    span: Span,
) {
    let sources = vec![super::scalar_param_guards::GuardSource::Unrecorded; operands.len()];
    let checked = coerce_operands_to_params_guarded(ctx, sig, std::mem::take(operands), Some(&sources), true);
    *operands = checked;
    for index in 0..operands.len() {
        if sig.ref_params.get(index).copied().unwrap_or(false) {
            continue;
        }
        let lowered = lowered_value_from_id(ctx, operands[index]);
        operands[index] = root_evaluated_call_argument(ctx, lowered, span).value;
    }
}

/// Whether the variadic collector takes any value (`...$xs`, `mixed ...$xs`), so no element
/// coercion stands between the source and the generic tail builder.
fn variadic_param_is_untyped(sig: &FunctionSig) -> bool {
    crate::types::call_args::variadic_element_type(sig)
        .is_some_and(|element| element.codegen_repr() == PhpType::Mixed)
}

/// Counts a staged unpack using its actual storage representation, not its PHP array hint.
pub(super) fn lower_spread_length(
    ctx: &mut LoweringContext<'_, '_>,
    spread: ValueId,
    span: Span,
) -> LoweredValue {
    if matches!(ctx.builder.value_php_type(spread).codegen_repr(), PhpType::Array(_)) {
        return ctx.emit_value(
            Op::ArrayLen, vec![spread], None, PhpType::Int,
            Op::ArrayLen.default_effects(), Some(span),
        );
    }
    let target = crate::ir::RuntimeFnId::Count;
    ctx.emit_value(
        Op::RuntimeCall,
        vec![spread],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(target))),
        PhpType::Int,
        target.effects(),
        Some(span),
    )
}

/// Rejects runtime builtin arity violations without discarding surplus unpacked values.
pub(super) fn emit_builtin_spread_arity_guard(
    ctx: &mut LoweringContext<'_, '_>,
    spread: ValueId,
    min: usize,
    max: Option<usize>,
    name: &str,
    span: Span,
) {
    let len = lower_spread_length(ctx, spread, span);
    for (bound, predicate, direction) in [
        (Some(min), CmpPredicate::Sge, "few"),
        (max, CmpPredicate::Sle, "many"),
    ] {
        let Some(bound) = bound else { continue };
        let bound = emit_i64_at_span(ctx, bound as i64, span);
        let valid = ctx.emit_value(
            Op::ICmp, vec![len.value, bound.value],
            Some(Immediate::CmpPredicate(predicate)), PhpType::Bool,
            Op::ICmp.default_effects(), Some(span),
        );
        let ok = ctx.builder.create_named_block("builtin.spread.arity.ok", Vec::new());
        let invalid = ctx.builder.create_named_block("builtin.spread.arity.invalid", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: valid.value, then_target: ok, then_args: Vec::new(),
            else_target: invalid, else_args: Vec::new(),
        });
        ctx.builder.position_at_end(invalid);
        let exception = Expr::new(ExprKind::NewObject {
            class_name: Name::unqualified("ArgumentCountError"),
            args: vec![Expr::new(ExprKind::StringLiteral(
                format!("{name}(): Too {direction} arguments for unpacked call")
            ), span)],
        }, span);
        let exception = lower_expr(ctx, &exception);
        ctx.builder.terminate(Terminator::Throw { value: exception.value });
        ctx.builder.position_at_end(ok);
    }
}

/// Returns the one scalar every parameter a spread fills takes, when there is one.
///
/// The spread fills the regular parameters from `spread_idx` on and the variadic. Converting
/// its elements to that scalar changes no element bound to a parameter of another type.
fn spread_scalar_element(
    sig: &FunctionSig,
    spread_idx: usize,
    regular_param_count: usize,
) -> Option<PhpType> {
    sig.variadic.as_ref()?;
    let PhpType::Array(element) = super::variadic_args::variadic_array_type(sig) else {
        return None;
    };
    let element = element.codegen_repr();
    if !matches!(element, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str) {
        return None;
    }
    sig.params[spread_idx.min(regular_param_count)..regular_param_count]
        .iter()
        .all(|(_, ty)| ty.codegen_repr() == element)
        .then_some(element)
}

/// Reports whether the signature's variadic collects boxed `mixed` values.
fn variadic_collects_mixed(sig: &FunctionSig) -> bool {
    sig.variadic.is_some()
        && matches!(
            super::variadic_args::variadic_array_type(sig),
            PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed
        )
}

/// Reports whether the checker types `expr` as an int-keyed hash of `element` values.
///
/// The values copy converts an entry stored with another tag through a PHP cast, which is not
/// parameter coercion: it would turn `"abc"` into `0` where PHP throws a `TypeError`. It is
/// therefore only used to recover values the checker already proved to be `element`, such as
/// the boxed cells a reference bind leaves behind. A local answers from its checked read at
/// this spread, anything else from its predicted type.
fn proven_scalar_hash(ctx: &LoweringContext<'_, '_>, expr: &Expr, element: &PhpType) -> bool {
    let checked = match &expr.kind {
        ExprKind::Variable(name) => ctx
            .local_value_read_types
            .get(&(ctx.loop_storage_scope.clone(), expr.span, name.to_string()))
            .cloned(),
        _ => Some(array_literal_element_type_for_ir(ctx, expr)),
    };
    checked.is_some_and(|checked| {
        matches!(
            checked.codegen_repr(),
            PhpType::AssocArray { key, value }
                if key.codegen_repr() == PhpType::Int && value.codegen_repr() == *element
        )
    })
}

/// Emits `array_values()` of an int-keyed hash as a list of `element`.
///
/// The backend copies an entry whose runtime tag is `element` as it is and converts any other,
/// such as the boxed cell a reference bind leaves behind, through the matching cast helper.
fn emit_hash_values_as(
    ctx: &mut LoweringContext<'_, '_>,
    hash: LoweredValue,
    element: PhpType,
    span: crate::span::Span,
) -> (LoweredValue, PhpType) {
    let list = PhpType::Array(Box::new(element));
    let target = crate::ir::RuntimeFnId::ArrayValues;
    let values = ctx.emit_value(
        Op::RuntimeCall,
        vec![hash.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(target))),
        list.clone(),
        target.effects(),
        Some(span),
    );
    (values, list)
}

/// Converts a spread whose lowered value is an int-keyed hash of the scalar the unpacked
/// parameters take into a list of that scalar.
///
/// A returned hash keeps the function's checked value type even when a reference bind boxed
/// its entries, and the boxed tail slice copies those cells as that type. Reading the values
/// through the tag-aware copy binds what PHP binds. The hash is rooted as a call operand, so
/// it is released after the call like the spread value it replaces.
fn convert_int_keyed_hash_spread(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    spread: LoweredValue,
    span: crate::span::Span,
    spread_idx: usize,
    regular_param_count: usize,
) -> Option<(LoweredValue, PhpType)> {
    let PhpType::AssocArray { key, value } =
        ctx.builder.value_php_type(spread.value).codegen_repr()
    else {
        return None;
    };
    let element = spread_scalar_element(sig, spread_idx, regular_param_count)?;
    // The value type is the callee's checked return type, so a matching one proves the values;
    // a boxed `mixed` hash proves nothing and keeps the boxed path.
    if key.codegen_repr() != PhpType::Int || value.codegen_repr() != element {
        return None;
    }
    let hash = root_evaluated_call_argument(ctx, spread, span);
    Some(emit_hash_values_as(ctx, hash, element, span))
}

/// Lowers `array_values($hash)` of an int-keyed hash local as the list the unpacked parameters
/// take.
///
/// A variadic that collects `mixed` values gets every entry boxed by its runtime tag, which
/// holds whatever the local's storage type claims. Otherwise a reference bind may have boxed a
/// hash's values while the checker keeps their concrete type, so a variadic typed from that
/// type expects `int` slots the hash does not hold: the copy then converts each entry by its
/// runtime tag into that scalar, which the tail slice copies as it is. Every parameter the
/// spread fills (the remaining regular ones and the variadic) must take that one scalar, and
/// the checker must prove the values have it.
fn lower_converted_hash_values(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    spread: &Expr,
    spread_idx: usize,
    regular_param_count: usize,
) -> Option<(LoweredValue, PhpType)> {
    let ExprKind::FunctionCall { name, args } = &spread.kind else {
        return None;
    };
    if crate::names::php_symbol_key(name.as_str().trim_start_matches('\\')) != "array_values" {
        return None;
    }
    let [source] = args.as_slice() else {
        return None;
    };
    let ExprKind::Variable(local) = &source.kind else {
        return None;
    };
    let PhpType::AssocArray { key, value } = ctx.local_type(local).codegen_repr() else {
        return None;
    };
    if key.codegen_repr() != PhpType::Int {
        return None;
    }
    // A variadic that collects `mixed` values takes each entry boxed by its runtime tag, so a
    // stale storage type (a by-reference capture the checker typed when the closure was
    // checked) is never trusted for the copy.
    let element = if variadic_collects_mixed(sig) {
        PhpType::Mixed
    } else {
        if !matches!(value.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
            return None;
        }
        let element = spread_scalar_element(sig, spread_idx, regular_param_count)?;
        if !proven_scalar_hash(ctx, source, &element) {
            return None;
        }
        element
    };
    let source = lower_expr(ctx, source);
    Some(emit_hash_values_as(ctx, source, element, spread.span))
}

/// Lowers a compiler-generated spread tail with the variadic slot's concrete element layout.
fn lower_positional_spread_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    spread: &Expr,
    offset: usize,
    span: crate::span::Span,
) -> LoweredValue {
    let source = lower_expr(ctx, spread);
    // A source that may hold a hash binds its string keys by name: the unpack walk rejects a
    // positional entry after a named one, which a plain slice would carry into the collector.
    if offset == 0
        && super::variadic_args::variadic_param_is_iterable(sig)
        && matches!(
            ctx.builder.value_php_type(source.value).codegen_repr(),
            PhpType::AssocArray { .. } | PhpType::Iterable | PhpType::Mixed | PhpType::Union(_)
        )
    {
        return super::variadic_args::lower_unpack_walk_variadic_tail(
            ctx,
            vec![(span, super::indexed_array_literals::SpreadItem::Spread(source))],
            span,
        );
    }
    let offset = emit_i64_at_span(ctx, offset as i64, span);
    let target = crate::ir::RuntimeFnId::ArraySlice;
    // The slice copies the SOURCE's slot layout. A gradual source (a declared `: array` return,
    // `array<mixed>` after the merge) holds boxed slots that the slice cannot narrow into a typed
    // variadic's raw ones, so it keeps the source layout and the parameter coercion converts it.
    let expected = variadic_array_type(sig);
    let source_ty = ctx.builder.value_php_type(source.value).codegen_repr();
    let gradual_into_typed = match (&source_ty, expected.codegen_repr()) {
        (PhpType::Array(source_elem), PhpType::Array(expected_elem))
            if source_elem.codegen_repr() == PhpType::Mixed
                && expected_elem.codegen_repr() != PhpType::Mixed =>
        {
            Some(*expected_elem)
        }
        _ => None,
    };
    let result_ty = if gradual_into_typed.is_some() { source_ty.clone() } else { expected.clone() };
    let sliced = ctx.emit_value(
        Op::RuntimeCall,
        vec![source.value, offset.value],
        Some(Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::Function(target),
        )),
        result_ty,
        target.effects(),
        Some(span),
    );
    let Some(element) = gradual_into_typed else {
        return sliced;
    };
    // Boxed slots read as raw ones under the variadic's element type (heap addresses for an
    // `int ...$values`), so each is narrowed to that type as it moves into the collector.
    let collector = ctx.emit_value(
        Op::ArrayNew,
        Vec::new(),
        Some(Immediate::Capacity(0)),
        expected,
        Op::ArrayNew.default_effects(),
        Some(span),
    );
    super::indexed_array_literals::lower_indexed_array_spread_into_array(
        ctx, collector, sliced, Some(&element), span,
    );
    // The spread helper narrows the slice through `array_values` and releases it itself.
    collector
}

/// Builds `array_slice($spread, $offset)` for the values beyond regular parameters.
fn positional_spread_tail_expr(spread: &Expr, offset: usize, span: crate::span::Span) -> Expr {
    Expr::new(
        ExprKind::FunctionCall {
            name: Name::from_parts(NameKind::FullyQualified, vec!["array_slice".to_string()]),
            args: vec![
                spread.clone(),
                Expr::new(ExprKind::IntLiteral(offset as i64), span),
            ],
        },
        span,
    )
}

/// Builds the runtime count of explicit prefix values plus one dynamic indexed spread.
fn positional_spread_actual_count_expr(
    spread: &Expr,
    prefix_len: usize,
    span: crate::span::Span,
) -> Expr {
    let spread_count = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from_parts(NameKind::FullyQualified, vec!["count".to_string()]),
            args: vec![spread.clone()],
        },
        span,
    );
    if prefix_len == 0 {
        spread_count
    } else {
        Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(Expr::new(ExprKind::IntLiteral(prefix_len as i64), span)),
                op: BinOp::Add,
                right: Box::new(spread_count),
            },
            span,
        )
    }
}

/// Converts a sliced dynamic tail to the variadic slot's indexed storage representation.
fn coerce_spread_variadic_array(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    tail: LoweredValue,
    span: crate::span::Span,
) -> LoweredValue {
    let expected = variadic_array_type(sig);
    let actual = ctx.builder.value_php_type(tail.value).codegen_repr();
    let needs_mixed = matches!(expected.codegen_repr(), PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed)
        && !matches!(&actual, PhpType::AssocArray { .. })
        && !matches!(actual, PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed);
    if !needs_mixed {
        return tail;
    }
    ctx.emit_value(
        Op::ArrayToMixed,
        vec![tail.value],
        None,
        expected,
        Op::ArrayToMixed.default_effects(),
        Some(span),
    )
}

/// Returns an indexed spread length only when no nested unpack can change its size.
pub(super) fn static_indexed_spread_len(expr: &Expr) -> Option<usize> {
    match &expr.kind {
        ExprKind::ArrayLiteral(items) if !items.iter().any(is_spread_arg) => Some(items.len()),
        _ => None,
    }
}

/// Chooses the type of the hidden temporary an unpacked source is staged in.
///
/// A source with a static list type keeps it. A source without one (a call's result) at the
/// variadic boundary is boxed and sliced by the runtime helper, which dispatches on the actual
/// payload, unless it was lowered as a list of concrete elements: boxing such a list leaves the
/// tail holding boxed cells under the variadic's element type, which read as heap addresses.
fn spread_temp_type(
    ctx: &LoweringContext<'_, '_>,
    known: Option<PhpType>,
    lowered: ValueId,
) -> PhpType {
    if let Some(list) = known {
        return list;
    }
    match ctx.builder.value_php_type(lowered).codegen_repr() {
        PhpType::Array(element) if element.codegen_repr() != PhpType::Mixed => {
            PhpType::Array(element)
        }
        _ => PhpType::Mixed,
    }
}

/// Returns the single trailing spread position without assuming its storage layout.
fn trailing_spread_arg_index(args: &[Expr]) -> Option<usize> {
    let spread_indices = args
        .iter()
        .enumerate()
        .filter_map(|(idx, arg)| matches!(arg.kind, ExprKind::Spread(_)).then_some(idx))
        .collect::<Vec<_>>();
    let [spread_idx] = spread_indices.as_slice() else {
        return None;
    };
    (*spread_idx + 1 == args.len()).then_some(*spread_idx)
}

/// Returns the index of a single trailing positional spread that EIR can materialize.
pub(super) fn single_trailing_indexed_spread_arg(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<usize> {
    let spread_indices = args
        .iter()
        .enumerate()
        .filter_map(|(idx, arg)| matches!(arg.kind, ExprKind::Spread(_)).then_some(idx))
        .collect::<Vec<_>>();
    let [spread_idx] = spread_indices.as_slice() else {
        return None;
    };
    if *spread_idx + 1 != args.len() {
        return None;
    }
    let ExprKind::Spread(inner) = &args[*spread_idx].kind else {
        return None;
    };
    indexed_spread_source_type(ctx, inner)?;
    Some(*spread_idx)
}

/// Walks each Traversable spread source (`f(...gen())`) into an array before the call binds it.
///
/// A source object is no array: the positional tail slices its boxed object and binds nothing.
/// The array-literal spread already walks a Traversable in php's way (a string key is kept, an
/// integer key renumbered), so the source is read through `[...$source]` into a hidden temporary
/// and the call spreads that array, which every array path binds by name and position. The walk
/// happens ahead of the arguments before it, so only literal and variable prefixes qualify.
pub(super) fn materialize_traversable_spreads(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<Expr>> {
    let mut rewritten: Option<Vec<Expr>> = None;
    for index in 0..args.len() {
        let ExprKind::Spread(inner) = &args[index].kind else { continue };
        // A literal whose positional entry follows a name is no static expansion: it is read
        // like a variable, and the call's runtime unpack walk throws php's Error for it.
        let rejected_literal = elephc_chopper::syntax::call_args::validate_static_unpack_order(
            std::slice::from_ref(&args[index]),
        ).is_err();
        if !rejected_literal && (indexed_spread_source_type(ctx, inner).is_some()
            || !matches!(array_literal_element_type_for_ir(ctx, inner).codegen_repr(), PhpType::Object(_)))
            || !args[..index].iter().all(|arg| matches!(arg.kind,
                ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
                | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::Variable(_)))
        {
            continue;
        }
        let span = args[index].span;
        let literal = Expr::new(ExprKind::ArrayLiteral(vec![
            Expr::new(ExprKind::Spread(inner.clone()), span),
        ]), span);
        let array = lower_expr(ctx, &literal);
        let array_type = ctx.builder.value_php_type(array.value);
        let temp = ctx.declare_hidden_temp(array_type.clone());
        store_value_into_temp(ctx, &temp, array_type, array, span);
        if rejected_literal {
            // php evaluates the literal's entries, then throws when the call unpacks it. The
            // code after this point is unreachable but still has to be well-formed.
            let error = Expr::new(ExprKind::NewObject {
                class_name: Name::unqualified("Error"),
                args: vec![Expr::new(ExprKind::StringLiteral(
                    "Cannot use positional argument after named argument during unpacking".to_string(),
                ), span)],
            }, span);
            lower_expr(ctx, &Expr::new(ExprKind::Throw(Box::new(error)), span));
        }
        rewritten.get_or_insert_with(|| args.to_vec())[index] = Expr::new(
            ExprKind::Spread(Box::new(Expr::new(ExprKind::Variable(temp), span))), span,
        );
    }
    rewritten
}

/// Returns the indexed-array source type for spread-only EIR lowering.
pub(super) fn indexed_spread_source_type(
    ctx: &LoweringContext<'_, '_>,
    expr: &Expr,
) -> Option<PhpType> {
    let ty = match &expr.kind {
        ExprKind::Variable(name) => ctx.local_type(name),
        ExprKind::ArrayLiteral(items) => array_literal_type_for_ir(ctx, items, expr),
        // Unpacking consumes the getter's native container, rather than an ordinary
        // literal element whose logical type must still include a missing read's null.
        ExprKind::ArrayAccess { .. } | ExprKind::ErrorSuppress(_) => {
            spread_source_storage_type_for_ir(ctx, expr)
        }
        // A property read is GRADUAL for this decision. The syntactic fallback below cannot see a
        // declared property type, so `...$this->controller` used to leave the spread path
        // entirely and lower as a single operand -- a hard `OperandCountMismatch` at compile
        // time. Treating it as gradual routes it through `__rt_mixed_spread_array`, which passes
        // a real array through, rebuilds a callable descriptor's two elements, and answers null
        // for anything else so the length guard raises PHP's own unpack error.
        ExprKind::PropertyAccess { .. }
        | ExprKind::NullsafePropertyAccess { .. }
        | ExprKind::DynamicPropertyAccess { .. } => PhpType::Mixed,
        ExprKind::FunctionCall { name, args } => int_keyed_hash_values_type(ctx, name.as_str(), args)
            .unwrap_or_else(|| array_literal_element_type_for_ir(ctx, expr)),
        _ => array_literal_element_type_for_ir(ctx, expr),
    }
    .codegen_repr();
    // `Callable` joins the gradual shapes: its slot holds a descriptor, and a descriptor built
    // from PHP's `[$object, 'method']` syntax rebuilds both elements on demand (see
    // `lower_mixed_callable_slot_or_array_get`). The caller boxes it so those reads take the
    // gradual path.
    // `Iterable` too: a variadic parameter that received a named argument is typed so (its
    // storage may be a list or a hash). Left out, `new $class(...$args)` over it took the generic
    // runtime-container path, which bound no named key and returned no object.
    if matches!(
        ty,
        PhpType::Array(_)
            | PhpType::Mixed
            | PhpType::Union(_)
            | PhpType::Callable
            | PhpType::Iterable
    ) {
        Some(ty)
    } else {
        None
    }
}

/// Returns `array<V>` for `array_values($a)` of a local `$a` stored as an int-keyed hash.
///
/// A key-preserving sort turns a packed list into such a hash, and `...$a` then unpacks
/// `array_values($a)`. Typing that call as the list `$a` was keeps every unpack shape that a
/// sorted packed list supported, including one that binds required parameters.
pub(super) fn int_keyed_hash_values_type(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
) -> Option<PhpType> {
    if crate::names::php_symbol_key(name.trim_start_matches('\\')) != "array_values" {
        return None;
    }
    let [arg] = args else {
        return None;
    };
    let ExprKind::Variable(local) = &arg.kind else {
        return None;
    };
    match ctx.local_type(local).codegen_repr() {
        PhpType::AssocArray { key, value } if key.codegen_repr() == PhpType::Int => {
            Some(PhpType::Array(value))
        }
        _ => None,
    }
}

/// Returns how many spread elements must exist to satisfy required parameters.
pub(super) fn required_positional_spread_len(
    sig: &FunctionSig,
    start_param_idx: usize,
    regular_param_count: usize,
) -> usize {
    (start_param_idx..regular_param_count)
        .rfind(|idx| sig.defaults.get(*idx).and_then(|default| default.as_ref()).is_none())
        .map(|idx| idx - start_param_idx + 1)
        .unwrap_or(0)
}

/// Emits a fatal guard when a positional spread is shorter than required parameters.
pub(super) fn emit_positional_spread_min_len_guard(
    ctx: &mut LoweringContext<'_, '_>,
    spread: crate::ir::ValueId,
    min_len: usize,
    span: crate::span::Span,
) {
    if min_len == 0 {
        return;
    }
    let len = lower_spread_length(ctx, spread, span);
    let min = emit_i64_at_span(ctx, min_len as i64, span);
    let has_required_args = ctx.emit_value(
        Op::ICmp,
        vec![len.value, min.value],
        Some(Immediate::CmpPredicate(CmpPredicate::Sge)),
        PhpType::Bool,
        Op::ICmp.default_effects(),
        Some(span),
    );
    let ok = ctx.builder.create_named_block("call.spread.len.ok", Vec::new());
    let fatal = ctx.builder.create_named_block("call.spread.len.fatal", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: has_required_args.value,
        then_target: ok,
        then_args: Vec::new(),
        else_target: fatal,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(fatal);
    let message = ctx.intern_string("Fatal error: too few arguments for spread call\n");
    ctx.builder.terminate(Terminator::Fatal { message });

    ctx.builder.position_at_end(ok);
}
