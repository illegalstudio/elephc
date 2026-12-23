//! Purpose:
//! Materializes runtime unpack streams for fixed signatures, declared variadics and hidden
//! argument collectors.
//!
//! Called from:
//! - Shared signature-based argument lowering and statically selected builtin callable targets.
//!
//! Key details:
//! - Consumes the shared source plan, then binds runtime keys without discarding named arguments.
//! - Preserve-values builtins retain optional null slots and defer coercion to their coordinator,
//!   except one that binds its arguments at run time (`RuntimeFnId::binds_arguments_at_runtime`):
//!   it reads a null slot as a passed `null`, so an omitted optional parameter takes its default.
//! - Iterator sources and argument values stay in rooted slots across later evaluation and throws.
//! - What a declared variadic collects is gathered in one boxed array, then checked and
//!   converted by `variadic_unpack_tail` once the regular parameters are bound.
//! - Logical read nullability does not make a native unpack source use this boxed binder.

use super::*;

/// Tracks runtime parameter occupancy separately from the next positional argument index.
struct SpreadBindings {
    slots: Vec<String>,
    filled: Vec<String>,
    next: String,
    named: String,
    actual: String,
    collector: Option<String>,
    /// Boxed array of what a declared variadic collects: a list, or a hash once a name joins it.
    tail: Option<String>,
    /// Whether `actual` is read: by a hidden collector, or by a variadic callee's hidden count.
    counts_arguments: bool,
    /// Whether binding errors name the parameter, as PHP does for user code.
    names_parameters: bool,
    span: Span,
}

/// An evaluated argument stays rooted until every source expression has completed.
enum StagedSpreadArgument {
    Spread(String),
    Named(usize, String),
    /// A written `name: value` no parameter takes, which a declared variadic collects.
    Extra(String, String),
    Positional(String),
}

/// Lowers the arguments of a call to a user function, method, constructor or closure.
///
/// A source declared `array` has packed-or-hash `mixed` storage, so its keys are known only at
/// run time: such an unpack is walked and bound parameter by parameter before the call. Every
/// other argument list takes the shared signature-based lowering.
pub(super) fn lower_user_call_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<ValueId> {
    // The flag describes this call, not one nested in an argument the binder evaluates.
    let unrecorded_sources = std::mem::take(&mut ctx.scalar_guards_unrecorded);
    if let Some(operands) = sig.and_then(|sig| bind_boxed_spread_args(ctx, sig, args, "", false, true)) {
        return operands;
    }
    ctx.scalar_guards_unrecorded = unrecorded_sources;
    lower_args_with_signature(ctx, sig, args)
}

/// Returns whether a call unpacks an array into the declared by-value variadic of `sig` whose
/// keys and values only the run-time binder can place.
///
/// A list of one concrete type keeps the signature-based lowering, and so does a variadic whose
/// storage is narrower than the values an unpack can hold: the checker boxes every other one.
pub(super) fn binds_unpack_into_variadic(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> bool {
    if sig.variadic.is_none()
        || crate::func_args::sig_collects_surplus_args(sig)
        || sig.ref_params.iter().any(|by_ref| *by_ref)
        || variadic_tail_value_type(sig).codegen_repr() != PhpType::Mixed
    {
        return false;
    }
    let Some(first) = args.first() else { return false };
    // The plan already turned literal unpacks into ordinary arguments.
    crate::types::call_args::plan_call_args(sig, args, first.span, false, true).is_ok_and(|plan| {
        plan.source_args.iter().any(|arg| {
            matches!(&arg.kind, ExprKind::Spread(source) if nested_spread_assoc_literal(source)
                || forwards_collected_names(ctx, source)
                || matches!(
                    spread_source_storage_type_for_ir(ctx, source).codegen_repr(),
                    PhpType::Mixed | PhpType::AssocArray { .. }
                ))
        })
    })
}

/// Returns whether `source` is the enclosing function's own variadic, stored so that it may hold
/// named arguments: forwarding it (`g(...$rest)`) has to pass them on by name.
fn forwards_collected_names(ctx: &LoweringContext<'_, '_>, source: &Expr) -> bool {
    let ExprKind::Variable(name) = &source.kind else { return false };
    ctx.builder.function().params.iter()
        .any(|param| param.variadic && !param.by_ref && param.name == *name)
        && matches!(
            spread_source_storage_type_for_ir(ctx, source).codegen_repr(),
            PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed
        )
}

/// Lowers unpack sources for by-value fixed signatures and compiler-owned surplus collectors.
pub(super) fn lower_boxed_spread_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    builtin: &str,
    preserve_values: bool,
) -> Option<Vec<ValueId>> {
    bind_boxed_spread_args(ctx, sig, args, builtin, preserve_values, false)
}

