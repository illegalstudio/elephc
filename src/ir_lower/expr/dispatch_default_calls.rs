//! Purpose:
//! Branches a whole call by runtime class when an override's omitted default cannot travel
//! through the parameter the receiver's static type declares.
//!
//! Called from:
//! - Instance, nullsafe and interface lowering (`method_calls`, `nullable_method_calls`) and
//!   object-receiver or `static::` static lowering (`static_method_calls`), before arguments.
//!
//! Key details:
//! - `dispatch_defaults` normally selects just the default value. That value is converted to the
//!   static type's parameter, so `m(mixed $x = 7)` behind `m(string $x = "a")` would receive
//!   `"7"`; and a by-reference default needs the call-scoped cell an ordinary call gives it.
//! - Each arm calls the method through the class that declares the selected default, so its own
//!   signature binds the arguments. Only the selected arm evaluates them; the receiver is
//!   evaluated once, before the branch.
//! - An arm sets `ctx.dispatch_defaults_resolved`, which the call it lowers takes on entry: its
//!   descendants with other defaults were already tested, so it must not dispatch again.

use super::*;
use super::dispatch_defaults::{call_dispatch_arms, Arm};

/// The call an arm repeats against its own class.
#[derive(Clone, Copy)]
enum ArmCall {
    /// An instance call, with its opcode (`MethodCall` or `NullsafeMethodCall`).
    Instance(Op),
    /// A static method called through an object receiver.
    ObjectStatic,
    /// `static::m()`, forwarding the called class.
    LateStatic,
}

/// Lowers `$object->method(args)` as a branch per runtime class, or returns `None` when
/// selecting the default values alone (or nothing) is enough.
pub(super) fn try_lower_instance_call(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, method: &str,
    args: &[Expr], op: Op, expr: &Expr,
) -> Option<LoweredValue> {
    if !matches!(op, Op::MethodCall | Op::NullsafeMethodCall) {
        return None;
    }
    let object_type = ctx.builder.value_php_type(object.value);
    let class = crate::types::checker::single_object_class_name(&object_type)?;
    let signature = method_signature(ctx, object.value, method)?;
    let dispatch = GuardDispatch::Receiver {
        receiver: object.value, class: class.clone(), is_static: false,
    };
    let result_type = method_call_result_type(ctx, object.value, method, op, expr);
    let arms = whole_call_arms(ctx, &signature, &dispatch, method, args, &result_type)?;
    // The caller already guarded a `?C` receiver, which still holds a boxed cell.
    let object = if matches!(object_type.codegen_repr(), PhpType::Object(_)) { object } else {
        coerce_value_for_temp(ctx, object, &PhpType::Object(class), expr.span)
    };
    Some(lower_branches(
        ctx, Some(object), ArmCall::Instance(op), None, method, args, expr, arms, result_type,
    ))
}

/// Lowers `static::m()` or a static method called through an object as a branch per class, or
/// returns `None` when selecting the default values alone (or nothing) is enough.
///
/// The caller keeps the ownership of `object_receiver`.
pub(super) fn try_lower_static_call(
    ctx: &mut LoweringContext<'_, '_>, receiver: &StaticReceiver, method: &str, args: &[Expr],
    expr: &Expr, object_receiver: Option<crate::ir::ValueId>, signature: Option<&FunctionSig>,
    result_type: &PhpType,
) -> Option<LoweredValue> {
    let class = static_receiver_class_name(ctx, receiver)?;
    let is_static = ctx.classes.get(class.trim_start_matches('\\'))
        .is_some_and(|info| info.static_methods.contains_key(&php_symbol_key(method)));
    if !is_static {
        return None;
    }
    let (dispatch, call) = match (object_receiver, receiver) {
        (Some(receiver), _) =>
            (GuardDispatch::Receiver { receiver, class, is_static }, ArmCall::ObjectStatic),
        (None, StaticReceiver::Static) =>
            (GuardDispatch::LateStatic { class, is_static }, ArmCall::LateStatic),
        _ => return None,
    };
    let arms = whole_call_arms(ctx, signature?, &dispatch, method, args, result_type)?;
    let object = object_receiver.map(|object| lowered_value_from_id(ctx, object));
    Some(lower_branches(
        ctx, object, call, Some(receiver), method, args, expr, arms, result_type.clone(),
    ))
}

