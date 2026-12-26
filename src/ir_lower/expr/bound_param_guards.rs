//! Purpose:
//! Binds a direct call's runtime-typed argument to a declared nullable, union, `iterable` or
//! `callable` parameter, and every element a typed variadic collects, with PHP's acceptance,
//! conversions and `TypeError`.
//!
//! Called from:
//! - `call_arg_coercion`, while arguments are lowered and in the ordered parameter pass that
//!   follows them.
//! - `variadic_args`, `positional_spreads` and `dynamic_spreads`, which collect arguments.
//!
//! Key details:
//! - The guard is an `Op::ScalarParamGuard` in mode `m` (`M` under `strict_types=1`) whose
//!   result is the owned bound cell. Its acceptance data is the `ParamBindSpec` descriptor
//!   invokers use, so both call forms agree.
//! - One plain scalar keeps its own guard, and a class or `array` parameter given `mixed` keeps
//!   the object boundary guard.
//! - A declared `callable` is also checked on callee entry. A value only the callee's scope may
//!   call (a private method) passes here and is left to that check.
//! - A typed variadic whose elements need a check is first collected as `array<mixed>`. PHP
//!   binds parameters in order after evaluating every argument, so its elements are bound once
//!   the regular parameters are (`bind_variadic_collector`).

use super::scalar_param_guards::{self as guards, GuardSource};
use super::*;
use crate::names::NameKind;
use crate::types::param_binding::{param_bind_spec, runtime_bound_param};

/// Returns the declared type the binding guard checks parameter `index` of `sig` against, or
/// `None` for an undeclared, by-reference or `mixed` parameter.
pub(super) fn checked_declaration(sig: &FunctionSig, index: usize) -> Option<PhpType> {
    runtime_bound_param(sig, index, crate::ir_lower::context::type_expr_to_php_type)
        .filter(|declared| param_bind_spec(declared).is_some())
}

/// Returns whether the call being lowered binds its arguments by PHP's userland rules: extern
/// functions and compiler-injected classes convert their own arguments.
fn binds_userland_params(ctx: &LoweringContext<'_, '_>) -> bool {
    ctx.call_description.is_some() && !super::call_arg_coercion::internal_callee_handles_coercion(ctx)
}

/// Returns the declared type regular parameter `index` must be bound to at run time, or `None`
/// when another guard owns the parameter or `value` cannot need it.
///
/// `source` says whether the checker's record or the value's own type decides, as for the
/// scalar guard; `source_type` is the argument's static type.
pub(super) fn bound_param(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: crate::ir::ValueId,
    source: GuardSource,
    source_type: &PhpType,
) -> Option<PhpType> {
    if index >= crate::types::call_args::regular_param_count(sig)
        || !matches!(ctx.builder.value_type(value), IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union))
        || !binds_userland_params(ctx)
    {
        return None;
    }
    let declared = checked_declaration(sig, index)?;
    if crate::types::param_binding::is_plain_scalar(&declared)
        || matches!(declared, PhpType::Object(_) | PhpType::False | PhpType::Void)
        || crate::types::object_boundary::runtime_param_boundary(&sig.params[index].1, source_type).is_some()
    {
        return None;
    }
    let needed = match source {
        GuardSource::Recorded(span) if ctx.pipe_guard_arg_span != Some(span) => {
            ctx.scalar_guard_arg_sites.contains(&span)
        }
        GuardSource::Recorded(_) | GuardSource::Unrecorded => {
            crate::types::param_binding::runtime_bind_needed(&declared, source_type)
        }
        GuardSource::Skip | GuardSource::Checked => false,
    };
    if !needed {
        return None;
    }
    let description = ctx.call_description.as_deref()?;
    guards::override_groups(ctx, description, sig, index, &declared).map(|_| declared)
}