/// Binds runtime unpack sources, or returns `None` before evaluating anything.
///
/// `user_call` selects PHP's rules for user code: an omitted optional parameter takes its
/// default, and surplus positional arguments are evaluated and ignored.
fn bind_boxed_spread_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    builtin: &str,
    preserve_values: bool,
    user_call: bool,
) -> Option<Vec<ValueId>> {
    let hidden = crate::func_args::sig_collects_surplus_args(sig);
    let variadic = sig.variadic.is_some() && !hidden;
    if variadic && !(user_call && binds_unpack_into_variadic(ctx, sig, args))
        || sig.ref_params.iter().any(|by_ref| *by_ref)
        || !hidden && !preserve_values && !user_call && sig.defaults.iter().any(Option::is_some)
        || !variadic && crate::func_args::sig_has_hidden_argc_param(sig)
        || !args.iter().any(|arg| match &arg.kind {
            ExprKind::Spread(source) => {
                hidden || preserve_values || variadic
                    || spread_source_storage_type_for_ir(ctx, source).codegen_repr() == PhpType::Mixed
                    || nested_spread_assoc_literal(source)
                    || forwards_collected_names(ctx, source)
            }
            _ => false,
        })
    {
        return None;
    }
    let span = args.first()?.span;
    let plan = crate::types::call_args::plan_call_args(sig, args, span, false, variadic).ok()?;
    let mut staged = Vec::with_capacity(plan.source_args.len());
    for arg in &plan.source_args {
        staged.push(match &arg.kind {
            ExprKind::Spread(source) => StagedSpreadArgument::Spread(root_value(ctx, source)),
            ExprKind::NamedArg { name, value } => {
                let index = crate::types::call_args::named_param_index(sig, crate::types::call_args::regular_param_count(sig), name);
                let value = root_value(ctx, value);
                match index {
                    Some(index) => StagedSpreadArgument::Named(index, value),
                    None if variadic => StagedSpreadArgument::Extra(name.to_string(), value),
                    None => unreachable!("shared planner validated fixed named argument"),
                }
            }
            _ => StagedSpreadArgument::Positional(root_value(ctx, arg)),
        });
    }
    let mut state = SpreadBindings {
        slots: Vec::new(), filled: Vec::new(),
        next: initialize_slot(ctx, PhpType::Int, &Expr::new(ExprKind::IntLiteral(0), span)),
        named: initialize_slot(ctx, PhpType::Bool, &Expr::new(ExprKind::BoolLiteral(false), span)),
        actual: initialize_slot(ctx, PhpType::Int, &Expr::new(ExprKind::IntLiteral(0), span)),
        collector: hidden.then(|| initialize_owned_slot(ctx, variadic_array_type(sig),
            &Expr::new(ExprKind::ArrayLiteral(if crate::func_args::sig_collects_optional_arg_count(sig) {
                vec![Expr::new(ExprKind::IntLiteral(0), span)]
            } else { Vec::new() }), span))),
        tail: variadic.then(|| initialize_owned_slot(ctx, PhpType::Mixed,
            &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span))),
        counts_arguments: hidden || crate::func_args::sig_has_hidden_argc_param(sig),
        names_parameters: hidden || user_call,
        span,
    };
    for _ in 0..crate::types::call_args::regular_param_count(sig) {
        state
            .slots
            .push(initialize_owned_slot(
                ctx,
                PhpType::Mixed,
                &Expr::new(ExprKind::Null, span),
            ));
        state.filled.push(initialize_slot(ctx, PhpType::Bool, &Expr::new(ExprKind::BoolLiteral(false), span)));
    }
    for arg in &staged {
        match arg {
            StagedSpreadArgument::Spread(source) => lower_source(ctx, sig, &state, source),
            StagedSpreadArgument::Named(index, value) => bind_named(ctx, sig, &state, *index, value),
            StagedSpreadArgument::Extra(name, value) => {
                let key = Expr::new(ExprKind::StringLiteral(name.clone()), span);
                collect_extra_named(ctx, &state, &key, value);
            }
            StagedSpreadArgument::Positional(value) => bind_positional(ctx, &state, value),
        }
    }
    if !hidden && !user_call {
        let count = ctx.load_local(&state.next, Some(span));
        let max = emit_i64_at_span(ctx, state.slots.len() as i64, span);
        let valid = compare_ints(ctx, count.value, max.value, CmpPredicate::Sle, span);
        require(ctx, valid, "ArgumentCountError", &format!("{builtin}(): Too many arguments for unpacked call"), span);
    }
    // A fixed user signature binds its parameters in PHP's order: a parameter skipped before a
    // bound one fails first ("not passed"), then each parameter is either missing (too few
    // arguments) or checked against its declared scalar type, so a `TypeError` for an earlier
    // parameter precedes the `ArgumentCountError` for a later missing one.
    let check_in_order = !hidden && !preserve_values;
    let mut converted: Vec<Option<ValueId>> = vec![None; state.slots.len()];
    let mut guarded = vec![false; state.slots.len()];
    let mut object_checked = vec![false; state.slots.len()];
    let mut string_slots: Vec<Option<String>> = vec![None; state.slots.len()];
    let bound = check_in_order.then(|| emit_unpassed_parameter_checks(ctx, sig, &state, span));
    // Its binder deprecates a null slot as PHP does a passed `null`: an omitted optional
    // parameter gets its default instead.
    let defaults_omitted = hidden
        || preserve_values && super::function_calls::builtin_binds_arguments_at_runtime(builtin);
    let required = crate::types::call_args::required_param_count(sig);
    let arity = if required == state.slots.len() && !variadic { "exactly" } else { "at least" };
    for (index, filled) in state.filled.iter().enumerate() {
        if defaults_omitted || user_call {
            if let Some(Some(default)) = sig.defaults.get(index) {
                let ready = ctx.load_local(filled, Some(span));
                let done = ctx.builder.create_named_block("spread.default.done", Vec::new());
                let missing = ctx.builder.create_named_block("spread.default.missing", Vec::new());
                conditional(ctx, ready.value, done, missing);
                ctx.builder.position_at_end(missing);
                store_expr_into_temp(ctx, &state.slots[index], PhpType::Mixed, default, span);
                branch(ctx, done);
                ctx.builder.position_at_end(done);
                if check_in_order {
                    // PHP fills a default at the parameter's own turn, between its neighbours'
                    // checks; the value still needs the parameter's storage conversion.
                    bind_slot_in_order(
                        ctx, sig, &state, index, span,
                        &mut converted, &mut guarded, &mut object_checked, &mut string_slots,
                    );
                }
                continue;
            }
        }
        if preserve_values && sig.defaults.get(index).is_some_and(Option::is_some) {
            continue;
        }
        let ready = ctx.load_local(filled, Some(span));
        match (&bound, ctx.call_description.clone()) {
            (Some(bound), Some(callee)) => {
                // PHP's arity message: every earlier parameter is bound, so the count of bound
                // parameters is the count passed.
                let ok = ctx.builder.create_named_block("spread.arity.ok", Vec::new());
                let missing = ctx.builder.create_named_block("spread.arity.missing", Vec::new());
                conditional(ctx, ready.value, ok, missing);
                ctx.builder.position_at_end(missing);
                let line = ctx.call_site_span.unwrap_or(span).line;
                let file = ctx.source_path().unwrap_or("unknown").to_string();
                let text = |text: String| Expr::new(ExprKind::StringLiteral(text), span);
                let concat = |left: Expr, right: Expr| Expr::new(ExprKind::BinaryOp {
                    left: Box::new(left), op: BinOp::Concat, right: Box::new(right),
                }, span);
                let message = concat(
                    concat(
                        text(format!("Too few arguments to function {callee}(), ")),
                        Expr::new(ExprKind::Variable(bound.clone()), span),
                    ),
                    text(format!(
                        " passed in {file} on line {line} and {arity} {required} expected",
                    )),
                );
                throw_expression(ctx, "ArgumentCountError", message, span);
                ctx.builder.position_at_end(ok);
            }
            _ => require(ctx, ready, "ArgumentCountError", "Too few arguments for unpacked call", span),
        }
        if check_in_order {
            bind_slot_in_order(
                ctx, sig, &state, index, span,
                &mut converted, &mut guarded, &mut object_checked, &mut string_slots,
            );
        }
    }
    // PHP checks what the variadic collects after every regular parameter.
    if let Some(tail) = &state.tail {
        super::variadic_unpack_tail::bind_unpacked_tail(ctx, sig, tail, span);
    }
    if string_slots.iter().any(Option::is_some) {
        // A converted `Stringable` is no longer an operand, so releasing it (or the spread
        // source holding its last reference) can run a destructor that throws. Release them
        // here, while every slot is still published: the release clears each slot first, so the
        // unwinder still owns the converted strings and the bound values, and the retirements
        // below release nothing that can throw before the operands are published.
        for (index, string_slot) in string_slots.iter().enumerate() {
            if string_slot.is_some() {
                release_slot_keeping_owner(ctx, &state.slots[index], span);
            }
        }
        for arg in staged.iter().rev() {
            let (StagedSpreadArgument::Spread(source)
            | StagedSpreadArgument::Named(_, source)
            | StagedSpreadArgument::Extra(_, source)
            | StagedSpreadArgument::Positional(source)) = arg;
            release_slot_keeping_owner(ctx, source, span);
        }
    }
    let mut operands = Vec::with_capacity(state.slots.len());
    for (index, slot) in state.slots.iter().enumerate() {
        if let Some(value) = converted[index] {
            operands.push(value);
            continue;
        }
        let slot = string_slots[index].as_ref().unwrap_or(slot);
        let value = ctx.load_local(slot, Some(span));
        let owned = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
        ctx.builder.set_value_ownership(owned.value, Ownership::Owned);
        operands.push(owned.value);
    }
    if let Some(collector) = &state.collector {
        if crate::func_args::sig_collects_optional_arg_count(sig) {
            let update = Stmt::new(StmtKind::ArrayAssign {
                array: collector.clone(),
                index: Expr::new(ExprKind::IntLiteral(0), span),
                value: Expr::new(ExprKind::Variable(state.actual.clone()), span),
            }, span);
            crate::ir_lower::stmt::lower_stmt(ctx, &update);
        }
        let value = ctx.load_local(collector, Some(span));
        let owned = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
        ctx.builder.set_value_ownership(owned.value, Ownership::Owned);
        operands.push(owned.value);
        retire_slot(ctx, collector, span);
    }
    if let Some(tail) = &state.tail {
        if crate::func_args::sig_has_hidden_argc_param(sig) {
            operands.push(ctx.load_local(&state.actual, Some(span)).value);
        }
        // The callee reads the collector through its runtime heap kind, so one operand type
        // carries both the list and the hash.
        let boxed = ctx.load_local(tail, Some(span));
        let container = PhpType::Array(Box::new(PhpType::Mixed));
        let effects = Op::mixed_unbox_effects(&container);
        operands.push(ctx.emit_owned_value(
            Op::MixedUnbox, vec![boxed.value], None, container, effects, Some(span),
        ).value);
        retire_slot(ctx, tail, span);
    }
    for slot in state.slots.into_iter().rev() {
        retire_slot(ctx, &slot, span);
    }
    for slot in string_slots.into_iter().flatten().rev() {
        retire_slot(ctx, &slot, span);
    }
    for arg in staged.into_iter().rev() {
        let source = match arg {
            StagedSpreadArgument::Spread(source)
            | StagedSpreadArgument::Named(_, source)
            | StagedSpreadArgument::Extra(_, source)
            | StagedSpreadArgument::Positional(source) => source,
        };
        retire_slot(ctx, &source, span);
    }
    Some(if preserve_values { operands } else { {
        // Parameters checked in order above only keep their ordinary conversion here.
        let sources = (0..operands.len())
            .map(|index| if guarded.get(index).copied().unwrap_or(false) {
                super::scalar_param_guards::GuardSource::Skip
            } else {
                super::scalar_param_guards::GuardSource::Unrecorded
            })
            .collect::<Vec<_>>();
        coerce_boxed_operands_to_params(ctx, sig, operands, span, &sources, &object_checked)
    } })
}

