//! Purpose:
//! Calls a stored bound method callable (`$f = $o->m(...); $f($x)`) whose method has
//! by-reference parameters, including when the receiver's runtime class overrides it.
//!
//! Called from:
//! - `closure_calls::lower_closure_call`.
//!
//! Key details:
//! - The descriptor's invoker takes boxed arguments, which cannot expose the caller's storage
//!   in the layout a by-reference parameter is compiled for. The call is therefore a typed
//!   method call on the receiver the descriptor holds, whatever its source local holds now.
//! - An override whose parameters or defaults differ gets its own branch, so omitted arguments,
//!   parameter names and conversions follow the method that runs. Other overrides share the
//!   branch of the method they agree with, which dispatches through the vtable.
//! - Only the selected branch evaluates the arguments, after the class tests.

use super::*;

/// Lowers the call as one typed method call per distinct parameter list, selected by class.
///
/// `class_name` is the receiver's static class when the callable was created, and `result_type`
/// the result of that class's method, which every branch converts its own result to.
pub(super) fn lower_bound_reference_call(
    ctx: &mut LoweringContext<'_, '_>,
    callable: LoweredValue,
    class_name: &str,
    method: &str,
    args: &[Expr],
    result_type: PhpType,
    expr: &Expr,
) -> LoweredValue {
    let class_name = class_name.trim_start_matches('\\');
    let span = expr.span;
    let receiver = ctx.emit_value(
        Op::CallableReceiver, vec![callable.value], None, PhpType::Object(class_name.to_string()),
        Op::CallableReceiver.default_effects(), Some(span),
    );
    ctx.builder.set_value_ownership(receiver.value, Ownership::Borrowed);
    let method_key = php_symbol_key(method);
    let arms = if super::method_metadata::instance_method_is_overridden(ctx, class_name, &method_key) {
        override_arms(ctx, class_name, &method_key)
    } else {
        Vec::new()
    };
    if arms.is_empty() {
        return lower_arm_call(ctx, receiver, class_name, method, args, expr);
    }
    let result = (result_type != PhpType::Void)
        .then(|| ctx.declare_owned_hidden_temp(result_type.clone()));
    let split_initialized = ctx.initialized_slots_snapshot();
    let merge = ctx.builder.create_named_block("bound_reference.merge", Vec::new());
    let mut join = crate::ir_lower::stmt::ExprBranchJoin::at_split(ctx);
    let mut reachable_initialized = Vec::new();
    for arm in arms.into_iter().map(Some).chain([None]) {
        let next = arm.as_ref().map(|(class, _)| {
            let selected = ctx.builder.create_named_block("bound_reference.selected", Vec::new());
            let next = ctx.builder.create_named_block("bound_reference.next", Vec::new());
            let class = ctx.intern_class_name(class);
            let matches = ctx.emit_value(
                Op::InstanceOf, vec![receiver.value], Some(Immediate::Data(class)), PhpType::Bool,
                Op::InstanceOf.default_effects(), Some(span),
            );
            ctx.builder.terminate(Terminator::CondBr {
                cond: matches.value, then_target: selected, then_args: Vec::new(),
                else_target: next, else_args: Vec::new(),
            });
            ctx.builder.position_at_end(selected);
            next
        });
        ctx.restore_initialized_slots(split_initialized.clone());
        join.enter_arm(ctx);
        // The checker bound the arguments against the static class's method only.
        let rejected = arm.as_ref().is_some_and(|(class, signature)| {
            super::selected_method_arguments::reject_invalid_at_call_site(
                ctx, class, method, signature, args, span,
            )
        });
        if !rejected {
            let class = arm.as_ref().map_or(class_name, |(class, _)| class);
            let value = lower_arm_call(ctx, receiver, class, method, args, expr);
            if !ctx.builder.insertion_block_is_terminated() {
                if let Some(result) = &result {
                    store_value_into_temp(ctx, result, result_type.clone(), value, span);
                }
                reachable_initialized.push(ctx.initialized_slots_snapshot());
            }
        }
        join.leave_arm(ctx);
        if let Some(next) = next {
            ctx.builder.position_at_end(next);
        }
    }
    join.finish(ctx, merge, span);
    let initialized = reachable_initialized
        .into_iter()
        .reduce(|mut all, arm| { all.retain(|slot| arm.contains(slot)); all })
        .unwrap_or(split_initialized);
    ctx.restore_initialized_slots(initialized);
    match result {
        Some(result) => take_owned_temp(ctx, &result, span),
        None => lower_null(ctx, expr),
    }
}