/// Binds the boxed `value` to regular parameter `index`, declared `declared`, and returns the
/// owned value in the parameter's storage.
pub(super) fn bind_param_value(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    declared: &PhpType,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    let bound = bind_boxed_param_value(ctx, sig, index, declared, value, span);
    // The callee of a specialized or compiler-injected declaration reads a raw container.
    match sig.params[index].1.codegen_repr() {
        PhpType::Iterable => {
            super::call_arg_coercion::unbox_iterable_param_storage(ctx, bound, Some(span))
        }
        storage @ PhpType::Array(_) => {
            super::call_arg_coercion::unbox_array_param_storage(ctx, bound, storage, Some(span))
        }
        storage @ PhpType::AssocArray { .. } => {
            super::call_arg_coercion::unbox_hash_param_storage(ctx, bound, storage, Some(span))
        }
        _ => bound,
    }
}

/// Binds like [`bind_param_value`] and returns the owned cell itself.
pub(super) fn bind_boxed_param_value(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    declared: &PhpType,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    let callable = ctx.call_description.clone().unwrap_or_default();
    let groups = guards::override_groups(ctx, &callable, sig, index, declared).unwrap_or_default();
    let (dispatch, receiver) = match guards::dispatch_receiver(ctx) {
        Some((kind, receiver)) if !groups.is_empty() => {
            (guards::encode_override_groups(kind, &groups), receiver)
        }
        _ => (String::new(), None),
    };
    let label = guards::guard_callee_label(ctx, &callable);
    emit_bind(ctx, value, declared, BindSite {
        prefix: guards::guard_message_prefix(&label, sig, index, declared),
        suffix: format!("{}{dispatch}", refusal_suffix(ctx, &callable, span)),
        position: None,
        dispatched: !dispatch.is_empty(),
        receiver,
        span,
        site: guards::param_decl_site(&callable, index).unwrap_or(span),
    })
}

/// The end of a refusal message: PHP names the calling line, but not for an internal method.
fn refusal_suffix(ctx: &LoweringContext<'_, '_>, callable: &str, span: Span) -> String {
    if guards::is_internal_class_callee(ctx, callable) {
        return " given".to_string();
    }
    let source = ctx.source_path().unwrap_or("unknown");
    let line = ctx.call_site_span.map_or(span.line, |call| call.line);
    format!(" given, called in {source} on line {line}")
}

/// The message and diagnostics of one binding guard.
struct BindSite {
    /// The message up to the given value's type name; with `position`, the text before and
    /// after the position, separated by the `PARAM_POSITION_MARK`.
    prefix: String,
    /// The message after the type name, then the override table, if any.
    suffix: String,
    /// The argument number of a variadic element.
    position: Option<crate::ir::ValueId>,
    /// The suffix carries an override table, so `prefix` is only the named method's.
    dispatched: bool,
    /// The receiver the override table reads.
    receiver: Option<crate::ir::ValueId>,
    /// The argument's span.
    span: Span,
    /// Where the parameter is declared, which its `int` precision deprecation reports.
    site: Span,
}

/// Emits one binding guard, whose result is the owned bound cell; an owned temporary source is
/// released here on both edges.
fn emit_bind(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, declared: &PhpType, site: BindSite,
) -> LoweredValue {
    let mut spec = param_bind_spec(declared).expect("a bound parameter has a binding spec");
    match ctx.call_description.as_deref() {
        Some(name) if name.starts_with("{closure") => {
            spec.set_callable_scope(crate::types::param_binding::ANY_CLASS_SCOPE);
        }
        // With an override table each receiver class is checked from its own method's class;
        // without one, any class overriding the method may be the callee's.
        Some(name) if name.contains("::") => {
            let exact = name.rsplit_once("::").filter(|_| site.dispatched).map(|(class, _)| class);
            spec.set_callable_scope(exact.unwrap_or(name));
        }
        _ => {}
    }
    let mode = if crate::source::current_strict_types() { 'M' } else { 'm' };
    let owned = ctx.value_is_owning_temporary(value);
    let mut operands = vec![value.value];
    operands.extend(site.position);
    if owned {
        operands.push(value.value);
    }
    operands.extend(site.receiver);
    let encoded = format!(
        "{mode}{}{}:{}\u{1f}{}\u{1f}{}",
        if site.position.is_some() { "p" } else { "" },
        if owned { "r" } else { "" },
        spec.encode(), site.prefix, site.suffix,
    );
    let data = ctx.intern_string(&encoded);
    let bound = ctx.emit_owned_value(
        Op::ScalarParamGuard, operands, Some(Immediate::Data(data)), PhpType::Mixed,
        Op::param_guard_effects(&PhpType::Mixed), Some(site.site),
    );
    if owned {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(site.span));
    }
    bound
}