/// Returns the dispatch arms when some selected default needs its own method's signature: its
/// parameter is by reference, or an override declares a parameter with another type.
///
/// `$r =& $o->m()` binds one payload representation, so an override returning a reference to
/// another one keeps the ordinary call.
fn whole_call_arms(
    ctx: &LoweringContext<'_, '_>, signature: &FunctionSig, dispatch: &GuardDispatch,
    method: &str, args: &[Expr], result_type: &PhpType,
) -> Option<Vec<Arm>> {
    let (omitted, arms) = call_dispatch_arms(ctx, signature, dispatch, method, args)?;
    let needs_own_signature = arms.iter().any(|arm| {
        let references = omitted.iter().any(|&index| {
            signature.ref_params.get(index).copied().unwrap_or(false)
                && arm.signature.defaults.get(index) != signature.defaults.get(index)
        });
        references || arm.signature.params.iter().zip(&signature.params)
            .any(|((_, selected), (_, declared))| selected != declared)
    });
    let binds_every_reference = !is_reference_assignment(ctx) || arms.iter().all(|arm|
        !arm.signature.by_ref_return
            || arm.signature.return_type.reference_payload_compatible(result_type));
    (needs_own_signature && binds_every_reference).then_some(arms)
}

/// Returns whether the call being lowered is the source of `$r =& call()`.
fn is_reference_assignment(ctx: &LoweringContext<'_, '_>) -> bool {
    ctx.reference_call_context.as_ref()
        .is_some_and(|context| context.depth == ctx.expression_depth)
}