/// Checks and converts bound parameter `index` at its turn, as PHP does while entering the callee.
///
/// An `int`/`float` check leaves the converted scalar in `converted`, a converted string goes to
/// its own published slot in `string_slots`, and `guarded` / `object_checked` record what the
/// final storage conversion must not check again.
#[allow(clippy::too_many_arguments)]
fn bind_slot_in_order(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    state: &SpreadBindings,
    index: usize,
    span: Span,
    converted: &mut [Option<ValueId>],
    guarded: &mut [bool],
    object_checked: &mut [bool],
    string_slots: &mut [Option<String>],
) {
    // The rooted slot keeps the value alive if the check throws; the check borrows it.
    let value = ctx.load_local(&state.slots[index], Some(span));
    // A class-like parameter is checked at its turn too, so an earlier scalar
    // parameter's refusal (or `Stringable` conversion) comes first, as in PHP.
    if super::call_arg_coercion::boxed_slot_object_param(sig, index) {
        super::call_arg_coercion::check_boxed_slot_object_param(ctx, sig, index, value, span);
        object_checked[index] = true;
    }
    // The callee checks a `callable` parameter on entry, after every conversion done here.
    if matches!(sig.params[index].1, PhpType::DeclaredCallable) {
        let check = crate::ir_lower::context::DeferredObjectParamCheck {
            index, span, reference_local: None, callable: true,
        };
        super::call_arg_coercion::run_deferred_param_check(ctx, sig, &check, value.value);
    }
    let source = super::scalar_param_guards::GuardSource::Unrecorded;
    if super::scalar_param_guards::guarded_scalar_param(ctx, sig, index, value.value, source).is_some() {
        guarded[index] = true;
        let guard_span = ctx.call_site_span.unwrap_or(span);
        converted[index] = super::scalar_param_guards::guard_scalar_param(
            ctx, sig, index, value, source, guard_span, false, &[],
        ).map(|value| value.value);
        if converted[index].is_none() && sig.params[index].1.codegen_repr() == PhpType::Str {
            // PHP converts an accepted argument while binding it, before the next
            // parameter is checked: a `Stringable`'s `__toString()` runs (and may throw)
            // ahead of a later parameter's TypeError. The string is rooted in its own
            // slot, so a later throw releases it.
            let string = coerce_to_string_at_span(ctx, value, Some(guard_span));
            let string_slot = ctx.declare_hidden_temp(PhpType::Str);
            store_value_into_temp(ctx, &string_slot, PhpType::Str, string, span);
            register_owned_call_operand(ctx, ctx.local_slots[&string_slot], span);
            string_slots[index] = Some(string_slot);
        }
    }
}