/// Returns the declared element type of the callee's by-value variadic when the caller binds
/// its elements.
///
/// The elements are bound by the declaration the call names. A virtual call whose selected
/// override declares the variadic differently is left unchecked when elements travel boxed; any
/// other element layout needs the binding to be produced at all.
pub(super) fn bound_variadic_element(ctx: &LoweringContext<'_, '_>, sig: &FunctionSig) -> Option<PhpType> {
    let index = crate::types::signatures::variadic_param_index(sig)?;
    if !binds_userland_params(ctx) {
        return None;
    }
    let declared = checked_declaration(sig, index)?;
    let description = ctx.call_description.as_deref()?;
    (matches!(ctx.call_guard_dispatch, Some(guards::GuardDispatch::Exact))
        || variadic_tail_value_type(sig).codegen_repr() != PhpType::Mixed
        || guards::overrides_keep_param(ctx, description, index, &declared))
    .then_some(declared)
}

/// Returns whether the call being lowered has an ordered parameter pass that binds a collector
/// left as `array<mixed>`, and a variadic whose elements it checks.
pub(super) fn binds_variadic_later(ctx: &LoweringContext<'_, '_>, sig: &FunctionSig) -> bool {
    ctx.deferred_object_param_checks.last()
        .is_some_and(|frame| frame.expression_depth == ctx.expression_depth)
        && bound_variadic_element(ctx, sig).is_some()
}

/// Returns whether collecting `tail` must leave its elements for [`bind_variadic_collector`].
pub(super) fn defers_variadic_binding(
    ctx: &LoweringContext<'_, '_>, sig: &FunctionSig, tail: &[&Expr],
) -> bool {
    let depth = ctx.expression_depth;
    if !ctx.deferred_object_param_checks.last().is_some_and(|frame| frame.expression_depth == depth) {
        return false;
    }
    let Some(element) = bound_variadic_element(ctx, sig) else {
        return false;
    };
    // An unpacked literal's elements, and named arguments, have no checker record.
    let recorded_only = matches!(ctx.scalar_guard_deferral, Some((at, false)) if at == depth);
    tail.iter().any(|item| {
        ctx.scalar_guard_arg_sites.contains(&item.span)
            || !recorded_only && super::call_arg_coercion::argument_static_type(ctx, item)
                .is_none_or(|actual| crate::types::param_binding::runtime_bind_needed(&element, &actual))
    })
}

/// Marks the variadic collector the current call just built as `array<mixed>`, still unbound.
pub(super) fn mark_unbound_collector(ctx: &mut LoweringContext<'_, '_>) {
    push_unbound_collector(ctx, false);
}

/// Marks a collector sliced from an unpacked source, whose indexed type can hide a hash: a
/// source with string keys keeps them.
pub(super) fn mark_unbound_unpacked_collector(ctx: &mut LoweringContext<'_, '_>) {
    push_unbound_collector(ctx, true);
}

/// Records the current call's unbound collector, replacing marks of calls already left.
fn push_unbound_collector(ctx: &mut LoweringContext<'_, '_>, unpacked: bool) {
    let depth = ctx.expression_depth;
    ctx.unbound_variadic_collectors.retain(|(at, _)| *at < depth);
    ctx.unbound_variadic_collectors.push((depth, unpacked));
}

