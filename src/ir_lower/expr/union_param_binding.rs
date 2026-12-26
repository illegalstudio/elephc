//! Purpose:
//! Binds a boxed argument to a declared scalar or union of scalars as PHP does: keeps an exact
//! member, converts another scalar, and throws PHP's `TypeError` for a value nothing accepts.
//! Covers union parameters (`int|float`, `?int`), the elements of a `T ...$rest` passed one by
//! one, and every scalar parameter of a method called on a receiver of unknown class.
//!
//! Called from:
//! - `call_arg_coercion::guard_union_argument()`, the check every user call shares, and
//!   `call_arg_coercion::check_boxed_slot_union_param()`, for a run-time unpack.
//! - `variadic_args` and `named_spreads`, before they build a variadic's collector.
//! - The method-call lowerings, for a receiver without a static class.
//!
//! Key details:
//! - The caller's `strict_types` mode decides which conversions apply, as in PHP.
//! - The hot path tests the exact members inline; everything else is in a separate block.
//! - A union parameter's result is typed as the declared union, so a second pass over the
//!   operands finds nothing left to bind, and `?int` leaves here in its unboxed storage.
//! - An override may declare the parameter differently, so the refusal and the conversion follow
//!   the method the receiver's runtime class selects.

use super::*;
use super::scalar_param_guards::{
    argument_refusal_suffix, guard_callee_label, guard_message_prefix, param_decl_site,
    selected_implementation, SelectedImplementation,
};

/// Returns the declared scalar union parameter `index` must bind `value` to at run time, or
/// `None` when the value's static type already decides the binding.
pub(super) fn union_to_bind(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: crate::ir::ValueId,
) -> Option<PhpType> {
    if index >= crate::types::call_args::regular_param_count(sig) {
        return None;
    }
    let declared = declared_scalar_union(sig, index)?;
    let PhpType::Union(accepted) = declared else { return None };
    // A compiler-injected class coerces its own arguments in coercive mode (its `null`
    // deprecation included); an extern callee has its own rules in both.
    ctx.call_description.as_ref()?;
    if !crate::source::current_strict_types()
        && super::call_arg_coercion::internal_callee_handles_coercion(ctx)
    {
        return None;
    }
    if !matches!(ctx.builder.value_type(value), IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)) {
        return None;
    }
    match ctx.builder.value_php_type(value) {
        PhpType::Mixed => Some(declared.clone()),
        actual @ PhpType::Union(_) => (!is_exact(accepted, &actual)).then(|| declared.clone()),
        _ => None,
    }
}

/// Returns the union of scalars by-value parameter `index` declares.
fn declared_scalar_union(sig: &FunctionSig, index: usize) -> Option<&PhpType> {
    let declared = &sig.params.get(index)?.1;
    (sig.declared_params.get(index).copied().unwrap_or(false)
        && !sig.ref_params.get(index).copied().unwrap_or(false)
        && matches!(declared, PhpType::Union(_))
        && crate::types::param_binding::strict_scalar_declaration(declared))
        .then_some(declared)
}

/// What a value is bound to in the signature of the method a call selects.
#[derive(Clone, Copy)]
enum Target {
    /// The by-value parameter at this index.
    Param(usize),
    /// An element of the by-value variadic, at this 1-based argument number.
    Element(usize),
    /// Like `Param`, for a call that knows no signature: a plain scalar parameter counts too.
    AnyScalarParam(usize),
}

impl Target {
    /// Returns the scalar or union of scalars `sig` declares there, or `None` for any other type.
    fn declared(self, sig: &FunctionSig) -> Option<PhpType> {
        match self {
            Target::Param(index) => declared_scalar_union(sig, index).cloned(),
            Target::Element(_) => variadic_element(sig),
            Target::AnyScalarParam(index) => {
                crate::types::param_binding::runtime_scalar_guard_param(sig, index).cloned()
            }
        }
    }

    /// Returns the `TypeError` text before the given value's type.
    fn refusal(self, label: &str, sig: &FunctionSig, declared: &PhpType) -> String {
        match self {
            Target::Param(index) | Target::AnyScalarParam(index) => {
                guard_message_prefix(label, sig, index, declared)
            }
            Target::Element(number) => format!(
                "{label}(): Argument #{number} must be of type {}, ",
                crate::types::diagnostic_names::php_type_name(declared),
            ),
        }
    }

    /// Returns the index of the bound parameter in `sig`.
    fn index(self, sig: &FunctionSig) -> usize {
        match self {
            Target::Param(index) | Target::AnyScalarParam(index) => index,
            Target::Element(_) => {
                crate::types::signatures::variadic_param_index(sig).unwrap_or(sig.params.len())
            }
        }
    }
}