/// Throws PHP's "not passed" `ArgumentCountError` for a parameter the unpacked arguments
/// skipped while binding a later one (`f(...['t' => $x])` leaves `$s` unpassed), before any
/// parameter is checked. A missing TRAILING parameter is reported later, in parameter order.
///
/// Returns the slot holding one past the last bound parameter, which is also the number of
/// arguments passed once no parameter before it was skipped.
fn emit_unpassed_parameter_checks(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    state: &SpreadBindings,
    span: Span,
) -> String {
    let count = state.filled.len();
    let bound = initialize_slot(ctx, PhpType::Int, &Expr::new(ExprKind::IntLiteral(0), span));
    for index in 0..count {
        let filled = ctx.load_local(&state.filled[index], Some(span));
        let set = ctx.builder.create_named_block("spread.bound.set", Vec::new());
        let next = ctx.builder.create_named_block("spread.bound.next", Vec::new());
        conditional(ctx, filled.value, set, next);
        ctx.builder.position_at_end(set);
        let extent = emit_i64_at_span(ctx, index as i64 + 1, span);
        ctx.store_local(&bound, extent, PhpType::Int, Some(span));
        branch(ctx, next);
        ctx.builder.position_at_end(next);
    }
    for index in 0..count.saturating_sub(1) {
        if sig.defaults.get(index).is_some_and(Option::is_some) {
            continue;
        }
        let filled = ctx.load_local(&state.filled[index], Some(span));
        let check = ctx.builder.create_named_block("spread.unpassed.check", Vec::new());
        let ok = ctx.builder.create_named_block("spread.unpassed.ok", Vec::new());
        conditional(ctx, filled.value, ok, check);
        ctx.builder.position_at_end(check);
        let position = emit_i64_at_span(ctx, index as i64, span);
        let last = ctx.load_local(&bound, Some(span));
        let trailing = compare_ints(ctx, position.value, last.value, CmpPredicate::Sge, span);
        let message = match &ctx.call_description {
            Some(callee) => format!("{callee}(): Argument #{} (${}) not passed", index + 1, sig.params[index].0),
            None => "Too few arguments for unpacked call".to_string(),
        };
        require(ctx, trailing, "ArgumentCountError", &message, span);
        branch(ctx, ok);
        ctx.builder.position_at_end(ok);
    }
    bound
}

