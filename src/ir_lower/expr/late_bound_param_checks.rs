//! Purpose:
//! Decides how the class-like check of an argument follows the method PHP selects at run time,
//! when an override declares the parameter differently from the method the call names.
//!
//! Called from:
//! - `call_arg_coercion`, for the class-like, `Closure` and `array` parameter checks.
//!
//! Key details:
//! - An override may only widen a parameter, so a value the named method accepts is accepted by
//!   every override. The per-class rules are therefore consulted on the refusing edge only.
//! - Rules are ordered from the most derived class up: the first `instanceof` match is the
//!   method the receiver runs.
//! - A selected parameter whose accept set `signature_param_boundary` cannot model (`callable`,
//!   `Closure|string`) is not checked here. That is a gap, not a statement that it takes any
//!   value: `ReceiverCheck::Unmodelled` keeps it apart from `AcceptsAny`.
//! - A raw object slot, and an `iterable` one called through a class, keep the named method's
//!   check: a value it refuses has no representation there. The adapter of an interface method
//!   boxes an `iterable` slot by its payload, so `null` and objects reach a wider parameter; a
//!   scalar, string or closure would arrive as `null` and is refused. A raw `Closure` slot can
//!   hold the descriptor of any callable.

use super::*;
use super::scalar_param_guards::{late_bound_receivers, method_guard_description, GuardDispatch};
use crate::types::object_boundary::{iterable_slot_boundary, signature_param_boundary, ObjectBoundary};

/// What this call can verify about the parameter of the method a receiver class runs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ReceiverCheck {
    /// The parameter is undeclared or `mixed`: no value is refused.
    AcceptsAny,
    /// The parameter refuses values its accept set leaves out, with this `TypeError` prefix.
    Checked(ObjectBoundary, String),
    /// The parameter refuses some values, but its accept set has no runtime test here. The value
    /// passes unchecked, as it does for a call that names this method directly.
    Unmodelled,
    /// The argument goes through a raw `iterable` slot, which would hand the method `null` for a
    /// scalar, a string or a closure. Only the values of this accept set, which the slot can
    /// hold, pass. A refused `null` or object is one the method refuses too, so it is reported
    /// with the method's own prefix when there is one; any other refusal names the called method.
    IterableSlot(ObjectBoundary, Option<String>),
}

/// How the method selected for `class` and its descendants checks the refused argument.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LateBoundRule {
    /// The receiver class the rule applies to.
    class: String,
    /// The check of the selected method.
    check: ReceiverCheck,
}

/// The rules of one argument, or the decision that no receiver is known to select them.
pub(super) enum LateBoundCheck {
    /// The named method's check applies, refined by these rules (none: every receiver runs a
    /// method with the same check).
    Rules(Vec<LateBoundRule>),
    /// An override declares another accept set and the receiver cannot be read, so the argument is unchecked.
    Unchecked,
}

/// Returns whether a rule can let through a value that `named` refuses.
fn widens(rules: &[LateBoundRule], named: &ObjectBoundary) -> bool {
    rules.iter().any(|rule| !matches!(&rule.check, ReceiverCheck::Checked(boundary, _) if boundary == named))
}

