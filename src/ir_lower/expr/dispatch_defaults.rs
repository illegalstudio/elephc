//! Purpose:
//! Selects the default of an omitted argument from the method PHP dispatches to at run time,
//! not from the method the receiver's static type names.
//!
//! Called from:
//! - Instance, nullsafe, interface and `static::` method lowering, right before the arguments
//!   are lowered (`method_calls`, `nullable_method_calls`, `static_method_calls`).
//!
//! Key details:
//! - The caller fills omitted defaults, so the callee ABI and the argument count it receives
//!   (`func_num_args()`) stay those of the source call; only the filled-in value is selected.
//! - Every class a receiver can have is known at compile time. When an override's default
//!   differs, the omitted parameter's default becomes a lazy ternary over class tests, so only
//!   the selected default is evaluated, at the point an ordinary default would be.
//! - The class tests run before the arguments, into scalar temporaries: they need no owner of
//!   the receiver, and an argument cannot change its class.
//! - Schema construction already bound `self::`/`parent::` in a default to its declaring class,
//!   so an override's default keeps its own scope at any call site.
//! - A default whose parameter is by reference, or has another type in the override, cannot be
//!   passed through this signature; `dispatch_default_calls` branches those calls instead.
//! - A call that omits nothing, or whose overrides agree on every omitted default, lowers
//!   exactly as before.

use super::*;
use super::scalar_param_guards::GuardDispatch;

/// One runtime class test and the classes it selects.
pub(super) struct Arm {
    /// The `instanceof` target for a receiver object; for a late-bound class, the class whose
    /// method body the tested classes run.
    pub(super) class: String,
    /// Ids of the exact called classes a `static::` test compares against.
    class_ids: Vec<u64>,
    /// The overriding method's signature.
    pub(super) signature: FunctionSig,
}

impl Arm {
    /// Emits the runtime test of this arm, on the receiver object or the called class id.
    pub(super) fn emit_test(
        &self, ctx: &mut LoweringContext<'_, '_>, receiver: Option<crate::ir::ValueId>,
        called_class_id: Option<LoweredValue>, span: Span,
    ) -> LoweredValue {
        match (receiver, called_class_id) {
            (Some(receiver), _) => {
                let class = ctx.intern_class_name(&self.class);
                ctx.emit_value(Op::InstanceOf, vec![receiver], Some(Immediate::Data(class)),
                    PhpType::Bool, Op::InstanceOf.default_effects(), Some(span))
            }
            (None, Some(called)) => emit_class_id_test(ctx, called, &self.class_ids, span),
            (None, None) => unreachable!("a late-bound call loads its called class id"),
        }
    }
}

/// Returns `sig` with each omitted, override-dependent default replaced by a runtime selection.
///
/// Reads the call's dispatch from `ctx.call_guard_dispatch`, which the caller publishes first.
/// Returns `None` when `sig`'s own defaults are the right ones for every possible callee, or
/// when `resolved` says `dispatch_default_calls` already selected the callee's class.
pub(super) fn select_omitted_defaults(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    method: &str,
    args: &[Expr],
    span: Span,
    resolved: bool,
) -> Option<FunctionSig> {
    if resolved {
        return None;
    }
    let sig = sig?;
    let dispatch = ctx.call_guard_dispatch.clone()?;
    let (omitted, arms) = call_dispatch_arms(ctx, sig, &dispatch, method, args)?;
    let receiver = match dispatch {
        GuardDispatch::Receiver { receiver, .. } => Some(receiver),
        _ => None,
    };
    let called_class_id = receiver.is_none().then(|| ctx.emit_value(
        Op::LoadCalledClassId, Vec::new(), None, PhpType::Int,
        Op::LoadCalledClassId.default_effects(), Some(span),
    ));
    let mut selected = sig.clone();
    // The first matching arm wins, so the ternaries nest from the last arm outwards.
    for arm in arms.iter().rev() {
        let matches = arm.emit_test(ctx, receiver, called_class_id, span);
        let test = ctx.declare_hidden_temp(PhpType::Bool);
        ctx.store_local(&test, matches, PhpType::Bool, Some(span));
        for &index in &omitted {
            // A by-reference parameter would bind the storage of the ternary's result.
            if sig.ref_params.get(index).copied().unwrap_or(false) { continue; }
            let Some(default) = arm.signature.defaults.get(index).cloned().flatten() else { continue };
            let Some(otherwise) = selected.defaults[index].take() else { continue };
            selected.defaults[index] = Some(if default == otherwise { otherwise } else {
                let span = default.span;
                Expr::new(ExprKind::Ternary {
                    condition: Box::new(Expr::new(ExprKind::Variable(test.clone()), span)),
                    then_expr: Box::new(default),
                    else_expr: Box::new(otherwise),
                }, span)
            });
        }
    }
    Some(selected)
}

