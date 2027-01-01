//! Purpose:
//! Materializes runtime unpack streams for fixed signatures and hidden argument collectors.
//!
//! Called from:
//! - Shared signature-based argument lowering and statically selected builtin callable targets.
//! - Function, method, static method and constructor calls (`lower_user_call_args`).
//!
//! Key details:
//! - Consumes the shared source plan, then binds runtime keys without discarding named arguments.
//! - A user callee binds its omitted defaults here and ignores surplus positional values, as PHP
//!   does, keeping them alive until the call returns; a builtin and a compiler-internal class's
//!   method refuse them.
//! - Preserve-values builtins retain optional null slots and defer coercion to their coordinator,
//!   except one that binds its arguments at run time (`RuntimeFnId::binds_arguments_at_runtime`):
//!   it reads a null slot as a passed `null`, so an omitted optional parameter takes its default.
//! - Each argument is evaluated and bound before the next one, as PHP does; bound values stay in
//!   rooted slots across later evaluation and throws.
//! - A variadic builtin collects its surplus values like a hidden collector, but reports unknown
//!   names and missing arguments with PHP's internal-function errors.
//! - A user callee's declared variadic collects its surplus values and unknown names here; a
//!   declared scalar checks them after the fixed parameters (`variadic_tail`).
//! - Logical read nullability does not make a native unpack source use this boxed binder.

use super::*;

mod variadic_tail;
use variadic_tail::*;
pub(super) use variadic_tail::{require_convertible_tail, require_no_unpacked_names};

/// Tracks runtime parameter occupancy separately from the next positional argument index.
struct SpreadBindings {
    slots: Vec<String>,
    filled: Vec<String>,
    next: String,
    named: String,
    actual: String,
    collector: Option<String>,
    /// Surplus positional values: a user callee ignores them and holds them until it returns, a
    /// builtin refuses them once every argument is evaluated.
    surplus: Option<String>,
    /// Set for a variadic callee: the unpacked names that match no parameter. A user callee
    /// collects them, a builtin refuses them once its parameters were checked.
    unknown: Option<UnknownNames>,
    /// Set for a user callee whose own variadic parameter collects the surplus.
    tail: Option<VariadicTail>,
    span: Span,
}

/// Selects whose binding rules and error messages apply to an unpacked call.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SpreadCallee {
    /// A user function, method or constructor.
    User,
    /// A builtin with a fixed signature, or a user function's hidden surplus collector.
    Builtin,
    /// A builtin that takes any number of by-value arguments.
    VariadicBuiltin,
}

/// Lowers the arguments of a call to a user function, method, static method or constructor.
///
/// A source-declared `array` has packed-or-hash Mixed storage, so its unpack must walk the
/// runtime keys and bind each boxed cell before entering the direct ABI. The signature-ordered
/// lowerings see such a source as one opaque argument. Every other call uses them. `name` is a
/// function's canonical name, or empty for a method, which `ctx.call_description` names.
pub(super) fn lower_user_call_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    name: &str,
) -> Vec<ValueId> {
    // The binder decides its checks from the values; calls nested in the arguments must not
    // consume this call's request.
    let unrecorded = std::mem::take(&mut ctx.scalar_guards_unrecorded);
    if let Some((sig, mut args)) = sig.and_then(|sig| variadic_args::forward_whole_collector(sig, args)) {
        box_forwarded_collector(ctx, &sig, &mut args);
        ctx.scalar_guards_unrecorded = unrecorded;
        return lower_args_with_signature(ctx, Some(&sig), &args);
    }
    if let Some(operands) = sig.and_then(|sig| bind_boxed_spread_args(ctx, sig, args, name, false, SpreadCallee::User)) {
        return operands;
    }
    ctx.scalar_guards_unrecorded = unrecorded;
    lower_args_with_signature(ctx, sig, args)
}

/// Boxes a forwarded collector's elements when the callee stores its variadic as `array<mixed>`.
///
/// The adapter only borrows the collector from its caller, so the consuming conversion gets its
/// own reference, and the boxed copy stays published until the call returns.
fn box_forwarded_collector(ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, args: &mut [Expr]) {
    let (Some((_, target)), Some(arg)) = (sig.params.get(args.len() - 1), args.last_mut()) else { return; };
    let ExprKind::Variable(collector) = &arg.kind else { return; };
    let boxed_ty = PhpType::Array(Box::new(PhpType::Mixed));
    if target.codegen_repr() != boxed_ty || ctx.local_type(collector).codegen_repr() == boxed_ty {
        return;
    }
    let source = ctx.load_local(collector, Some(arg.span));
    let owned = crate::ir_lower::ownership::acquire_if_refcounted(ctx, source, Some(arg.span));
    let boxed = ctx.emit_value(
        Op::ArrayToMixed, vec![owned.value], None, boxed_ty.clone(),
        Op::ArrayToMixed.default_effects(), Some(arg.span),
    );
    let temp = ctx.declare_hidden_temp(boxed_ty.clone());
    store_value_into_temp(ctx, &temp, boxed_ty, boxed, arg.span);
    register_owned_call_operand(ctx, ctx.local_slots[&temp], arg.span);
    retire_slot_after_call(ctx, &temp, arg.span);
    *arg = Expr::new(ExprKind::Variable(temp), arg.span);
}

