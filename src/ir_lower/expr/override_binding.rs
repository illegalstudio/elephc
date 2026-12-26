//! Purpose:
//! Compares how one call's arguments bind to a statically known method and to an override of it:
//! which source argument or declaration default fills each parameter, and under which type.
//!
//! Called from:
//! - `crate::ir_lower::expr::override_dispatch`, to find the overrides that need their own arm.
//!
//! Key details:
//! - The shared `CallArgPlan` decides every binding; nothing here matches names itself.
//! - Two bindings agree when the words the ordinary call passes mean the same to the override.
//!   Parameters the override appends are left to the retired-slot adapters, which already
//!   supply the override's own defaults.
//! - A runtime unpack can carry any key, so it agrees only when names and defaults agree.

use super::*;

/// What fills one parameter position (regular parameters, then positional variadic entries).
#[derive(Clone, Debug)]
enum BoundSlot {
    Source(usize),
    Default(Expr),
}

/// One call's arguments bound to one method signature.
struct CallBinding {
    slots: Vec<BoundSlot>,
    /// String-keyed variadic entries: the key and the source argument.
    named_variadic: Vec<(String, usize)>,
}

/// How an override binds a call, compared with the method the call was checked against.
pub(super) enum OverrideBinding {
    /// The ordinary virtual call already passes the right words.
    Same,
    /// The override needs its arguments bound against its own signature.
    Differs(DifferingBinding),
}

/// What the lowering of an arm has to know about the arguments of a differing binding.
#[derive(Default)]
pub(super) struct DifferingBinding {
    /// Some argument reaches a parameter whose declared type the checker did not validate it
    /// against, so it must be checked at run time.
    pub(super) guarded: bool,
    /// Source arguments the override takes by reference and the checked method by value.
    pub(super) added_references: Vec<usize>,
    /// Source arguments either method takes by reference, which must stay places.
    pub(super) references: Vec<usize>,
}

/// Binds `args` to `signature`; `None` when a runtime unpack hides the binding.
fn bind(
    ctx: &LoweringContext<'_, '_>, signature: &FunctionSig, args: &[Expr], span: Span,
) -> Result<Option<CallBinding>, crate::types::call_args::CallArgPlanError> {
    use crate::types::call_args::PlannedRegularArg;
    let regular = crate::types::call_args::regular_param_count(signature);
    let plan = crate::types::call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
        &crate::types::call_args::required_argument_binding_signature(signature), args, span,
        regular, false,
        signature.variadic.is_some() && !crate::func_args::sig_collects_surplus_args(signature),
        &assoc_spread_sources(ctx, args),
    )?;
    let mut slots = Vec::new();
    let mut named_variadic = Vec::new();
    if plan.first_named_pos.is_none() {
        let Some(values) =
            crate::types::call_args::expand_planned_positional_spreads(&plan.source_args)
        else { return Ok(None); };
        slots.extend((0..values.len()).map(BoundSlot::Source));
        slots.extend(signature.defaults.iter().take(regular).skip(values.len())
            .filter_map(|default| default.clone().map(BoundSlot::Default)));
        return Ok(Some(CallBinding { slots, named_variadic }));
    }
    for argument in &plan.regular_args {
        slots.push(match argument {
            PlannedRegularArg::Source { source_index, .. } => BoundSlot::Source(*source_index),
            PlannedRegularArg::Default(default) => BoundSlot::Default(default.clone()),
            PlannedRegularArg::SpreadElement { .. } => return Ok(None),
        });
    }
    for argument in &plan.variadic_args {
        match (&argument.key, &argument.expr.kind) {
            (_, ExprKind::Spread(_)) => return Ok(None),
            (Some(key), _) => named_variadic.push((key.clone(), argument.source_index)),
            (None, _) => slots.push(BoundSlot::Source(argument.source_index)),
        }
    }
    Ok(Some(CallBinding { slots, named_variadic }))
}

/// Compares the binding of `args` to `selected` (an override) with the binding to `base`, the
/// signature the call was checked against.
///
/// Returns `None` when the arguments do not bind to `base` at all, which leaves the call to the
/// ordinary lowering. An override that rejects the arguments differs: its arm throws.
pub(super) fn compare(
    ctx: &LoweringContext<'_, '_>, base: &FunctionSig, selected: &FunctionSig,
    args: &[Expr], span: Span,
) -> Option<OverrideBinding> {
    let base_binding = bind(ctx, base, args, span).ok()?;
    let selected_binding = match bind(ctx, selected, args, span) {
        Ok(binding) => binding,
        Err(_) => return Some(OverrideBinding::Differs(DifferingBinding::default())),
    };
    let (Some(base_binding), Some(selected_binding)) = (base_binding, selected_binding) else {
        if unpacks_alike(base, selected) { return Some(OverrideBinding::Same); }
        // Both signatures take the same positions by reference, and the checker refuses an
        // unpack into them, so only the parameter types can disagree.
        let guarded = (0..selected.params.len())
            .any(|index| !accepts_checked_argument(base, index, selected, index)
                || !same_types_across_names(base, selected));
        return Some(OverrideBinding::Differs(DifferingBinding { guarded, ..Default::default() }));
    };
    if same_binding(&base_binding, &selected_binding) { return Some(OverrideBinding::Same); }
    let mut differing = DifferingBinding::default();
    let sources = source_parameters(&base_binding, base);
    for (source, parameter) in source_parameters(&selected_binding, selected) {
        let Some((_, checked)) = sources.iter().find(|(index, _)| *index == source) else { continue; };
        let reference = |signature: &FunctionSig, index: usize|
            signature.ref_params.get(index).copied().unwrap_or(false);
        let (was, is) = (reference(base, *checked), reference(selected, parameter));
        if was || is { differing.references.push(source); }
        if is && !was { differing.added_references.push(source); }
        differing.guarded |= !accepts_checked_argument(base, *checked, selected, parameter);
    }
    Some(OverrideBinding::Differs(differing))
}