/// Returns the scalar or union of scalars a user callee's by-value variadic declares.
fn variadic_element(sig: &FunctionSig) -> Option<PhpType> {
    if super::variadic_args::variadic_param_is_by_ref(sig)
        || crate::func_args::sig_collects_surplus_args(sig)
    {
        return None;
    }
    crate::types::signatures::variadic_source_element_type_expr(sig)
        .map(crate::ir_lower::context::type_expr_to_php_type)
        .filter(crate::types::param_binding::strict_scalar_declaration)
}

/// Returns the members of a union, or the type itself.
fn members(ty: &PhpType) -> &[PhpType] {
    match ty {
        PhpType::Union(members) => members,
        other => std::slice::from_ref(other),
    }
}

/// Returns whether every value of the static type `actual` already is one of `accepted`.
fn is_exact(accepted: &[PhpType], actual: &PhpType) -> bool {
    match actual {
        PhpType::Union(actual) => actual.iter().all(|member| is_exact(accepted, member)),
        other => accepted.contains(other)
            || *other == PhpType::False && accepted.contains(&PhpType::Bool),
    }
}

/// Binds `value` to parameter `index`, consuming an owned `value` and returning an owned one in
/// the declared union's storage. `None` when [`union_to_bind`] finds nothing to do.
pub(super) fn bind_union_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    span: Span,
) -> Option<LoweredValue> {
    let declared = union_to_bind(ctx, sig, index, value.value)?;
    let exact = members(&declared).to_vec();
    Some(bind_boxed(ctx, value, &exact, declared, span, |ctx, source| {
        binding_expression(ctx, Target::Param(index), source, span, Some(sig))
    }))
}

/// Returns whether the call checks the values it collects in `sig`'s variadic one by one.
pub(super) fn binds_variadic_tail(ctx: &LoweringContext<'_, '_>, sig: &FunctionSig) -> bool {
    ctx.call_description.is_some() && variadic_element(sig).is_some()
}

/// Binds the values a call collects one by one in its variadic, in argument order.
///
/// `named` tells which of them carry a name: PHP reports those under the next positional
/// number. Every value was evaluated already, so an element's `TypeError` follows all of the
/// call's side effects; a bound one is rooted until the collector retains it.
pub(super) fn bind_variadic_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    values: &mut [(LoweredValue, Span)],
    named: impl Fn(usize) -> bool,
) {
    let Some(declared) = variadic_element(sig).filter(|_| binds_variadic_tail(ctx, sig)) else {
        return;
    };
    let mut number = 1 + sig.params[..Target::Element(0).index(sig)].iter().filter(|(name, _)| {
        name != crate::func_args::HIDDEN_ARGC_PARAM && name != crate::func_args::HIDDEN_ARGS_PARAM
    }).count();
    let exact = members(&declared).to_vec();
    for (position, (value, span)) in values.iter_mut().enumerate() {
        let actual = ctx.builder.value_php_type(value.value);
        if !is_exact(&exact, &actual) {
            let boxed = if matches!(value.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)) {
                *value
            } else {
                let boxed = ctx.box_value_as_mixed(*value, PhpType::Mixed, Some(*span));
                if ctx.value_is_owning_temporary(*value) {
                    crate::ir_lower::ownership::release_if_owned(ctx, *value, Some(*span));
                }
                boxed
            };
            let storage = match declared.codegen_repr() {
                PhpType::TaggedScalar => PhpType::Mixed,
                _ => declared.clone(),
            };
            let bound = bind_boxed(ctx, boxed, &exact, storage, *span, |ctx, source| {
                binding_expression(ctx, Target::Element(number), source, *span, Some(sig))
            });
            *value = root_evaluated_call_argument(ctx, bound, *span);
        }
        number += usize::from(!named(position));
    }
}

/// Returns whether [`bind_unknown_receiver_arguments`] is still to check and convert the boxed
/// `value` for parameter `index`: converting it earlier would warn about a value PHP refuses.
pub(super) fn awaits_receiver_binding(
    ctx: &LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, value: crate::ir::ValueId,
) -> bool {
    matches!(ctx.call_guard_dispatch, Some(super::GuardDispatch::AnyReceiver { .. }))
        && matches!(ctx.builder.value_type(value), IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union))
        && Target::AnyScalarParam(index).declared(sig).is_some()
}