/// Lowers unpack sources for by-value fixed signatures and compiler-owned surplus collectors.
pub(super) fn lower_boxed_spread_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    builtin: &str,
    preserve_values: bool,
) -> Option<Vec<ValueId>> {
    bind_boxed_spread_args(ctx, sig, args, builtin, preserve_values, SpreadCallee::Builtin)
}

/// Binds a user call that unpacks a `Traversable` on a surface that lowers its arguments from
/// the signature alone.
pub(super) fn lower_traversable_spread_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> Option<Vec<ValueId>> {
    bind_boxed_spread_args(ctx, sig, args, "", false, SpreadCallee::User)
}

/// Returns true for an unpack source that can only be an object, which only this binder and the
/// descriptor walk can iterate.
pub(super) fn traversable_spread_source(ctx: &LoweringContext<'_, '_>, source: &Expr) -> bool {
    matches!(
        spread_source_storage_type_for_ir(ctx, source).codegen_repr(),
        PhpType::Object(_) | PhpType::Iterable
    )
}

/// Returns true when a call unpacks a [`traversable_spread_source`].
pub(super) fn has_traversable_spread(ctx: &LoweringContext<'_, '_>, args: &[Expr]) -> bool {
    args.iter().any(|arg| matches!(&arg.kind,
        ExprKind::Spread(source) if traversable_spread_source(ctx, source)))
}

/// Reports a `Traversable` unpack into a call surface whose lowering cannot iterate it.
pub(super) fn refuse_traversable_spread(args: &[Expr]) {
    if let Some(arg) = args.iter().find(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        crate::ir_lower::diagnostics::refuse(
            arg.span,
            "Unpacking a Traversable into this call is not supported yet; unpack an array",
        );
    }
}

/// Binds a by-value variadic builtin's arguments at run time.
///
/// Returns one operand per fixed parameter, then the surplus values as one `array<mixed>`.
/// PHP's arity and unknown-name errors for internal functions are raised once every argument
/// has been evaluated and bound.
pub(super) fn lower_variadic_builtin_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    builtin: &str,
) -> Option<Vec<ValueId>> {
    let mut sig = sig.clone();
    sig.variadic.as_ref()?;
    let collector = crate::func_args::HIDDEN_ARGS_PARAM.to_string();
    let last = sig.params.last_mut()?;
    *last = (collector.clone(), PhpType::Array(Box::new(PhpType::Mixed)));
    sig.variadic = Some(collector);
    bind_boxed_spread_args(ctx, &sig, args, builtin, false, SpreadCallee::VariadicBuiltin)
}

/// Returns true when this binder handles the call: every parameter is by value, the surplus has
/// somewhere to go, and at least one unpacked source is only known at run time.
fn unpacks_at_run_time(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    preserve_values: bool,
    user_callee: bool,
) -> bool {
    let hidden = crate::func_args::sig_collects_surplus_args(sig);
    let tail = user_variadic_element(ctx, sig, user_callee);
    let has_defaults = sig.defaults.iter().any(Option::is_some);
    // Which trailing defaults a run-time array omits is only known here.
    let builtin_defaults = !hidden && !preserve_values && !user_callee && has_defaults;
    !(sig.variadic.is_some() && !hidden && tail.is_none()
        || sig.ref_params.iter().any(|by_ref| *by_ref)
        || builtin_defaults && !boxed_slots_reach_builtin_params(sig)
        || crate::func_args::sig_has_hidden_argc_param(sig)
        || tail == Some(PhpType::Mixed) && slices_untyped_tail(ctx, sig, args)
        || !args.iter().any(|arg| match &arg.kind {
            ExprKind::Spread(source) => {
                let storage = spread_source_storage_type_for_ir(ctx, source).codegen_repr();
                hidden || preserve_values
                    || storage == PhpType::Mixed
                    || nested_spread_assoc_literal(source)
                    || builtin_defaults && matches!(storage, PhpType::AssocArray { .. })
                        && !matches!(source.kind, ExprKind::ArrayLiteralAssoc(_))
                    || traversable_spread_source(ctx, source)
                    // The positional lowering slices a list as it is; other values must convert.
                    || matches!((&tail, &storage), (Some(declared), PhpType::Array(element))
                        if *declared != PhpType::Mixed && element.codegen_repr() != *declared)
                        && !matches!(source.kind, ExprKind::ArrayLiteral(_))
                        && !super::int_keyed_hash_adapters::is_unpacked_value_list(ctx, source)
            }
            _ => false,
        }))
}