/// Returns true for an unpack source that is a keyed literal carrying a nested `...$source`.
///
/// The parser files that shape as `ExprKind::ArrayLiteralMixed`. The nested source contributes
/// keys that are unknown until the literal is built, so the static named-argument expansion
/// declines the whole unpack and the signature-ordered lowerings below it only ever see one
/// opaque argument. The runtime walk is therefore the only lowering that can bind this shape,
/// and it does so after evaluating the literal exactly once.
fn nested_spread_assoc_literal(source: &Expr) -> bool {
    matches!(source.kind, ExprKind::ArrayLiteralMixed(_))
}

/// Stores an expression in a rooted slot whose boxed layout does not depend on its current value.
fn root_value(ctx: &mut LoweringContext<'_, '_>, expr: &Expr) -> String {
    initialize_owned_slot(ctx, PhpType::Mixed, expr)
}

/// Creates and publishes a refcounted temporary for same-frame exception cleanup.
pub(super) fn initialize_owned_slot(
    ctx: &mut LoweringContext<'_, '_>,
    ty: PhpType,
    expr: &Expr,
) -> String {
    let name = initialize_slot(ctx, ty, expr);
    register_owned_call_operand(ctx, ctx.local_slots[&name], expr.span);
    name
}

/// Creates a compiler-private local and initializes it using ordinary retaining-store semantics.
fn initialize_slot(ctx: &mut LoweringContext<'_, '_>, ty: PhpType, expr: &Expr) -> String {
    let slot = ctx.declare_hidden_temp(ty.clone());
    store_expr_into_temp(ctx, &slot, ty, expr, expr.span);
    slot
}