/// Takes the mark left for the current call: whether its unbound collector was unpacked.
pub(super) fn take_unbound_collector(ctx: &mut LoweringContext<'_, '_>) -> Option<bool> {
    let depth = ctx.expression_depth;
    ctx.unbound_variadic_collectors.pop_if(|(at, _)| *at == depth).map(|(_, unpacked)| unpacked)
}

/// Binds every element of the `array<mixed>` collector `raw` to the declared element type and
/// returns the collector the callee reads, owned.
///
/// A positional element reports its own argument number; a named one reports the next
/// positional number without consuming it, as PHP does. An `unpacked` collector selects the
/// list or the keyed form from the runtime container.
pub(super) fn bind_variadic_collector(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, raw: LoweredValue, unpacked: bool, span: Span,
) -> LoweredValue {
    let Some(element) = bound_variadic_element(ctx, sig) else {
        return raw;
    };
    let raw_type = ctx.builder.value_php_type(raw.value);
    let keyed = !matches!(raw_type.codegen_repr(), PhpType::Array(_));
    let runtime_shape = unpacked && !keyed;

    // -- staged source; a refusal releases every published slot --
    let (raw, raw_type) = if runtime_shape {
        // Boxing records the container's real layout from its heap kind.
        (ctx.box_value_as_mixed(raw, PhpType::Mixed, Some(span)), PhpType::php_array())
    } else {
        (raw, raw_type)
    };
    let source = ctx.declare_hidden_temp(raw_type.clone());
    store_value_into_temp(ctx, &source, raw_type, raw, span);
    super::call_operand_owners::register_owned_call_operand(ctx, ctx.local_slots[&source], span);
    let result = if runtime_shape {
        bind_runtime_shaped_elements(ctx, sig, &element, &source, span)
    } else {
        bind_collected_elements(ctx, sig, &element, &source, keyed, span)
    };
    dynamic_spreads::retire_slot(ctx, &source, span);
    result
}

/// Binds the elements of the boxed container in `source` as a list or, when it has string
/// keys, as a hash behind the collector's indexed type, which is how such a call passes it.
fn bind_runtime_shaped_elements(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, element: &PhpType, source: &str, span: Span,
) -> LoweredValue {
    let collector = variadic_array_type(sig);
    let is_list = lower_expr(ctx, &builtin_call(
        "array_is_list", Expr::new(ExprKind::Variable(source.to_string()), span),
    ));
    let outcome = ctx.declare_hidden_temp(collector.clone());
    let list = ctx.builder.create_named_block("variadic.bind.list", Vec::new());
    let hash = ctx.builder.create_named_block("variadic.bind.keyed", Vec::new());
    let join = ctx.builder.create_named_block("variadic.bind.join", Vec::new());
    dynamic_spreads::conditional(ctx, is_list.value, list, hash);
    ctx.builder.position_at_end(list);
    let bound = bind_collected_elements(ctx, sig, element, source, false, span);
    store_value_into_temp(ctx, &outcome, collector.clone(), bound, span);
    dynamic_spreads::branch(ctx, join);
    ctx.builder.position_at_end(hash);
    let bound = bind_collected_elements(ctx, sig, element, source, true, span);
    let boxed = ctx.box_value_as_mixed(bound, PhpType::Mixed, Some(span));
    let payload = ctx.emit_owned_value(
        Op::MixedUnbox, vec![boxed.value], None, collector.clone(),
        Op::mixed_unbox_effects(&collector), Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, boxed, Some(span));
    store_value_into_temp(ctx, &outcome, collector, payload, span);
    dynamic_spreads::branch(ctx, join);
    ctx.builder.position_at_end(join);
    let result = ctx.load_local(&outcome, Some(span));
    let result = crate::ir_lower::ownership::acquire_if_refcounted(ctx, result, Some(span));
    ctx.builder.set_value_ownership(result.value, Ownership::Owned);
    dynamic_spreads::release_slot_keeping_owner(ctx, &outcome, span);
    result
}