/// Collects the rules of parameter `index` for the call being lowered.
pub(super) fn late_bound_check(
    ctx: &LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, named: &ObjectBoundary,
) -> LateBoundCheck {
    let unruled = LateBoundCheck::Rules(Vec::new());
    let Some(description) = ctx.call_description.as_deref() else { return unruled; };
    let Some((declaring, method)) = description.rsplit_once("::") else { return unruled; };
    let storage = sig.params[index].1.codegen_repr();
    let ruled_slot = match storage {
        PhpType::Mixed | PhpType::Callable => true,
        PhpType::Iterable => ctx.interfaces.contains_key(declaring.trim_start_matches('\\')),
        _ => false,
    };
    if !ruled_slot
        || crate::names::php_symbol_key(method) == "__construct"
    {
        return unruled;
    }
    // A call without a recorded dispatch still names the declaring class, whose descendants may
    // be the receiver.
    let unknown = GuardDispatch::LateStatic { class: declaring.to_string(), is_static: false };
    let dispatch = ctx.call_guard_dispatch.as_ref().unwrap_or(&unknown);
    let mut receivers = late_bound_receivers(ctx, description, dispatch, true);
    let depth = |name: &str| std::iter::successors(ctx.classes.get(name), |info| {
        info.parent.as_ref().and_then(|parent| ctx.classes.get(parent))
    }).count();
    // Parents first, so a class repeating its parent's rule is dropped.
    receivers.sort_by_key(|(name, _)| (depth(name), name.clone()));
    let inherited = (ReceiverCheck::Checked(named.clone(), String::new()), description.to_string());
    let mut outcomes = std::collections::HashMap::new();
    let mut rules = Vec::new();
    for (name, selected) in receivers {
        let is_static = matches!(dispatch,
            GuardDispatch::Receiver { is_static: true, .. } | GuardDispatch::LateStatic { is_static: true, .. });
        let callee = method_guard_description(ctx, &name, method, is_static);
        let declared = selected.declared_params.get(index).copied().unwrap_or(false);
        let check = if !declared || selected.params[index].1 == PhpType::Mixed {
            ReceiverCheck::AcceptsAny
        } else {
            signature_param_boundary(selected, index).map_or(ReceiverCheck::Unmodelled,
                |boundary| ReceiverCheck::Checked(boundary, String::new()))
        };
        let outcome = (check.clone(), callee.clone());
        let parent = ctx.classes[&name].parent.as_ref().and_then(|parent| outcomes.get(parent));
        if *parent.unwrap_or(&inherited) != outcome {
            rules.push(LateBoundRule {
                class: name.clone(),
                check: match check {
                    ReceiverCheck::Checked(boundary, _) => ReceiverCheck::Checked(
                        boundary, param_error_prefix(ctx, &callee, selected, index)),
                    ReceiverCheck::AcceptsAny if storage == PhpType::Iterable =>
                        ReceiverCheck::IterableSlot(iterable_slot_boundary(None), None),
                    ReceiverCheck::Unmodelled if storage == PhpType::Iterable =>
                        ReceiverCheck::IterableSlot(
                            iterable_slot_boundary(Some(&selected.params[index].1)),
                            Some(param_error_prefix(ctx, &callee, selected, index)),
                        ),
                    unchecked => unchecked,
                },
            });
        }
        outcomes.insert(name, outcome);
    }
    rules.reverse();
    if ctx.call_guard_dispatch.is_none() {
        // Without a receiver, only a check every candidate shares can run. An `iterable` slot
        // keeps the named one, since it cannot carry an unchecked value.
        if storage == PhpType::Iterable { return unruled; }
        return if widens(&rules, named) { LateBoundCheck::Unchecked } else { unruled };
    }
    LateBoundCheck::Rules(rules)
}

/// Checks a boxed argument against `named`, then against the rules of the receiver's class when
/// `named` refuses it. Returns the value on the accepting edge, and whether it may be a value
/// `named` refuses.
#[allow(clippy::too_many_arguments)]
pub(super) fn guard_late_bound_param(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    named: &ObjectBoundary,
    release: bool,
    span: Span,
) -> (LoweredValue, bool) {
    let rules = match late_bound_check(ctx, sig, index, named) {
        LateBoundCheck::Unchecked => return (value, true),
        LateBoundCheck::Rules(rules) => rules,
    };
    let (prefix, suffix) = param_error_text(ctx, sig, index, &sig.params[index].1, span);
    let receiver = match &ctx.call_guard_dispatch {
        Some(GuardDispatch::Receiver { receiver, .. }) => Some(*receiver),
        _ => None,
    };
    let widened = widens(&rules, named);
    let checks = rules.into_iter().map(|rule| (rule.class, rule.check)).collect::<Vec<_>>();
    let value = crate::ir_lower::object_boundary_checks::guard_runtime_value_by_receiver(
        ctx, value, named, &prefix, &suffix, release, span, &checks,
        &mut |ctx, class| receiver_is_instance(ctx, receiver, class, span),
    );
    (value, widened)
}

/// Tests whether the call runs on `class` or a descendant: the receiver object, or the called
/// class of a `static::` call.
fn receiver_is_instance(
    ctx: &mut LoweringContext<'_, '_>, receiver: Option<crate::ir::ValueId>, class: &str, span: Span,
) -> LoweredValue {
    if let Some(receiver) = receiver {
        let data = ctx.intern_class_name(class);
        return ctx.emit_value(Op::InstanceOf, vec![receiver], Some(Immediate::Data(data)),
            PhpType::Bool, Op::InstanceOf.default_effects(), Some(span));
    }
    // `is_a()` folds a `static::class` operand to the lexical class, so it reads the name of the
    // called class from a local.
    let called = lower_expr(ctx, &Expr::new(
        ExprKind::ClassConstant { receiver: StaticReceiver::Static }, span,
    ));
    let name = ctx.declare_hidden_temp(PhpType::Str);
    store_value_into_temp(ctx, &name, PhpType::Str, called, span);
    let called = Expr::new(ExprKind::Variable(name), span);
    lower_expr(ctx, &Expr::new(ExprKind::FunctionCall {
        name: crate::names::Name::unqualified("is_a"),
        args: vec![called, Expr::string_lit(class), Expr::new(ExprKind::BoolLiteral(true), span)],
    }, span))
}