/// Retires one published temporary after all consumers have acquired their own references.
pub(super) fn retire_slot(ctx: &mut LoweringContext<'_, '_>, slot: &str, span: Span) {
    retire_owned_call_operand(ctx, ctx.local_slots[slot], span);
}

/// Releases a published temporary early, leaving its (now empty) owner record for `retire_slot`.
fn release_slot_keeping_owner(ctx: &mut LoweringContext<'_, '_>, slot: &str, span: Span) {
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(ctx.local_slots[slot])),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
}

/// Iterates the boxed array in `source_slot` with the normal runtime iterator, preserving sparse
/// and named keys: `visit` lowers the body from the rooted slots holding the key and the value.
pub(super) fn walk_boxed_array(
    ctx: &mut LoweringContext<'_, '_>,
    source_slot: &str,
    span: Span,
    visit: impl FnOnce(&mut LoweringContext<'_, '_>, &str, &str),
) {
    let source = ctx.load_local(source_slot, Some(span));
    let (iterator, iterator_owner, _) = ctx.emit_iter_start(source, false, span);
    let key_slot = initialize_owned_slot(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span));
    let value_slot = initialize_owned_slot(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span));
    let header = ctx.builder.create_named_block("spread.iter.next", Vec::new());
    let body = ctx.builder.create_named_block("spread.iter.body", Vec::new());
    let exit = ctx.builder.create_named_block("spread.iter.exit", Vec::new());
    branch(ctx, header);
    ctx.builder.position_at_end(header);
    let next = ctx.emit_value(Op::IterNext, vec![iterator.value], None, PhpType::Bool,
        Op::IterNext.default_effects(), Some(span));
    conditional(ctx, next.value, body, exit);
    ctx.builder.position_at_end(body);
    for (op, slot) in [(Op::IterCurrentKey, &key_slot), (Op::IterCurrentValue, &value_slot)] {
        let value = ctx.emit_value(op, vec![iterator.value], None, PhpType::Mixed,
            op.default_effects(), Some(span));
        ctx.store_local(slot, value, PhpType::Mixed, Some(span));
    }
    visit(ctx, &key_slot, &value_slot);
    // Keep the slot layouts stable across the loop backedge. The next iteration's
    // stores release these values, and the exit path retires the final pair.
    branch(ctx, header);
    ctx.builder.position_at_end(exit);
    retire_slot(ctx, &value_slot, span);
    retire_slot(ctx, &key_slot, span);
    if let Some(slot) = iterator_owner {
        ctx.retire_iter_start_owner(slot, span);
    }
}

/// Binds every element of one unpacked source, by position or by name.
fn lower_source(ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, state: &SpreadBindings, source_slot: &str) {
    walk_boxed_array(ctx, source_slot, state.span, |ctx, key_slot, value_slot| {
        bind_source_element(ctx, sig, state, key_slot, value_slot);
    });
}

/// Binds one unpacked element: a string key names a parameter, any other key takes the next
/// position.
fn bind_source_element(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    state: &SpreadBindings,
    key_slot: &str,
    value_slot: &str,
) {
    let key = Expr::new(ExprKind::Variable(key_slot.to_string()), state.span);
    let is_string = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("is_string"), args: vec![key.clone()],
    }, state.span);
    let is_string = lower_expr(ctx, &is_string);
    let named = ctx.builder.create_named_block("spread.key.named", Vec::new());
    let positional = ctx.builder.create_named_block("spread.key.positional", Vec::new());
    let done = ctx.builder.create_named_block("spread.key.done", Vec::new());
    conditional(ctx, is_string.value, named, positional);
    ctx.builder.position_at_end(positional);
    bind_positional(ctx, state, value_slot);
    branch(ctx, done);
    ctx.builder.position_at_end(named);
    for (index, (name, _)) in sig.params.iter().take(state.slots.len()).enumerate() {
        let matches = Expr::new(ExprKind::BinaryOp {
            left: Box::new(key.clone()), op: BinOp::StrictEq,
            right: Box::new(Expr::new(ExprKind::StringLiteral(name.clone()), state.span)),
        }, state.span);
        let matches = lower_expr(ctx, &matches);
        let matched = ctx.builder.create_named_block("spread.name.match", Vec::new());
        let other = ctx.builder.create_named_block("spread.name.next", Vec::new());
        conditional(ctx, matches.value, matched, other);
        ctx.builder.position_at_end(matched);
        bind_named(ctx, sig, state, index, value_slot);
        branch(ctx, done);
        ctx.builder.position_at_end(other);
    }
    if state.tail.is_some() {
        collect_extra_named(ctx, state, &key, value_slot);
        branch(ctx, done);
    } else if state.names_parameters {
        let message = Expr::new(ExprKind::BinaryOp {
            left: Box::new(Expr::new(ExprKind::StringLiteral("Unknown named parameter $".to_string()), state.span)),
            op: BinOp::Concat, right: Box::new(key),
        }, state.span);
        throw_expression(ctx, "Error", message, state.span);
    } else {
        throw(ctx, "Error", "Unknown named parameter in unpacked call", state.span);
    }
    ctx.builder.position_at_end(done);
}