/// Emits one class test and call per arm, then the call through the static type, and joins them.
///
/// An instance call's receiver is released here, after the branches join. Its destructor can
/// throw, so the result slot stays a published cleanup owner until then.
#[allow(clippy::too_many_arguments)]
fn lower_branches(
    ctx: &mut LoweringContext<'_, '_>, object: Option<LoweredValue>, call: ArmCall,
    static_receiver: Option<&StaticReceiver>, method: &str, args: &[Expr], expr: &Expr,
    arms: Vec<Arm>, result_type: PhpType,
) -> LoweredValue {
    let span = expr.span;
    // `$r =& $o->m()`: each arm hands its own reference cell to the assignment's staging.
    let reference_assignment = is_reference_assignment(ctx);
    let result = (!reference_assignment && result_type != PhpType::Void)
        .then(|| ctx.declare_owned_hidden_temp(result_type.clone()));
    let (object, receiver_owner, result_owner) = match (object, call) {
        (Some(object), ArmCall::Instance(_)) => {
            let result_owner = result.as_ref()
                .filter(|_| Ownership::php_type_needs_lifetime_tracking(&result_type)
                    && !matches!(result_type.codegen_repr(), PhpType::Buffer(_)))
                .map(|result| ctx.local_slots[result]);
            if let Some(slot) = result_owner {
                // An arm that throws before storing leaves the slot empty for the unwinder.
                ctx.emit_void(Op::ZeroLocalSlot, Vec::new(), Some(Immediate::LocalSlot(slot)),
                    Op::ZeroLocalSlot.default_effects(), Some(span));
                register_owned_call_operand(ctx, slot, span);
            }
            let (object, receiver_owner) = root_owned_call_operand(ctx, object, span);
            (Some(object), receiver_owner, result_owner)
        }
        _ => (object, None, None),
    };
    let called_class_id = object.is_none().then(|| ctx.emit_value(
        Op::LoadCalledClassId, Vec::new(), None, PhpType::Int,
        Op::LoadCalledClassId.default_effects(), Some(span),
    ));
    let split_initialized = ctx.initialized_slots_snapshot();
    let merge = ctx.builder.create_named_block("dispatch_default.merge", Vec::new());
    let mut join = crate::ir_lower::stmt::ExprBranchJoin::at_split(ctx);
    let mut reachable_initialized = Vec::new();
    for arm in arms.into_iter().map(Some).chain([None]) {
        let next = arm.as_ref().map(|arm| {
            let selected = ctx.builder.create_named_block("dispatch_default.selected", Vec::new());
            let next = ctx.builder.create_named_block("dispatch_default.next", Vec::new());
            let matches = arm.emit_test(ctx, object.map(|object| object.value), called_class_id, span);
            ctx.builder.terminate(Terminator::CondBr {
                cond: matches.value, then_target: selected, then_args: Vec::new(),
                else_target: next, else_args: Vec::new(),
            });
            ctx.builder.position_at_end(selected);
            next
        });
        ctx.restore_initialized_slots(split_initialized.clone());
        join.enter_arm(ctx);
        // The checker bound the arguments against the static type's method only.
        let rejected = arm.as_ref().is_some_and(|arm|
            super::selected_method_arguments::reject_invalid_at_call_site(
                ctx, &arm.class, method, &arm.signature, args, span,
            ));
        if !rejected {
            if reference_assignment {
                ctx.reference_call_context.as_mut().unwrap().adopted = false;
            }
            let class = arm.as_ref().map(|arm| arm.class.as_str());
            let value = lower_arm_call(ctx, object, call, static_receiver, class, method, args, expr);
            if !ctx.builder.insertion_block_is_terminated() {
                super::enum_interface_calls::complete_reference_branch(
                    ctx, value, reference_assignment, &result_type, span,
                );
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
    let initialized = reachable_initialized.into_iter()
        .reduce(|mut all, arm| { all.retain(|slot| arm.contains(slot)); all })
        .unwrap_or(split_initialized);
    ctx.restore_initialized_slots(initialized);
    if reference_assignment {
        ctx.reference_call_context.as_mut().unwrap().adopted = true;
    }
    if let Some(owner) = receiver_owner {
        retire_owned_call_operand(ctx, owner, span);
    }
    if let Some(slot) = result_owner {
        unregister_owned_call_operand(ctx, slot, span);
    }
    match result {
        Some(result) => take_owned_temp(ctx, &result, span),
        None => lower_null(ctx, expr),
    }
}

/// Lowers one arm's call through `class`, or through the original receiver without one.
#[allow(clippy::too_many_arguments)]
fn lower_arm_call(
    ctx: &mut LoweringContext<'_, '_>, object: Option<LoweredValue>, call: ArmCall,
    static_receiver: Option<&StaticReceiver>, class: Option<&str>, method: &str,
    args: &[Expr], expr: &Expr,
) -> LoweredValue {
    let selected = class.map(static_receiver_for_class_name);
    match call {
        ArmCall::Instance(op) => {
            let object = object.expect("an instance call has a receiver");
            let object_type = match class {
                Some(class) => PhpType::Object(class.to_string()),
                None => ctx.builder.value_php_type(object.value),
            };
            let receiver = ctx.emit_value(Op::Borrow, vec![object.value], None, object_type,
                Op::Borrow.default_effects(), Some(expr.span));
            ctx.dispatch_defaults_resolved = true;
            super::nullable_method_calls::lower_method_call_with_receiver_direct(
                ctx, receiver, method, args, op, expr,
            )
        }
        ArmCall::ObjectStatic | ArmCall::LateStatic => {
            let binding = match (call, class) {
                (ArmCall::LateStatic, Some(_)) => StaticCallBinding::Forwarded,
                _ => StaticCallBinding::Lexical,
            };
            let receiver = selected.as_ref().or(static_receiver)
                .expect("a static call has a receiver");
            ctx.dispatch_defaults_resolved = true;
            lower_static_method_call_bound(
                ctx, receiver, method, args, expr, object.map(|object| object.value), binding,
            )
        }
    }
}