/// Whether the words a call bound to `base` passes mean the same to the override.
fn same_binding(base: &CallBinding, selected: &CallBinding) -> bool {
    let mut base_named = base.named_variadic.clone();
    let mut selected_named = selected.named_variadic.clone();
    base_named.sort();
    selected_named.sort();
    base_named == selected_named
        && base.slots.len() <= selected.slots.len()
        && selected.slots.iter().enumerate().all(|(index, slot)| {
            match (base.slots.get(index), slot) {
                (Some(BoundSlot::Source(left)), BoundSlot::Source(right)) => left == right,
                (Some(BoundSlot::Default(left)), BoundSlot::Default(right)) => same_default(left, right),
                // An appended optional parameter, which the slot's adapter fills.
                (None, BoundSlot::Default(_)) => true,
                _ => false,
            }
        })
}

/// Pairs each source argument with the physical parameter it binds to.
fn source_parameters(binding: &CallBinding, signature: &FunctionSig) -> Vec<(usize, usize)> {
    let regular = crate::types::call_args::regular_param_count(signature);
    let collector = signature.params.len().saturating_sub(1);
    binding.slots.iter().enumerate()
        .filter_map(|(index, slot)| match slot {
            BoundSlot::Source(source) => Some((*source, if index < regular { index } else { collector })),
            BoundSlot::Default(_) => None,
        })
        .chain(binding.named_variadic.iter().map(|(_, source)| (*source, collector)))
        .collect()
}

/// Whether every runtime unpack binds alike: same names, defaults and collector position.
fn unpacks_alike(base: &FunctionSig, selected: &FunctionSig) -> bool {
    let regular = crate::types::call_args::regular_param_count;
    let default = |signature: &FunctionSig, index: usize| signature.defaults.get(index).cloned().flatten();
    regular(base) <= regular(selected)
        && (0..regular(base)).all(|index| {
            base.params[index].0 == selected.params[index].0
                && match (default(base, index), default(selected, index)) {
                    (Some(left), Some(right)) => same_default(&left, &right),
                    (None, None) => true,
                    _ => false,
                }
        })
        && (regular(base)..regular(selected)).all(|index| default(selected, index).is_some())
}

/// Whether a parameter name keeps its declared type in both signatures, so that a named unpack
/// entry checked against one is valid for the other.
fn same_types_across_names(base: &FunctionSig, selected: &FunctionSig) -> bool {
    selected.params.iter().enumerate().all(|(index, (name, _))| {
        base.params.iter().position(|(other, _)| other == name)
            .is_some_and(|other| accepts_checked_argument(base, other, selected, index))
    })
}

/// Whether parameter `parameter` of `selected` accepts, unchecked, every value the checker let
/// through for parameter `checked` of `base`.
fn accepts_checked_argument(
    base: &FunctionSig, checked: usize, selected: &FunctionSig, parameter: usize,
) -> bool {
    let declared = |signature: &FunctionSig, index: usize| {
        let declared = signature.declared_params.get(index).copied().unwrap_or(false);
        declared.then(|| {
            let ty = signature.params[index].1.clone();
            let collector = signature.variadic.as_deref() == Some(signature.params[index].0.as_str());
            match ty {
                PhpType::Array(element) if collector => *element,
                other => other,
            }
        })
    };
    match declared(selected, parameter) {
        None | Some(PhpType::Mixed) => true,
        Some(target) => declared(base, checked).as_ref() == Some(&target),
    }
}

/// Whether two declaration defaults always evaluate to the same value.
///
/// `self::X` and `static::X` name each declaring class, so they never compare equal here.
fn same_default(left: &Expr, right: &Expr) -> bool {
    left == right && is_scope_free_constant(left)
}

/// Whether a constant expression reads nothing relative to the class that declares it.
fn is_scope_free_constant(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::ConstRef(_) => true,
        ExprKind::ScopedConstantAccess { receiver, .. } | ExprKind::ClassConstant { receiver } =>
            matches!(receiver, StaticReceiver::Named(_)),
        ExprKind::Negate(value) | ExprKind::Not(value) | ExprKind::BitNot(value) =>
            is_scope_free_constant(value),
        ExprKind::BinaryOp { left, right, .. } =>
            is_scope_free_constant(left) && is_scope_free_constant(right),
        ExprKind::ArrayLiteral(items) => items.iter().all(is_scope_free_constant),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter()
            .all(|(key, value)| is_scope_free_constant(key) && is_scope_free_constant(value)),
        _ => false,
    }
}