/// Collects a named value no parameter takes under its name, refusing a name already collected.
fn collect_extra_named(ctx: &mut LoweringContext<'_, '_>, state: &SpreadBindings, key: &Expr, value: &str) {
    let Some(tail) = state.tail.clone() else { return };
    let span = state.span;
    let taken = lower_expr(ctx, &Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("array_key_exists"),
        args: vec![key.clone(), Expr::new(ExprKind::Variable(tail.clone()), span)],
    }, span));
    let free = ctx.builder.create_named_block("spread.extra.free", Vec::new());
    let duplicate = ctx.builder.create_named_block("spread.extra.duplicate", Vec::new());
    conditional(ctx, taken.value, duplicate, free);
    ctx.builder.position_at_end(duplicate);
    let concat = |left: Expr, right: Expr| Expr::binop(left, BinOp::Concat, right);
    let message = concat(
        concat(Expr::string_lit("Named parameter $"), key.clone()),
        Expr::string_lit(" overwrites previous argument"),
    );
    throw_expression(ctx, "Error", message, span);
    ctx.builder.position_at_end(free);
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::ArrayAssign {
        array: tail,
        index: key.clone(),
        value: Expr::new(ExprKind::Variable(value.to_string()), span),
    }, span));
    set_flag(ctx, &state.named, span);
}

/// Binds a string-keyed value after checking that the parameter has not already been populated.
fn bind_named(ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, state: &SpreadBindings, index: usize, value: &str) {
    let occupied = ctx.load_local(&state.filled[index], Some(state.span));
    let zero = emit_i64_at_span(ctx, 0, state.span);
    let free = compare_ints(ctx, occupied.value, zero.value, CmpPredicate::Eq, state.span);
    let message = if state.names_parameters {
        format!("Named parameter ${} overwrites previous argument", sig.params[index].0)
    } else { "Named parameter overwrites previous argument".to_string() };
    require(ctx, free, "Error", &message, state.span);
    bind_slot(ctx, state, index, value);
    let extent = emit_i64_at_span(ctx, index as i64 + 1, state.span);
    extend_actual_count(ctx, state, extent);
    set_flag(ctx, &state.named, state.span);
}

/// Binds by iteration order rather than numeric key and counts surplus positional arguments.
fn bind_positional(ctx: &mut LoweringContext<'_, '_>, state: &SpreadBindings, value: &str) {
    let named = ctx.load_local(&state.named, Some(state.span));
    let zero = emit_i64_at_span(ctx, 0, state.span);
    let allowed = compare_ints(ctx, named.value, zero.value, CmpPredicate::Eq, state.span);
    require(ctx, allowed, "Error", "Cannot use positional argument after named argument during unpacking", state.span);
    let next = ctx.load_local(&state.next, Some(state.span));
    let done = ctx.builder.create_named_block("spread.position.done", Vec::new());
    for index in 0..state.slots.len() {
        let candidate = emit_i64_at_span(ctx, index as i64, state.span);
        let matches = compare_ints(ctx, next.value, candidate.value, CmpPredicate::Eq, state.span);
        let matched = ctx.builder.create_named_block("spread.position.match", Vec::new());
        let other = ctx.builder.create_named_block("spread.position.next", Vec::new());
        conditional(ctx, matches.value, matched, other);
        ctx.builder.position_at_end(matched);
        bind_slot(ctx, state, index, value);
        branch(ctx, done);
        ctx.builder.position_at_end(other);
    }
    if let Some(collector) = &state.collector {
        let array = ctx.load_local(collector, Some(state.span));
        let value = ctx.load_local(value, Some(state.span));
        ctx.emit_void(Op::ArrayPush, vec![array.value, value.value], None,
            Op::ArrayPush.default_effects(), Some(state.span));
    }
    if let Some(tail) = &state.tail {
        crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::ArrayPush {
            array: tail.clone(),
            value: Expr::new(ExprKind::Variable(value.to_string()), state.span),
        }, state.span));
    }
    branch(ctx, done);
    ctx.builder.position_at_end(done);
    let one = emit_i64_at_span(ctx, 1, state.span);
    let incremented = ctx.emit_value(Op::IAdd, vec![next.value, one.value], None, PhpType::Int,
        Op::IAdd.default_effects(), Some(state.span));
    ctx.store_local(&state.next, incremented, PhpType::Int, Some(state.span));
    extend_actual_count(ctx, state, incremented);
}