/// Binds the arguments of a call to `method` on a receiver of unknown class, each as the class
/// the receiver turns out to have declares it.
///
/// `operands` follow `sig`'s parameters when every class shares one, and otherwise `args`.
///
/// The call's own dispatch only converts storage, so without this a strict caller's string
/// reached an `int` parameter as a number and `null` as zero.
pub(super) fn bind_unknown_receiver_arguments(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    method: &str,
    args: &[Expr],
    operands: &mut [crate::ir::ValueId],
    span: Span,
) {
    let positional = operands.len() == args.len()
        && !args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. }));
    if !matches!(ctx.call_guard_dispatch, Some(super::GuardDispatch::AnyReceiver { .. }))
        || sig.is_none() && !positional
    {
        return;
    }
    for (index, operand) in operands.iter_mut().enumerate() {
        *operand = bind_unknown_receiver_argument(ctx, sig, method, index, *operand, span);
    }
}

/// Binds argument `index` as [`bind_unknown_receiver_arguments`] does, and returns it rooted.
///
/// A value every candidate takes unchanged is returned as is, a bound one included.
fn bind_unknown_receiver_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    method: &str,
    index: usize,
    operand: crate::ir::ValueId,
    span: Span,
) -> crate::ir::ValueId {
    let target = Target::AnyScalarParam(index);
    // Only values every candidate takes unchanged stay out of the run-time selection.
    let Some(exact) = super::scalar_param_guards::user_methods_named(ctx, method)
        .filter_map(|sig| target.declared(sig))
        .map(|declared| members(&declared).to_vec())
        .reduce(|common, other| common.into_iter().filter(|ty| other.contains(ty)).collect())
    else {
        return operand;
    };
    let value = lowered_value_from_id(ctx, operand);
    if is_exact(&exact, &ctx.builder.value_php_type(value.value)) {
        return operand;
    }
    let value = if matches!(value.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)) {
        value
    } else {
        let boxed = coerce_value_for_temp(ctx, value, &PhpType::Mixed, span);
        root_evaluated_call_argument(ctx, boxed, span)
    };
    // The shared signature fixes the storage every class receives.
    let storage = sig.and_then(|sig| target.declared(sig)).unwrap_or(PhpType::Mixed);
    let bound = bind_boxed(ctx, value, &exact, storage, span, |ctx, source| {
        binding_expression(ctx, target, source, span, None)
    });
    root_evaluated_call_argument(ctx, bound, span).value
}

/// Returns whether [`bind_fixed_argument`] checks `value` for parameter `index`.
pub(super) fn binds_fixed_argument(
    ctx: &LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, value: crate::ir::ValueId,
) -> bool {
    awaits_receiver_binding(ctx, sig, index, value) || union_to_bind(ctx, sig, index, value).is_some()
}

/// Binds the boxed `value` to fixed parameter `index` at its turn, ahead of later parameters
/// and of a variadic's elements, and returns it rooted; `None` when nothing is left to bind.
///
/// Covers a union parameter, and any scalar one on a receiver of unknown class.
pub(super) fn bind_fixed_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: crate::ir::ValueId,
    span: Span,
) -> Option<crate::ir::ValueId> {
    if awaits_receiver_binding(ctx, sig, index, value) {
        let method = ctx.call_description.clone()?;
        return Some(bind_unknown_receiver_argument(ctx, Some(sig), &method, index, value, span));
    }
    let value = lowered_value_from_id(ctx, value);
    let bound = bind_union_argument(ctx, sig, index, value, span)?;
    Some(root_evaluated_call_argument(ctx, bound, span).value)
}

/// Keeps the boxed `value` when it is one of `exact`, else evaluates the expression `binding`
/// builds over a local holding it. Consumes an owned `value`; the result is owned, in the
/// storage of `result_ty`.
fn bind_boxed(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    exact: &[PhpType],
    result_ty: PhpType,
    span: Span,
    binding: impl FnOnce(&mut LoweringContext<'_, '_>, &str) -> Expr,
) -> LoweredValue {
    let result = ctx.declare_owned_hidden_temp(result_ty.clone());
    let kept = ctx.builder.create_named_block("scalar.binding.exact", Vec::new());
    let done = ctx.builder.create_named_block("scalar.binding.done", Vec::new());
    for member in exact {
        let next = ctx.builder.create_named_block("scalar.binding.next", Vec::new());
        let matches = super::call_arg_coercion::strict_member_predicate(ctx, value.value, member, span);
        ctx.builder.terminate(Terminator::CondBr {
            cond: matches,
            then_target: kept, then_args: Vec::new(),
            else_target: next, else_args: Vec::new(),
        });
        ctx.builder.position_at_end(next);
    }
    // The conversion re-reads the value by name, and a conversion or refusal can throw: the
    // copy it reads and an owned original stay published until it is done.
    let pins = pin_in_flight_owners(ctx, &[value.value], span);
    let source = ctx.declare_hidden_temp(PhpType::Mixed);
    let copy = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
    ctx.store_local(&source, copy, PhpType::Mixed, Some(span));
    let source_slot = ctx.local_slots[&source];
    register_owned_call_operand(ctx, source_slot, span);
    let binding = binding(ctx, &source);
    let outer = ctx.implicit_int_local.replace(source);
    store_expr_into_temp(ctx, &result, result_ty.clone(), &binding, span);
    ctx.implicit_int_local = outer;
    retire_owned_call_operand(ctx, source_slot, span);
    unpin_in_flight_owners(ctx, pins, span);
    ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    ctx.builder.position_at_end(kept);
    if exact.is_empty() {
        ctx.builder.terminate(Terminator::Unreachable);
    } else {
        let copy = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
        store_value_into_temp(ctx, &result, result_ty, copy, span);
        ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    }
    ctx.builder.position_at_end(done);
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    take_owned_temp(ctx, &result, span)
}