/// Returns true when every parameter of a builtin is a scalar, or a union of scalars and `null`,
/// which a bound box reaches through the ordinary scalar coercion.
///
/// Any other parameter needs the operand the positional spread lowering passes: a typed array or
/// resource (`fputcsv($h, $fields, ...$controls)`), or one whose signature only says `mixed`
/// while its backend reads a scalar (`json_encode()`'s `$depth`).
fn boxed_slots_reach_builtin_params(sig: &FunctionSig) -> bool {
    let scalar = |ty: &PhpType| matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool);
    sig.params.iter().all(|(_, ty)| scalar(&ty.codegen_repr()) || matches!(ty, PhpType::Union(members)
        if members.iter().all(|member| scalar(member) || matches!(member, PhpType::Void))))
}

/// Returns true when [`lower_user_call_args`] binds these arguments at run time, to exactly the
/// callee's parameters.
pub(super) fn binds_user_call_at_run_time(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> bool {
    unpacks_at_run_time(ctx, sig, args, false, true)
        && crate::types::call_args::plan_call_args(sig, args, args[0].span, false, true).is_ok()
}

/// Binds unpack sources at run time; `callee` selects PHP's rules for the called signature.
fn bind_boxed_spread_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    builtin: &str,
    preserve_values: bool,
    callee: SpreadCallee,
) -> Option<Vec<ValueId>> {
    let user_callee = callee == SpreadCallee::User;
    let variadic_builtin = callee == SpreadCallee::VariadicBuiltin;
    if !unpacks_at_run_time(ctx, sig, args, preserve_values, user_callee) {
        return None;
    }
    let hidden = crate::func_args::sig_collects_surplus_args(sig);
    let span = args.first()?.span;
    let plan = crate::types::call_args::plan_call_args(sig, args, span, false, user_callee).ok()?;
    let tail_element = user_variadic_element(ctx, sig, user_callee);
    // A builtin nested in a user call's arguments must not report that call's name.
    let builtin = php_symbol_key(builtin.trim_start_matches('\\'));
    let builtin = builtin.as_str();
    let named_builtin = !user_callee && !builtin.is_empty();
    let enclosing_description = if named_builtin { ctx.call_description.take() } else { None };
    // Published before every other slot, because a user call keeps it until it returns. A builtin
    // refuses the surplus once every argument is evaluated; until then the values must live.
    let surplus = (!hidden && tail_element.is_none()).then(|| initialize_owned_slot(
        ctx,
        PhpType::Array(Box::new(PhpType::Mixed)),
        &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span),
    ));
    let tail = tail_element.map(|element| VariadicTail::new(ctx, sig, element, span));
    let mut state = SpreadBindings {
        slots: Vec::new(), filled: Vec::new(),
        next: initialize_slot(ctx, PhpType::Int, &Expr::new(ExprKind::IntLiteral(0), span)),
        named: initialize_slot(ctx, PhpType::Bool, &Expr::new(ExprKind::BoolLiteral(false), span)),
        actual: initialize_slot(ctx, PhpType::Int, &Expr::new(ExprKind::IntLiteral(0), span)),
        collector: hidden.then(|| initialize_owned_slot(ctx, variadic_array_type(sig),
            &Expr::new(ExprKind::ArrayLiteral(if crate::func_args::sig_collects_optional_arg_count(sig) {
                vec![Expr::new(ExprKind::IntLiteral(0), span)]
            } else { Vec::new() }), span)))
            .or_else(|| tail.as_ref().map(|tail| tail.values.clone())),
        surplus,
        unknown: (variadic_builtin || tail.is_some()).then(|| UnknownNames::new(ctx, span)),
        tail,
        span,
    };
    for _ in 0..crate::types::call_args::regular_param_count(sig) {
        state
            .slots
            .push(initialize_slot(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span)));
        state.filled.push(initialize_slot(ctx, PhpType::Bool, &Expr::new(ExprKind::BoolLiteral(false), span)));
    }
    // PHP frees the arguments of an abandoned call from first to last, and the unwinder releases
    // the latest published slot first.
    for slot in state.slots.iter().rev() {
        register_owned_call_operand(ctx, ctx.local_slots[slot], span);
    }
    // PHP evaluates and binds one argument before the next, so an unpack it refuses skips the
    // effects of the later ones. The parameters are checked once all are bound.
    for arg in &plan.source_args {
        let value = match &arg.kind {
            ExprKind::Spread(source) => {
                let source = root_value(ctx, source);
                lower_source(ctx, sig, &state, &source);
                source
            }
            ExprKind::NamedArg { name, value } => {
                let index = crate::types::call_args::named_param_index(sig, state.slots.len(), name);
                let value = root_value(ctx, value);
                match (index, &state.unknown) {
                    (Some(index), _) => bind_named(ctx, sig, &state, index, &value),
                    (None, Some(unknown)) => unknown.bind(ctx, Expr::string_lit(name), &value, span),
                    (None, None) => unreachable!("shared planner validated fixed named argument"),
                }
                value
            }
            _ => {
                let value = root_value(ctx, arg);
                bind_positional(ctx, &state, &value);
                value
            }
        };
        // The bound slots hold their own references.
        retire_slot(ctx, &value, span);
    }
    // PHP requires every parameter up to the last one without a default.
    let required = sig.defaults.iter().take(state.slots.len())
        .rposition(Option::is_none).map_or(0, |last| last + 1);
    // The callee PHP words its errors for as an internal function: a compiler-internal class's
    // method or a builtin.
    let internal_callee = if named_builtin {
        Some(builtin.to_string())
    } else {
        ctx.call_description.clone().filter(|callee| user_callee
            && super::scalar_param_guards::is_internal_class_callee(ctx, callee))
    };
    if let (Some(callee), false, None) = (&internal_callee, hidden, &state.tail) {
        let count = ctx.load_local(&state.next, Some(span));
        let max = emit_i64_at_span(ctx, state.slots.len() as i64, span);
        let valid = compare_ints(ctx, count.value, max.value, CmpPredicate::Sle, span);
        let message =
            internal_arity_message(callee, required, state.slots.len(), false, &state.next, span);
        require_expression(ctx, valid, "ArgumentCountError", message, span);
    }
    if variadic_builtin {
        emit_builtin_arity_checks(ctx, sig, &state, builtin);
        emit_builtin_string_checks(ctx, sig, &state, builtin);
    }
    // A fixed user signature binds its parameters in PHP's order: a parameter skipped before a
    // bound one fails first ("not passed"), then each parameter is either missing (too few
    // arguments) or checked against its declared scalar type, so a `TypeError` for an earlier
    // parameter precedes the `ArgumentCountError` for a later missing one.
    let check_in_order = user_callee || !hidden && !preserve_values;
    let mut converted: Vec<Option<ValueId>> = vec![None; state.slots.len()];
    let mut object_checked = vec![false; state.slots.len()];
    let mut string_slots: Vec<Option<String>> = vec![None; state.slots.len()];
    let described = internal_callee.clone().or_else(|| ctx.call_description.clone());
    let bound = (check_in_order || named_builtin && !variadic_builtin)
        .then(|| emit_unpassed_parameter_checks(ctx, sig, &state, required, described.as_deref(), span));
    if let (true, Some(bound)) = (user_callee, &bound) {
        fill_skipped_defaults(ctx, sig, &state, required, bound);
    }
    // Its binder deprecates a null slot as PHP does a passed `null`: an omitted optional
    // parameter gets its default instead.
    let defaults_omitted = hidden || user_callee || !preserve_values
        || preserve_values && super::function_calls::builtin_binds_arguments_at_runtime(builtin);
    for (index, filled) in state.filled.iter().enumerate() {
        let mut defaulted = false;
        // A default before a required parameter cannot be omitted (`f($a = null, $b)`).
        if defaults_omitted && (hidden || !user_callee || index >= required) {
            if let Some(Some(default)) = sig.defaults.get(index) {
                let ready = ctx.load_local(filled, Some(span));
                let done = ctx.builder.create_named_block("spread.default.done", Vec::new());
                let missing = ctx.builder.create_named_block("spread.default.missing", Vec::new());
                conditional(ctx, ready.value, done, missing);
                ctx.builder.position_at_end(missing);
                store_expr_into_temp(ctx, &state.slots[index], PhpType::Mixed, default, span);
                branch(ctx, done);
                ctx.builder.position_at_end(done);
                if !check_in_order {
                    continue;
                }
                defaulted = true;
            }
        }
        if variadic_builtin || preserve_values && sig.defaults.get(index).is_some_and(Option::is_some) {
            continue;
        }
        let ready = ctx.load_local(filled, Some(span));
        match (&bound, described.clone()) {
            _ if defaulted => {}
            (Some(bound), Some(callee)) if internal_callee.is_some() => {
                let message = internal_arity_message(
                    &callee, required, state.slots.len(), true, bound, span,
                );
                require_expression(ctx, ready, "ArgumentCountError", message, span);
            }
            (Some(bound), Some(callee)) => {
                // PHP's arity message: every earlier parameter is bound, so the count of bound
                // parameters is the count passed.
                let ok = ctx.builder.create_named_block("spread.arity.ok", Vec::new());
                let missing = ctx.builder.create_named_block("spread.arity.missing", Vec::new());
                conditional(ctx, ready.value, ok, missing);
                ctx.builder.position_at_end(missing);
                let line = ctx.call_site_span.unwrap_or(span).reported_line();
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
                        " passed in {file} on line {line} and {} {required} expected",
                        if required < state.slots.len() { "at least" } else { "exactly" },
                    )),
                );
                throw_expression(ctx, "ArgumentCountError", message, span);
                ctx.builder.position_at_end(ok);
            }
            _ => require(ctx, ready, "ArgumentCountError", "Too few arguments for unpacked call", span),
        }
        if check_in_order {
            // The rooted slot keeps the value alive if the check throws; the check borrows it.
            let value = ctx.load_local(&state.slots[index], Some(span));
            // A class-like parameter is checked at its turn too, so an earlier scalar
            // parameter's refusal (or `Stringable` conversion) comes first, as in PHP.
            if super::call_arg_coercion::boxed_slot_object_param(sig, index) {
                super::call_arg_coercion::check_boxed_slot_object_param(ctx, sig, index, value, span);
                object_checked[index] = true;
            } else {
                let guard_span = ctx.call_site_span.unwrap_or(span);
                super::call_arg_coercion::check_boxed_slot_union_param(
                    ctx, sig, index, value, user_callee, guard_span,
                );
            }
            let source = super::scalar_param_guards::GuardSource::Unrecorded;
            if super::scalar_param_guards::guarded_scalar_param(ctx, sig, index, value.value, source).is_some() {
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
    }
    if let (Some(tail), Some(unknown)) = (&state.tail, &state.unknown) {
        tail.finish(ctx, unknown, state.slots.len(), span);
    }
    if string_slots.iter().any(Option::is_some) {
        // A converted `Stringable` is no longer an operand, so releasing it can run a destructor
        // that throws. Release it here, while every slot is still published: the release clears
        // each slot first, so the unwinder still owns the converted strings and the bound
        // values, and the retirements below release nothing that can throw before the operands
        // are published.
        for (index, string_slot) in string_slots.iter().enumerate() {
            if string_slot.is_some() {
                release_slot_keeping_owner(ctx, &state.slots[index], span);
            }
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
        let collector = state.tail.as_ref().map_or(collector.as_str(), VariadicTail::collected);
        let value = ctx.load_local(collector, Some(span));
        let owned = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
        ctx.builder.set_value_ownership(owned.value, Ownership::Owned);
        operands.push(owned.value);
    }
    // Owner records form a stack, so retire them in reverse order of their publication.
    for slot in string_slots.into_iter().flatten().rev() {
        retire_slot(ctx, &slot, span);
    }
    for slot in &state.slots {
        retire_slot(ctx, slot, span);
    }
    if let Some(unknown) = &state.unknown {
        unknown.retire(ctx, span);
    }
    match (&state.tail, &state.collector) {
        (Some(tail), _) => tail.retire(ctx, span),
        (None, Some(collector)) => retire_slot(ctx, collector, span),
        (None, None) => {}
    }
    match &state.surplus {
        Some(surplus) if user_callee => retire_slot_after_call(ctx, surplus, span),
        Some(surplus) => retire_slot(ctx, surplus, span),
        None => {}
    }
    let operands = if preserve_values { operands } else {
        // Parameters checked in order above only keep their ordinary conversion here.
        let source = if check_in_order {
            super::scalar_param_guards::GuardSource::Checked
        } else {
            super::scalar_param_guards::GuardSource::Unrecorded
        };
        let sources = vec![source; operands.len()];
        coerce_boxed_operands_to_params(ctx, sig, operands, span, &sources, &object_checked)
    };
    if named_builtin {
        ctx.call_description = enclosing_description;
    }
    Some(operands)
}

/// Throws PHP's internal-function `ArgumentCountError`s once every argument is bound.
///
/// A parameter skipped before a bound one is "not passed", a missing trailing one is an arity
/// error, and only then is an unknown name refused.
fn emit_builtin_arity_checks(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    state: &SpreadBindings,
    builtin: &str,
) {
    let span = state.span;
    let required = state.filled.len();
    let plural = if required == 1 { "" } else { "s" };
    for (index, filled) in state.filled.iter().enumerate() {
        let filled = ctx.load_local(filled, Some(span));
        let ok = ctx.builder.create_named_block("spread.builtin.passed", Vec::new());
        let missing = ctx.builder.create_named_block("spread.builtin.missing", Vec::new());
        conditional(ctx, filled.value, ok, missing);
        ctx.builder.position_at_end(missing);
        let position = emit_i64_at_span(ctx, index as i64, span);
        let extent = ctx.load_local(&state.actual, Some(span));
        let trailing = compare_ints(ctx, position.value, extent.value, CmpPredicate::Sge, span);
        let skipped =
            format!("{builtin}(): Argument #{} (${}) not passed", index + 1, sig.params[index].0);
        require(ctx, trailing, "ArgumentCountError", &skipped, span);
        let arity =
            format!("{builtin}() expects at least {required} argument{plural}, {index} given");
        throw_expression(ctx, "ArgumentCountError", Expr::string_lit(&arity), span);
        ctx.builder.position_at_end(ok);
    }
    if let Some(unknown) = &state.unknown {
        let unknown = ctx.load_local(&unknown.any, Some(span));
        let zero = emit_i64_at_span(ctx, 0, span);
        let known = compare_ints(ctx, unknown.value, zero.value, CmpPredicate::Eq, span);
        let message = format!("{builtin}() does not accept unknown named parameters");
        require(ctx, known, "ArgumentCountError", &message, span);
    }
}

/// Checks the bound `string` parameters of a variadic builtin (a formatter's `$format`) as PHP
/// binds an internal function's: `strict_types` accepts only a string, coercive mode converts a
/// scalar or `Stringable`, and `null` is a deprecated empty string there.
///
/// The formatter runs as its array-backed twin, so a later check would name the wrong function.
fn emit_builtin_string_checks(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    state: &SpreadBindings,
    builtin: &str,
) {
    let span = state.span;
    for (index, slot) in state.slots.iter().enumerate() {
        let (name, ty) = &sig.params[index];
        if ty.codegen_repr() != PhpType::Str {
            continue;
        }
        if !crate::source::current_strict_types() {
            let value = ctx.load_local(slot, Some(span));
            let null = ctx.emit_value(Op::IsNull, vec![value.value], None, PhpType::Bool,
                Op::IsNull.default_effects(), Some(span));
            let deprecated = ctx.builder.create_named_block("spread.string.null", Vec::new());
            let done = ctx.builder.create_named_block("spread.string.done", Vec::new());
            conditional(ctx, null.value, deprecated, done);
            ctx.builder.position_at_end(deprecated);
            let message = format!(
                "{builtin}(): Passing null to parameter #{} (${name}) of type string is deprecated",
                index + 1,
            );
            lower_expr(ctx, &Expr::new(ExprKind::FunctionCall {
                name: Name::unqualified("__elephc_builtin_deprecated"),
                args: vec![Expr::new(ExprKind::StringLiteral(message), span)],
            }, span));
            store_expr_into_temp(ctx, slot, PhpType::Mixed, &Expr::string_lit(""), span);
            branch(ctx, done);
            ctx.builder.position_at_end(done);
        }
        let value = ctx.load_local(slot, Some(span));
        let prefix = format!("{builtin}(): Argument #{} (${name}) must be of type string, ", index + 1);
        super::scalar_param_guards::emit_scalar_guard(
            ctx, value, &PhpType::Str, &prefix, " given", span,
            super::scalar_param_guards::ScalarGuardEmit {
                release_on_refusal: false,
                also_release: Vec::new(),
                diagnostic_span: span,
                complete: false,
                dispatch_receiver: None,
            },
        );
    }
}

/// Throws PHP's "not passed" `ArgumentCountError` for a parameter the unpacked arguments
/// skipped while binding a later one (`f(...['t' => $x])` leaves `$s` unpassed), before any
/// parameter is checked. A missing TRAILING parameter is reported later, in parameter order.
///
/// Only the first `required` parameters can be unpassed: a later one has a default.
///
/// Returns the slot holding one past the last bound parameter, which is also the number of
/// arguments passed once no parameter before it was skipped.
fn emit_unpassed_parameter_checks(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    state: &SpreadBindings,
    required: usize,
    callee: Option<&str>,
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
    for index in 0..required.min(count.saturating_sub(1)) {
        let filled = ctx.load_local(&state.filled[index], Some(span));
        let check = ctx.builder.create_named_block("spread.unpassed.check", Vec::new());
        let ok = ctx.builder.create_named_block("spread.unpassed.ok", Vec::new());
        conditional(ctx, filled.value, ok, check);
        ctx.builder.position_at_end(check);
        let position = emit_i64_at_span(ctx, index as i64, span);
        let last = ctx.load_local(&bound, Some(span));
        let trailing = compare_ints(ctx, position.value, last.value, CmpPredicate::Sge, span);
        let message = match callee {
            Some(callee) => format!("{callee}(): Argument #{} (${}) not passed", index + 1, sig.params[index].0),
            None => "Too few arguments for unpacked call".to_string(),
        };
        require(ctx, trailing, "ArgumentCountError", &message, span);
        branch(ctx, ok);
        ctx.builder.position_at_end(ok);
    }
    bound
}

/// Evaluates the default of every optional parameter skipped before the last bound one.
///
/// PHP fills these before the callee checks its first parameter, so a default that throws
/// precedes a `TypeError` for an earlier parameter. Defaults after the last bound parameter are
/// evaluated later, in parameter order. A literal default cannot be observed, so it waits too.
fn fill_skipped_defaults(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    state: &SpreadBindings,
    required: usize,
    bound: &str,
) {
    let span = state.span;
    // Nothing follows the last parameter, so it cannot be skipped.
    for index in required..state.slots.len().saturating_sub(1) {
        let Some(Some(default)) = sig.defaults.get(index) else { continue };
        if matches!(default.kind, ExprKind::Null | ExprKind::BoolLiteral(_) | ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_))
        {
            continue;
        }
        let filled = ctx.load_local(&state.filled[index], Some(span));
        let missing = ctx.builder.create_named_block("spread.skipped.missing", Vec::new());
        let fill = ctx.builder.create_named_block("spread.skipped.fill", Vec::new());
        let done = ctx.builder.create_named_block("spread.skipped.done", Vec::new());
        conditional(ctx, filled.value, done, missing);
        ctx.builder.position_at_end(missing);
        let position = emit_i64_at_span(ctx, index as i64, span);
        let last = ctx.load_local(bound, Some(span));
        let skipped = compare_ints(ctx, position.value, last.value, CmpPredicate::Slt, span);
        conditional(ctx, skipped.value, fill, done);
        ctx.builder.position_at_end(fill);
        store_expr_into_temp(ctx, &state.slots[index], PhpType::Mixed, default, span);
        set_flag(ctx, &state.filled[index], span);
        branch(ctx, done);
        ctx.builder.position_at_end(done);
    }
}