/// Tracks PHP's argument extent, including default-filled gaps before named parameters.
fn extend_actual_count(ctx: &mut LoweringContext<'_, '_>, state: &SpreadBindings, extent: LoweredValue) {
    if !state.counts_arguments { return; }
    let current = ctx.load_local(&state.actual, Some(state.span));
    let greater = compare_ints(ctx, extent.value, current.value, CmpPredicate::Sgt, state.span);
    let update = ctx.builder.create_named_block("spread.count.update", Vec::new());
    let done = ctx.builder.create_named_block("spread.count.done", Vec::new());
    conditional(ctx, greater.value, update, done);
    ctx.builder.position_at_end(update);
    ctx.store_local(&state.actual, extent, PhpType::Int, Some(state.span));
    branch(ctx, done);
    ctx.builder.position_at_end(done);
}

/// Copies the value into its parameter root and marks that parameter as supplied.
fn bind_slot(ctx: &mut LoweringContext<'_, '_>, state: &SpreadBindings, index: usize, value: &str) {
    let value = ctx.load_local(value, Some(state.span));
    store_value_into_temp(ctx, &state.slots[index], PhpType::Mixed, value, state.span);
    set_flag(ctx, &state.filled[index], state.span);
}

/// Marks a boolean bookkeeping slot without affecting user-visible type state.
fn set_flag(ctx: &mut LoweringContext<'_, '_>, slot: &str, span: Span) {
    store_expr_into_temp(ctx, slot, PhpType::Bool, &Expr::new(ExprKind::BoolLiteral(true), span), span);
}

/// Compares scalar bookkeeping values with a typed EIR predicate.
fn compare_ints(ctx: &mut LoweringContext<'_, '_>, left: ValueId, right: ValueId, predicate: CmpPredicate, span: Span) -> LoweredValue {
    ctx.emit_value(Op::ICmp, vec![left, right], Some(Immediate::CmpPredicate(predicate)),
        PhpType::Bool, Op::ICmp.default_effects(), Some(span))
}

/// Throws a catchable PHP exception when a runtime argument constraint is false.
fn require(ctx: &mut LoweringContext<'_, '_>, valid: LoweredValue, class: &str, message: &str, span: Span) {
    let ok = ctx.builder.create_named_block("spread.guard.ok", Vec::new());
    let invalid = ctx.builder.create_named_block("spread.guard.invalid", Vec::new());
    conditional(ctx, valid.value, ok, invalid);
    ctx.builder.position_at_end(invalid);
    throw(ctx, class, message, span);
    ctx.builder.position_at_end(ok);
}

/// Emits a PHP exception through the ordinary object construction and throw path.
fn throw(ctx: &mut LoweringContext<'_, '_>, class: &str, message: &str, span: Span) {
    throw_expression(ctx, class, Expr::new(ExprKind::StringLiteral(message.to_string()), span), span);
}

/// Constructs a catchable binding error whose message includes a runtime argument name.
fn throw_expression(ctx: &mut LoweringContext<'_, '_>, class: &str, message: Expr, span: Span) {
    let exception = Expr::new(ExprKind::NewObject {
        class_name: Name::unqualified(class),
        args: vec![message],
    }, span);
    let exception = lower_expr(ctx, &exception);
    ctx.builder.terminate(Terminator::Throw { value: exception.value });
}

/// Connects a completed materialization branch to its continuation.
fn branch(ctx: &mut LoweringContext<'_, '_>, target: BlockId) {
    ctx.builder.terminate(Terminator::Br { target, args: Vec::new() });
}

/// Splits materialization control flow using a boolean EIR value.
fn conditional(ctx: &mut LoweringContext<'_, '_>, cond: ValueId, then_target: BlockId, else_target: BlockId) {
    ctx.builder.terminate(Terminator::CondBr {
        cond, then_target, then_args: Vec::new(), else_target, else_args: Vec::new(),
    });
}