/// Binds each element of the container in the published slot `source` and returns the owned
/// collector: a hash with the source's keys when `keyed`, else a list.
fn bind_collected_elements(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, element: &PhpType, source: &str, keyed: bool,
    span: Span,
) -> LoweredValue {
    let value_type = variadic_tail_value_type(sig);
    let bound_type = if keyed {
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(value_type.clone()) }
    } else {
        variadic_array_type(sig)
    };
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let read = |array: &str, index: &str| Expr::new(ExprKind::ArrayAccess {
        array: Box::new(variable(array)), index: Box::new(variable(index)),
    }, span);
    let integer = |value: i64| Expr::new(ExprKind::IntLiteral(value), span);
    let first = 1 + sig.params.iter()
        .take(crate::types::signatures::variadic_param_index(sig).unwrap_or_default())
        .filter(|(name, _)| name != crate::func_args::HIDDEN_ARGC_PARAM && name != crate::func_args::HIDDEN_ARGS_PARAM)
        .count();

    // -- bound collector and cursor --
    let empty = Expr::new(if keyed { ExprKind::ArrayLiteralAssoc(Vec::new()) } else {
        ExprKind::ArrayLiteral(Vec::new())
    }, span);
    let bound = dynamic_spreads::initialize_owned_slot(ctx, bound_type, &empty);
    let index = dynamic_spreads::initialize_slot(ctx, PhpType::Int, &integer(0));
    let number = dynamic_spreads::initialize_slot(ctx, PhpType::Int, &integer(first as i64));
    let count = dynamic_spreads::initialize_slot(ctx, PhpType::Int, &builtin_call("count", variable(source)));
    let keys = keyed.then(|| dynamic_spreads::initialize_owned_slot(
        ctx, PhpType::Mixed, &builtin_call("array_keys", variable(source)),
    ));
    // The hash write only borrows a key read from an ordinary local; a temporary's read would
    // hand over the slot's reference.
    let key = keyed.then(|| {
        let slot = ctx.declare_synthetic_php_local(PhpType::Mixed);
        store_expr_into_temp(ctx, &slot, PhpType::Mixed, &Expr::new(ExprKind::Null, span), span);
        super::call_operand_owners::register_owned_call_operand(ctx, ctx.local_slots[&slot], span);
        slot
    });
    let item = dynamic_spreads::initialize_owned_slot(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span));
    let converted = dynamic_spreads::initialize_owned_slot(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span));
    let head = ctx.builder.create_named_block("variadic.bind.head", Vec::new());
    let body = ctx.builder.create_named_block("variadic.bind.element", Vec::new());
    let done = ctx.builder.create_named_block("variadic.bind.done", Vec::new());
    dynamic_spreads::branch(ctx, head);
    ctx.builder.position_at_end(head);
    let at = ctx.load_local(&index, Some(span));
    let end = ctx.load_local(&count, Some(span));
    let more = dynamic_spreads::compare_ints(ctx, at.value, end.value, CmpPredicate::Slt, span);
    dynamic_spreads::conditional(ctx, more.value, body, done);

    // -- bind one element, then store it in the callee's element layout --
    ctx.builder.position_at_end(body);
    let entry = match (&keys, &key) {
        (Some(keys), Some(key)) => {
            store_expr_into_temp(ctx, key, PhpType::Mixed, &read(keys, &index), span);
            read(source, key)
        }
        _ => read(source, &index),
    };
    store_expr_into_temp(ctx, &item, PhpType::Mixed, &entry, span);
    let callable = ctx.call_description.clone().unwrap_or_default();
    let label = guards::guard_callee_label(ctx, &callable);
    let value = ctx.load_local(&item, Some(span));
    let position = ctx.load_local(&number, Some(span));
    let declared_at = guards::param_decl_site(&callable, first - 1).unwrap_or(span);
    let suffix = refusal_suffix(ctx, &callable, span);
    let cell = emit_bind(ctx, value, element, BindSite {
        prefix: format!(
            "{label}(): Argument #{} must be of type {}, ",
            crate::types::param_binding::PARAM_POSITION_MARK,
            crate::types::diagnostic_names::php_type_name(element),
        ),
        suffix,
        position: Some(position.value),
        dispatched: false,
        receiver: None,
        span,
        site: declared_at,
    });
    store_value_into_temp(ctx, &converted, PhpType::Mixed, cell, span);
    let (stored, payload) = bound_element_storage(ctx, &converted, &value_type, span);
    let store = match &key {
        Some(key) => StmtKind::ArrayAssign { array: bound.clone(), index: variable(key), value: stored },
        None => StmtKind::ArrayPush { array: bound.clone(), value: stored },
    };
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(store, span));
    if let Some(payload) = payload {
        // The collector holds its own reference; the last element must not outlive the call.
        dynamic_spreads::release_slot_keeping_owner(ctx, &payload, span);
    }
    let step = match &key {
        // `Argument #N` counts positional elements only: a string key leaves the number alone.
        Some(key) => lower_expr(ctx, &Expr::new(ExprKind::Cast {
            target: CastType::Int, expr: Box::new(builtin_call("is_int", variable(key))),
        }, span)),
        None => emit_i64_at_span(ctx, 1, span),
    };
    advance_counter(ctx, &number, step, span);
    let one = emit_i64_at_span(ctx, 1, span);
    advance_counter(ctx, &index, one, span);
    dynamic_spreads::branch(ctx, head);

    // -- hand the collector to the call and drop the staged cells --
    ctx.builder.position_at_end(done);
    let result = ctx.load_local(&bound, Some(span));
    let result = crate::ir_lower::ownership::acquire_if_refcounted(ctx, result, Some(span));
    ctx.builder.set_value_ownership(result.value, Ownership::Owned);
    for slot in [Some(converted), Some(item), key, keys, Some(bound)].into_iter().flatten() {
        dynamic_spreads::retire_slot(ctx, &slot, span);
    }
    result
}