/// Builds php-src's arity message for a method of a compiler-internal class, whose passed
/// count is only known at run time (`given` holds it).
fn internal_arity_message(
    callee: &str,
    required: usize,
    max: usize,
    too_few: bool,
    given: &str,
    span: Span,
) -> Expr {
    let bound = if too_few { required } else { max };
    let relation = match (required == max, too_few) {
        (true, _) => "exactly",
        (false, true) => "at least",
        (false, false) => "at most",
    };
    let noun = if bound == 1 { "argument" } else { "arguments" };
    let text = |text: String| Expr::new(ExprKind::StringLiteral(text), span);
    let concat = super::enum_argument_guards::concat;
    concat(
        concat(
            text(format!("{callee}() expects {relation} {bound} {noun}, ")),
            Expr::new(ExprKind::Variable(given.to_string()), span),
            span,
        ),
        text(" given".to_string()),
        span,
    )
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
fn initialize_owned_slot(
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
fn retire_slot(ctx: &mut LoweringContext<'_, '_>, slot: &str, span: Span) {
    retire_owned_call_operand(ctx, ctx.local_slots[slot], span);
}

/// Leaves a published temporary to the enclosing call, which retires it after its arguments.
///
/// A call lowered without its own evaluation scope retires it at once.
fn retire_slot_after_call(ctx: &mut LoweringContext<'_, '_>, name: &str, span: Span) {
    let depth = ctx.expression_depth;
    let slot = ctx.local_slots[name];
    match ctx.call_argument_evaluation_scopes.last_mut() {
        Some(scope) if scope.expression_depth == depth => {
            scope.owners.push(crate::ir_lower::context::CallArgumentEvaluationOwner {
                value: None, borrow: None, temp_name: name.to_string(), slot, span,
                ref_cell_payload: None, scoped_receiver_alias: false, pins_borrowed_source: false,
            });
        }
        _ => retire_owned_call_operand(ctx, slot, span),
    }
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

/// Iterates a boxed source with the normal runtime iterator, preserving sparse and named keys.
fn lower_source(ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, state: &SpreadBindings, source_slot: &str) {
    // PHP refuses a positional value after a name only within one unpacked array.
    store_expr_into_temp(ctx, &state.named, PhpType::Bool,
        &Expr::new(ExprKind::BoolLiteral(false), state.span), state.span);
    let source = ctx.load_local(source_slot, Some(state.span));
    // The iterator only warns about a scalar, as `foreach` does, and the call would still run.
    let unpackable = crate::types::object_boundary::iterable_param_boundary(&PhpType::Iterable)
        .expect("`iterable` has a runtime accept set");
    crate::ir_lower::object_boundary_checks::guard_runtime_object_value(
        ctx, source, &unpackable,
        Expr::string_lit("Only arrays and Traversables can be unpacked, "), " given", false,
        ctx.call_site_span.unwrap_or(state.span),
    );
    let (iterator, iterator_owner, _) = ctx.emit_iter_start(source, false, state.span);
    let key_slot = initialize_owned_slot(
        ctx,
        PhpType::Mixed,
        &Expr::new(ExprKind::Null, state.span),
    );
    let value_slot = initialize_owned_slot(
        ctx,
        PhpType::Mixed,
        &Expr::new(ExprKind::Null, state.span),
    );
    let header = ctx.builder.create_named_block("spread.iter.next", Vec::new());
    let body = ctx.builder.create_named_block("spread.iter.body", Vec::new());
    let exit = ctx.builder.create_named_block("spread.iter.exit", Vec::new());
    branch(ctx, header);
    ctx.builder.position_at_end(header);
    let next = ctx.emit_value(Op::IterNext, vec![iterator.value], None, PhpType::Bool,
        Op::IterNext.default_effects(), Some(state.span));
    conditional(ctx, next.value, body, exit);
    ctx.builder.position_at_end(body);
    // PHP calls `current()` before `key()`.
    for (op, slot) in [(Op::IterCurrentValue, &value_slot), (Op::IterCurrentKey, &key_slot)] {
        let value = ctx.emit_value(op, vec![iterator.value], None, PhpType::Mixed,
            op.default_effects(), Some(state.span));
        ctx.store_local(slot, value, PhpType::Mixed, Some(state.span));
    }
    let key = Expr::new(ExprKind::Variable(key_slot.clone()), state.span);
    let is_string = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("is_string"), args: vec![key.clone()],
    }, state.span);
    let is_string = lower_expr(ctx, &is_string);
    let named = ctx.builder.create_named_block("spread.key.named", Vec::new());
    let positional = ctx.builder.create_named_block("spread.key.positional", Vec::new());
    let done = ctx.builder.create_named_block("spread.key.done", Vec::new());
    conditional(ctx, is_string.value, named, positional);
    ctx.builder.position_at_end(positional);
    // Only a `Traversable` can yield a key that is neither an integer nor a string.
    let is_int = lower_expr(ctx, &Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("is_int"), args: vec![key.clone()],
    }, state.span));
    require(ctx, is_int, "Error",
        "Keys must be of type int|string during argument unpacking", state.span);
    bind_positional(ctx, state, &value_slot);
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
        bind_named(ctx, sig, state, index, &value_slot);
        branch(ctx, done);
        ctx.builder.position_at_end(other);
    }
    if let Some(unknown) = &state.unknown {
        // A builtin refuses it after binding: a missing parameter takes precedence.
        unknown.bind(ctx, key, &value_slot, state.span);
        set_flag(ctx, &state.named, state.span);
        branch(ctx, done);
    } else {
        let message = Expr::new(ExprKind::BinaryOp {
            left: Box::new(Expr::new(ExprKind::StringLiteral("Unknown named parameter $".to_string()), state.span)),
            op: BinOp::Concat, right: Box::new(key),
        }, state.span);
        throw_expression(ctx, "Error", message, state.span);
    }
    ctx.builder.position_at_end(done);
    // Keep the slot layouts stable across the loop backedge. The next iteration's
    // stores release these values, and the exit path retires the final pair.
    branch(ctx, header);
    ctx.builder.position_at_end(exit);
    retire_slot(ctx, &value_slot, state.span);
    retire_slot(ctx, &key_slot, state.span);
    if let Some(slot) = iterator_owner {
        ctx.retire_iter_start_owner(slot, state.span);
    }
}