/// Returns the possibly omitted parameters and the classes whose defaults for them differ.
///
/// `None` when the call omits nothing, binds its method statically, or every method it can reach
/// agrees with `sig`.
pub(super) fn call_dispatch_arms(
    ctx: &LoweringContext<'_, '_>, sig: &FunctionSig, dispatch: &GuardDispatch, method: &str,
    args: &[Expr],
) -> Option<(Vec<usize>, Vec<Arm>)> {
    let omitted = possibly_omitted_params(sig, args);
    if omitted.is_empty() {
        return None;
    }
    let (has_receiver, class, is_static) = match dispatch {
        GuardDispatch::Exact => return None,
        GuardDispatch::Receiver { class, is_static, .. } => (true, class, *is_static),
        GuardDispatch::LateStatic { class, is_static } => (false, class, *is_static),
    };
    let arms = override_arms(ctx, sig, class.trim_start_matches('\\'), &php_symbol_key(method),
        is_static, has_receiver, &omitted);
    (!arms.is_empty()).then_some((omitted, arms))
}

/// Returns the regular parameters with a default that `args` may leave out.
///
/// A spread can supply any number of positions and names, so every defaulted parameter that is
/// neither covered by the arguments before it nor named explicitly may be omitted.
fn possibly_omitted_params(sig: &FunctionSig, args: &[Expr]) -> Vec<usize> {
    let regular = crate::types::call_args::regular_param_count(sig);
    let positional = args.iter()
        .take_while(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)))
        .count();
    (positional..regular)
        .filter(|index| sig.defaults.get(*index).is_some_and(Option::is_some))
        .filter(|index| !args.iter().any(|arg| matches!(&arg.kind,
            ExprKind::NamedArg { name, .. } if *name == sig.params[*index].0)))
        .collect()
}