/// Builds the conversion of the local `source` for the method the call runs: the one `sig`
/// describes, or per runtime class the implementation that declares `target` or names itself
/// differently. On a receiver of unknown class, one that none of them covers (no such method, or
/// no object at all) takes the value unchanged.
fn binding_expression(
    ctx: &mut LoweringContext<'_, '_>,
    target: Target,
    source: &str,
    span: Span,
    sig: Option<&FunctionSig>,
) -> Expr {
    let unknown_receiver =
        matches!(ctx.call_guard_dispatch, Some(super::GuardDispatch::AnyReceiver { .. }));
    let sig = sig.filter(|_| !unknown_receiver);
    let callable = ctx.call_description.clone().unwrap_or_default();
    let value = Expr::new(ExprKind::Variable(source.to_string()), span);
    let suffix = argument_refusal_suffix(ctx, &callable, span);
    let bind = |label: &str, callee: &str, sig: &FunctionSig| {
        // PHP requires an override to accept at least the overridden parameter's types; one that
        // is not made of scalars (`mixed`, `int|string|array`) takes the value.
        let Some(declared) = target.declared(sig) else { return value.clone() };
        let message = [
            super::enum_argument_guards::runtime_debug_type(&value, span),
            Expr::string_lit(&suffix),
        ].into_iter().fold(
            Expr::string_lit(target.refusal(label, sig, &declared)),
            |left, right| super::enum_argument_guards::concat(left, right, span),
        );
        let refused = Expr::new(ExprKind::Throw(Box::new(Expr::new(ExprKind::NewObject {
            class_name: Name::from_parts(crate::names::NameKind::FullyQualified, vec!["TypeError".into()]),
            args: vec![message],
        }, span))), span);
        if crate::source::current_strict_types() {
            crate::types::param_binding::runtime_strict_scalar_binding(members(&declared), &value, refused)
        } else {
            let declared_at = param_decl_site(callee, target.index(sig)).unwrap_or(span);
            crate::types::param_binding::runtime_weak_scalar_binding(
                members(&declared), &value, declared_at, refused,
            )
        }
    };
    let described = sig.map_or_else(
        || value.clone(),
        |sig| bind(&guard_callee_label(ctx, &callable), &callable, sig),
    );
    if !callable.contains("::") && ctx.call_guard_dispatch.is_none() {
        return described;
    }
    let selection = selected_implementation(ctx, &callable, span, |left, right| {
        target.declared(left) == target.declared(right)
    });
    match selection {
        SelectedImplementation::Described => described,
        // The candidates accept different values and nothing tells which one runs.
        SelectedImplementation::Unknown => value.clone(),
        SelectedImplementation::ByClass(class, implementations) => {
            implementations.into_iter().rev().filter(|implementation| {
                // A class PHP provides binds its own scalar parameters.
                !matches!(target, Target::AnyScalarParam(_))
                    || !super::scalar_param_guards::is_internal_class_callee(ctx, &implementation.description)
            }).fold(described, |otherwise, implementation| {
                let bound = bind(
                    &implementation.label, &implementation.description, &implementation.signature,
                );
                let selected = implementation.classes.iter().map(|name| {
                    Expr::new(ExprKind::BinaryOp {
                        left: Box::new(class.clone()), op: BinOp::StrictEq,
                        right: Box::new(Expr::string_lit(name)),
                    }, span)
                }).reduce(|left, right| Expr::new(ExprKind::BinaryOp {
                    left: Box::new(left), op: BinOp::Or, right: Box::new(right),
                }, span)).expect("an implementation has a class");
                Expr::new(ExprKind::Ternary {
                    condition: Box::new(selected),
                    then_expr: Box::new(bound),
                    else_expr: Box::new(otherwise),
                }, span)
            })
        }
    }
}