/// Binds a string-keyed value after checking that the parameter has not already been populated.
fn bind_named(ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, state: &SpreadBindings, index: usize, value: &str) {
    let occupied = ctx.load_local(&state.filled[index], Some(state.span));
    let zero = emit_i64_at_span(ctx, 0, state.span);
    let free = compare_ints(ctx, occupied.value, zero.value, CmpPredicate::Eq, state.span);
    let message = format!("Named parameter ${} overwrites previous argument", sig.params[index].0);
    require(ctx, free, "Error", &message, state.span);
    bind_slot(ctx, state, index, value);
    let extent = emit_i64_at_span(ctx, index as i64 + 1, state.span);
    extend_actual_count(ctx, state, extent);
    set_flag(ctx, &state.named, state.span);
    // A later unpacked array continues after the highest parameter bound so far.
    let next = ctx.load_local(&state.next, Some(state.span));
    let greater = compare_ints(ctx, extent.value, next.value, CmpPredicate::Sgt, state.span);
    let update = ctx.builder.create_named_block("spread.next.update", Vec::new());
    let done = ctx.builder.create_named_block("spread.next.done", Vec::new());
    conditional(ctx, greater.value, update, done);
    ctx.builder.position_at_end(update);
    ctx.store_local(&state.next, extent, PhpType::Int, Some(state.span));
    branch(ctx, done);
    ctx.builder.position_at_end(done);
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
    if let Some(collector) = state.collector.as_ref().or(state.surplus.as_ref()) {
        let array = ctx.load_local(collector, Some(state.span));
        let value = ctx.load_local(value, Some(state.span));
        ctx.emit_void(Op::ArrayPush, vec![array.value, value.value], None,
            Op::ArrayPush.default_effects(), Some(state.span));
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
    if state.collector.is_none() { return; }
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
    require_expression(ctx, valid, class, Expr::new(ExprKind::StringLiteral(message.to_string()), span), span);
}

/// Throws like [`require`] with a message computed at run time, only on the failing path.
fn require_expression(ctx: &mut LoweringContext<'_, '_>, valid: LoweredValue, class: &str, message: Expr, span: Span) {
    let ok = ctx.builder.create_named_block("spread.guard.ok", Vec::new());
    let invalid = ctx.builder.create_named_block("spread.guard.invalid", Vec::new());
    conditional(ctx, valid.value, ok, invalid);
    ctx.builder.position_at_end(invalid);
    throw_expression(ctx, class, message, span);
    ctx.builder.position_at_end(ok);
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