/// Builds a call to a builtin the binding itself needs.
///
/// It has no source position: at the user call's span, lowering would read the checker's result
/// type for that call (`call_user_func()`'s, say) as this one's.
fn builtin_call(name: &str, argument: Expr) -> Expr {
    Expr::new(ExprKind::FunctionCall {
        name: Name::from_parts(NameKind::FullyQualified, vec![name.to_string()]), args: vec![argument],
    }, Span::dummy())
}

/// Adds `step` to the integer counter in `slot`; an element count cannot overflow it.
fn advance_counter(ctx: &mut LoweringContext<'_, '_>, slot: &str, step: LoweredValue, span: Span) {
    let current = ctx.load_local(slot, Some(span));
    let next = ctx.emit_value(
        Op::IAdd, vec![current.value, step.value], None, PhpType::Int, Op::IAdd.default_effects(), Some(span),
    );
    ctx.store_local(slot, next, PhpType::Int, Some(span));
}

/// Returns an expression reading the bound cell in `cell` in the collector's element layout,
/// and the temporary slot the caller releases once a heap payload is stored.
fn bound_element_storage(
    ctx: &mut LoweringContext<'_, '_>, cell: &str, element: &PhpType, span: Span,
) -> (Expr, Option<String>) {
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let target = match element.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar => return (variable(cell), None),
        PhpType::Int => CastType::Int,
        PhpType::Float => CastType::Float,
        PhpType::Str => CastType::String,
        PhpType::Bool | PhpType::False => CastType::Bool,
        _ => {
            let boxed = ctx.load_local(cell, Some(span));
            let payload = ctx.emit_owned_value(
                Op::MixedUnbox, vec![boxed.value], None, element.clone(),
                Op::mixed_unbox_effects(element), Some(span),
            );
            let slot = ctx.declare_hidden_temp(element.clone());
            store_value_into_temp(ctx, &slot, element.clone(), payload, span);
            return (variable(&slot), Some(slot));
        }
    };
    (Expr::new(ExprKind::Cast { target, expr: Box::new(variable(cell)) }, span), None)
}