/// Calls `method` on the receiver as an object of `class_name`, whose signature binds `args`.
fn lower_arm_call(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: LoweredValue,
    class_name: &str,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let receiver = ctx.emit_value(
        Op::Borrow, vec![receiver.value], None, PhpType::Object(class_name.to_string()),
        Op::Borrow.default_effects(), Some(expr.span),
    );
    // `$f($v)`: the checker recorded no argument sites, as for any bound method callable.
    ctx.scalar_guards_unrecorded = true;
    let value = super::nullable_method_calls::lower_method_call_with_receiver_direct(
        ctx, receiver, method, args, Op::MethodCall, expr,
    );
    ctx.scalar_guards_unrecorded = false;
    value
}

/// Lists the classes below `root` that bind arguments unlike their parent, most derived first.
///
/// Object-argument variance lets a generic receiver hold a sibling instantiation, whose defaults
/// can differ (`self::class`), so siblings count as classes below `root` that compare to it.
/// An `instanceof` test in this order selects the nearest such class of any receiver; a class
/// that is not listed binds like its nearest listed ancestor, or like `root`.
fn override_arms(
    ctx: &LoweringContext<'_, '_>,
    root: &str,
    method_key: &str,
) -> Vec<(String, FunctionSig)> {
    let siblings = sibling_instantiations(ctx, root);
    let mut arms = ctx.classes.iter()
        .filter(|(name, _)| name.as_str() != root)
        .filter(|(name, _)| std::iter::once(root).chain(siblings.iter().copied())
            .any(|base| crate::types::receiver_methods::class_is_a(
                ctx.classes, ctx.interfaces, name, base,
            )))
        .filter_map(|(name, info)| {
            let signature = class_method_signature(ctx, name, method_key)?;
            // A sibling is no descendant of `root`, whose branch it takes unless it is listed.
            // Neither is a class whose parent does not implement the interface `root`.
            let below_root = |parent: &&str| crate::types::receiver_methods::class_is_a(
                ctx.classes, ctx.interfaces, parent, root,
            );
            let base = if siblings.contains(&name.as_str()) {
                root
            } else if ctx.interfaces.contains_key(root) {
                info.parent.as_deref().filter(below_root).unwrap_or(root)
            } else {
                info.parent.as_deref()?
            };
            let parent = class_method_signature(ctx, base, method_key)?;
            (!binds_arguments_alike(signature, parent))
                .then(|| (ancestor_count(ctx, name), info.class_id, name.clone(), signature.clone()))
        })
        .collect::<Vec<_>>();
    arms.sort_by_key(|(depth, class_id, ..)| (std::cmp::Reverse(*depth), *class_id));
    arms.into_iter().map(|(_, _, name, signature)| (name, signature)).collect()
}

/// Returns the other instantiations of `root`'s generic class that variance can put in its place.
fn sibling_instantiations<'a>(ctx: &'a LoweringContext<'_, '_>, root: &str) -> Vec<&'a str> {
    if crate::generics::dispatch::has_fixed_instantiation(root) {
        return Vec::new();
    }
    let Some((base, _)) = root.split_once('<') else {
        return Vec::new();
    };
    ctx.classes.keys().map(String::as_str)
        .filter(|name| *name != root)
        .filter(|name| name.split_once('<').is_some_and(|(prefix, _)| prefix == base))
        .collect()
}

/// Returns whether two methods turn the same source arguments into the same operands.
fn binds_arguments_alike(left: &FunctionSig, right: &FunctionSig) -> bool {
    left.params == right.params
        && left.defaults == right.defaults
        && left.ref_params == right.ref_params
        && left.variadic == right.variadic
}

/// Counts the ancestors of `class_name`, so a subclass sorts apart from its parents.
fn ancestor_count(ctx: &LoweringContext<'_, '_>, class_name: &str) -> usize {
    std::iter::successors(ctx.classes.get(class_name), |info| {
        info.parent.as_deref().and_then(|parent| ctx.classes.get(parent))
    })
    .count()
}
