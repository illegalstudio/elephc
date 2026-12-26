//! Purpose:
//! Lowers `$object->staticMethod()` when only the runtime object tells that the method is static.
//!
//! Called from:
//! - `super::method_calls::lower_method_call()`, once the receiver was evaluated.
//!
//! Key details:
//! - A `mixed` or `object` receiver is tested against each class that introduces a public static
//!   method of that name; its subclasses keep it static, so the ordinary static dispatch then
//!   picks a redeclaration. Every other receiver takes the instance dispatcher unchanged.
//! - The receiver is evaluated once and the arguments only on the branch that runs.

use super::*;
use crate::parser::ast::Visibility;

/// Lowers the call when a program class declares `method` static, or returns `None`.
pub(super) fn lower(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    method: &str,
    args: &[Expr],
    op: Op,
    expr: &Expr,
) -> Option<LoweredValue> {
    if op != Op::MethodCall
        || crate::strict_php::current_source_mode() == crate::source::SourceMode::Internal
        || !is_open_receiver(ctx, object)
    {
        return None;
    }
    let key = php_symbol_key(method);
    let classes = introducing_classes(ctx, &key);
    if classes.is_empty() {
        return None;
    }
    let span = expr.span;
    let instance_type = method_call_result_type(ctx, object.value, method, op, expr);
    let agrees = classes.iter().all(|class| {
        ctx.classes[class].static_methods[&key].return_type == instance_type
    });
    let result_type = if agrees { instance_type } else { PhpType::Mixed };
    let receiver = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let receiver_slot = ctx.local_slots[&receiver];
    store_value_into_temp(ctx, &receiver, PhpType::Mixed, object, span);
    register_owned_call_operand(ctx, receiver_slot, span);
    let result = ctx.declare_owned_hidden_temp(result_type.clone());
    let merge = ctx.builder.create_named_block("method.static.merge", Vec::new());
    let initial = ctx.initialized_slots_snapshot();
    for class in classes {
        let selected = ctx.builder.create_named_block("method.static.selected", Vec::new());
        let next = ctx.builder.create_named_block("method.static.next", Vec::new());
        let probe = ctx.load_local(&receiver, Some(span));
        let name = ctx.intern_class_name(&class);
        let matches = ctx.emit_value(
            Op::InstanceOf, vec![probe.value], Some(Immediate::Data(name)), PhpType::Bool,
            Op::InstanceOf.default_effects(), Some(span),
        );
        ctx.builder.terminate(Terminator::CondBr {
            cond: matches.value,
            then_target: selected, then_args: Vec::new(),
            else_target: next, else_args: Vec::new(),
        });
        ctx.builder.position_at_end(selected);
        if let Some(message) = too_few_arguments(ctx, &class, &key, method, args, span) {
            // Another class may own the method the call means, so this branch fails when it runs.
            super::callable_resolution::lower_callable_guard_arguments(ctx, args);
            if !ctx.builder.insertion_block_is_terminated() {
                let message = Expr::new(ExprKind::StringLiteral(message), span);
                super::enum_argument_guards::throw_message(ctx, "ArgumentCountError", message, span);
            }
            ctx.restore_initialized_slots(initial.clone());
            ctx.builder.position_at_end(next);
            continue;
        }
        let boxed = ctx.load_local(&receiver, Some(span));
        let object_type = PhpType::Object(class);
        let selected_object = ctx.emit_owned_value(
            Op::MixedUnbox, vec![boxed.value], None, object_type.clone(),
            Op::mixed_unbox_effects(&object_type), Some(span),
        );
        let call = super::nullable_method_calls::try_static_only_method_through_receiver(
            ctx, selected_object, method, args, expr,
        ).unwrap_or_else(|| lower_method_call_with_receiver(ctx, selected_object, method, args, op, expr));
        finish_branch(ctx, call, receiver_slot, &result, &result_type, span, merge);
        ctx.restore_initialized_slots(initial.clone());
        ctx.builder.position_at_end(next);
    }
    let boxed = ctx.load_local(&receiver, Some(span));
    let instance = crate::ir_lower::ownership::acquire_if_refcounted(ctx, boxed, Some(span));
    let call = lower_method_call_with_receiver(ctx, instance, method, args, op, expr);
    finish_branch(ctx, call, receiver_slot, &result, &result_type, span, merge);
    ctx.restore_initialized_slots(initial);
    ctx.builder.position_at_end(merge);
    Some(take_owned_temp(ctx, &result, span))
}

/// Returns PHP's error for a call that leaves out a required parameter of `class::method()`.
///
/// A spread or a named argument is bound at run time, where the ordinary call checks it.
fn too_few_arguments(
    ctx: &LoweringContext<'_, '_>,
    class: &str,
    key: &str,
    method: &str,
    args: &[Expr],
    span: Span,
) -> Option<String> {
    if args.iter().any(|arg| is_spread_arg(arg) || matches!(arg.kind, ExprKind::NamedArg { .. })) {
        return None;
    }
    let info = &ctx.classes[class];
    let signature = &info.static_methods[key];
    let required = crate::types::call_args::required_param_count(signature);
    if args.len() >= required {
        return None;
    }
    let callee = format!("{class}::{method}");
    Some(if info.is_internal {
        let maximum = crate::types::call_args::regular_param_count(signature);
        super::callable_resolution::callable_arity_message(&callee, required, maximum, args.len())
    } else {
        super::callable_resolution::callable_user_function_arity_message(
            ctx, &callee, signature, required, args.len(), span,
        )
    })
}

/// Stores one branch's result, releases the shared receiver, and joins the merge block.
fn finish_branch(
    ctx: &mut LoweringContext<'_, '_>,
    call: LoweredValue,
    receiver: crate::ir::LocalSlotId,
    result: &str,
    result_type: &PhpType,
    span: Span,
    merge: crate::ir::BlockId,
) {
    store_value_into_temp(ctx, result, result_type.clone(), call, span);
    retire_owned_call_operand(ctx, receiver, span);
    branch_to(ctx, merge);
}

/// Returns whether the receiver's static type leaves its class open.
fn is_open_receiver(ctx: &LoweringContext<'_, '_>, object: LoweredValue) -> bool {
    let ty = ctx.builder.value_php_type(object.value);
    if let Some((class, _)) = singular_object_class(&ty) {
        return class.is_empty() || class.eq_ignore_ascii_case("object");
    }
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
}

/// Returns the classes whose public static `method` no parent class declares, sorted by name.
fn introducing_classes(ctx: &LoweringContext<'_, '_>, method: &str) -> Vec<String> {
    let mut classes = ctx.classes.iter()
        .filter(|(name, info)| {
            // `FFI::new()` and its like are static and instance methods at once.
            !name.eq_ignore_ascii_case("FFI")
                && info.static_methods.contains_key(method)
                && !info.methods.contains_key(method)
                && info.static_method_visibilities.get(method).is_none_or(|visibility| *visibility == Visibility::Public)
                && !info.parent.as_deref()
                    .and_then(|parent| ctx.classes.get(parent.trim_start_matches('\\')))
                    .is_some_and(|parent| parent.static_methods.contains_key(method))
        })
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    classes.sort();
    classes
}