/// Collects the classes below `root` whose selected method has another omitted default.
///
/// For an object receiver the arms are `instanceof` tests, most derived class first, one per
/// class whose defaults differ from its parent's: a class (declared by `eval()` included) takes
/// the defaults of its nearest tested ancestor. For a late-bound class they group exact ids by
/// the class whose method body runs.
fn override_arms(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    root: &str,
    method_key: &str,
    is_static: bool,
    has_receiver: bool,
    omitted: &[usize],
) -> Vec<Arm> {
    let root_info = ctx.classes.get(root);
    // `static::m()` on an instance method dispatches like `$this->m()`.
    let is_static = is_static && root_info.is_none_or(|info| info.static_methods.contains_key(method_key));
    let private = root_info.is_some_and(|info| {
        let visibilities = if is_static { &info.static_method_visibilities } else { &info.method_visibilities };
        visibilities.get(method_key) == Some(&Visibility::Private)
    });
    // An ordinary call to a private method never reaches a subclass's method of that name; a
    // `static::` call to one is dispatched by `private_late_static_calls`.
    if private {
        return Vec::new();
    }
    let differs = |left: &FunctionSig, right: &FunctionSig| omitted.iter().any(|&index| {
        left.defaults.get(index).is_some_and(Option::is_some)
            && left.defaults.get(index) != right.defaults.get(index)
    });
    let mut classes = ctx.classes.iter()
        .filter(|(name, _)| name.as_str() != root && is_receiver_class(ctx, name, root))
        .map(|(name, info)| (std::cmp::Reverse(ancestor_count(ctx, name)), info.class_id, name))
        .collect::<Vec<_>>();
    classes.sort();
    let mut arms: Vec<Arm> = Vec::new();
    for (_, class_id, name) in classes {
        let Some(signature) = selected_signature(ctx, name, method_key, is_static) else { continue };
        if has_receiver {
            let inherited = ctx.classes[name].parent.as_deref()
                .filter(|parent| is_receiver_class(ctx, parent, root))
                .and_then(|parent| selected_signature(ctx, parent, method_key, is_static))
                .unwrap_or(sig);
            if differs(signature, inherited) {
                arms.push(Arm { class: name.clone(), class_ids: Vec::new(), signature: signature.clone() });
            }
        } else if differs(signature, sig)
            && !ctx.classes[name].abstract_static_methods.contains(method_key)
        {
            let owner = ctx.classes[name].static_method_impl_classes.get(method_key).unwrap_or(name);
            match arms.iter_mut().find(|arm| arm.class == *owner) {
                Some(arm) => arm.class_ids.push(class_id),
                None => arms.push(Arm {
                    class: owner.clone(), class_ids: vec![class_id], signature: signature.clone(),
                }),
            }
        }
    }
    arms
}

/// Returns the signature of the method `class_name` runs, from its declaring implementation.
fn selected_signature<'a>(
    ctx: &'a LoweringContext<'_, '_>,
    class_name: &str,
    method_key: &str,
    is_static: bool,
) -> Option<&'a FunctionSig> {
    if !is_static {
        return class_method_signature(ctx, class_name, method_key);
    }
    let info = ctx.classes.get(class_name)?;
    info.static_method_impl_classes.get(method_key)
        .and_then(|owner| ctx.classes.get(owner))
        .and_then(|owner| owner.static_methods.get(method_key))
        .or_else(|| info.static_methods.get(method_key))
}

/// Returns whether `class_name` is `root`, extends it, or (itself or by inheritance) implements it.
fn is_receiver_class(ctx: &LoweringContext<'_, '_>, class_name: &str, root: &str) -> bool {
    is_same_or_descendant_class(ctx, class_name, root)
        || ctx.classes.get(class_name).is_some_and(|info| info.interfaces.iter()
            .any(|interface| interface.trim_start_matches('\\') == root))
}

/// Counts the ancestors of `class_name`, to order classes from most to least derived.
fn ancestor_count(ctx: &LoweringContext<'_, '_>, class_name: &str) -> usize {
    std::iter::successors(ctx.classes.get(class_name), |info| {
        info.parent.as_deref().and_then(|parent| ctx.classes.get(parent))
    }).count()
}

/// Emits a branch-free test of the called class id against a nonempty id list.
fn emit_class_id_test(
    ctx: &mut LoweringContext<'_, '_>, called: LoweredValue, class_ids: &[u64], span: Span,
) -> LoweredValue {
    let mut matches: Option<LoweredValue> = None;
    for class_id in class_ids {
        let class_id = ctx.emit_value(Op::ConstI64, Vec::new(),
            Some(Immediate::I64(*class_id as i64)), PhpType::Int,
            Op::ConstI64.default_effects(), Some(span));
        let equal = ctx.emit_value(Op::ICmp, vec![called.value, class_id.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)), PhpType::Bool,
            Op::ICmp.default_effects(), Some(span));
        matches = Some(match matches {
            None => equal,
            Some(previous) => ctx.emit_value(Op::IBitOr, vec![previous.value, equal.value], None,
                PhpType::Bool, Op::IBitOr.default_effects(), Some(span)),
        });
    }
    matches.expect("a late-bound arm names at least one class")
}
