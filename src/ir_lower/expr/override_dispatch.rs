//! Purpose:
//! Binds the arguments of a virtual call against the method PHP selects at run time when an
//! override names, orders or defaults its parameters differently from the static method.
//!
//! Called from:
//! - Instance method lowering, `$o->m()` and `$o?->m()`, on a class or interface receiver.
//! - `static_method_calls::lower_static_method_call_bound()`, for `static::m()` and `$o::m()`.
//!
//! Key details:
//! - A vtable slot only carries values in the order the caller bound them, so an override that
//!   binds the call differently gets its own arm, lowered against its own signature. Every
//!   other override, and every call no override binds differently, keeps the ordinary call.
//! - Instance arms are found by `instanceof` tests, deepest class first; `static::` compares
//!   the called class id. A class declared by `eval()` runs the arm of its nearest native
//!   ancestor on the instance path and the ordinary call on the `static::` path.
//! - Arguments that contain calls are evaluated once, before the dispatch, into published
//!   temporaries, so nested calls do not multiply the emitted arms.
//! - An override that rejects the arguments throws PHP's error in its own arm. A by-value
//!   argument that an override takes by reference is refused at compile time, because the
//!   caller's variable was analyzed as unchanged.

use std::collections::HashMap;

use super::*;
use super::override_binding::{DifferingBinding, OverrideBinding};
use super::private_late_static_calls::finish_private_late_static_arm;

/// One override whose arguments must be bound against its own signature.
struct Arm {
    class: String,
    signature: FunctionSig,
    binding: DifferingBinding,
}

/// The arms of one call and, per class whose selection must be tested, the arm it runs
/// (`None` for the ordinary call).
struct Selection {
    arms: Vec<Arm>,
    tests: Vec<(String, u64, Option<usize>)>,
}

/// Which method table a call dispatches through.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Table {
    Instance,
    Static,
}

/// Lowers an instance call whose overrides bind its arguments differently; `None` keeps the
/// ordinary virtual call. `unrecorded` is the caller's `scalar_guards_unrecorded` request.
pub(super) fn lower_instance(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, method: &str,
    args: &[Expr], op: Op, expr: &Expr, unrecorded: bool,
) -> Option<LoweredValue> {
    if !matches!(op, Op::MethodCall | Op::NullsafeMethodCall) { return None; }
    let object_type = ctx.builder.value_php_type(object.value);
    let base = singular_object_class(&object_type)?.0.trim_start_matches('\\').to_string();
    let signature = class_method_signature(ctx, &base, &php_symbol_key(method))?.clone();
    let selection = select(ctx, &base, &signature, method, args, expr.span, Table::Instance, false)?;
    let result_type = method_call_result_type(ctx, object.value, method, op, expr);
    let span = expr.span;
    let (object, owner) = root_method_receiver(ctx, object, span);
    let result = dispatch(
        ctx, selection, &signature, method, args, expr, result_type, unrecorded,
        |ctx, class, _| {
            let data = ctx.intern_class_name(class);
            ctx.emit_value(Op::InstanceOf, vec![object.value], Some(Immediate::Data(data)),
                PhpType::Bool, Op::InstanceOf.default_effects(), Some(span))
        },
        |ctx, class, args| {
            let ty = class.map_or_else(|| object_type.clone(), |class| PhpType::Object(class.to_string()));
            let boxed = !matches!(object_type.codegen_repr(), PhpType::Object(_));
            let receiver = if class.is_some() && boxed {
                ctx.emit_owned_value(Op::MixedUnbox, vec![object.value], None, ty.clone(),
                    Op::mixed_unbox_effects(&ty), Some(span))
            } else {
                let receiver = ctx.emit_value(Op::Borrow, vec![object.value], None, ty,
                    Op::Borrow.default_effects(), Some(span));
                ctx.builder.set_value_ownership(receiver.value, Ownership::Borrowed);
                receiver
            };
            let op = if class.is_some() { Op::MethodCall } else { op };
            lower_method_call_with_receiver_direct(ctx, receiver, method, args, op, expr)
        },
        owner,
    );
    Some(result)
}

/// Lowers `static::m()` or `$o::m()` whose overrides bind its arguments differently; `None`
/// keeps the ordinary static-vtable call.
pub(super) fn lower_static(
    ctx: &mut LoweringContext<'_, '_>, receiver: &StaticReceiver, method: &str,
    args: &[Expr], expr: &Expr, object_receiver: Option<crate::ir::ValueId>,
) -> Option<LoweredValue> {
    if object_receiver.is_none() && !matches!(receiver, StaticReceiver::Static) { return None; }
    let base = static_receiver_class_name(ctx, receiver)?;
    let signature = static_method_implementation_signature(ctx, receiver, method)?.clone();
    let exact = object_receiver.is_none();
    let selection = select(ctx, &base, &signature, method, args, expr.span, Table::Static, exact)?;
    let result_type = lexical_static_method_call_expr_type_for_ir(ctx, receiver, method)?;
    let unrecorded = std::mem::take(&mut ctx.scalar_guards_unrecorded);
    let span = expr.span;
    let called_class = object_receiver.is_none().then(|| ctx.emit_value(
        Op::LoadCalledClassId, Vec::new(), None, PhpType::Int,
        Op::LoadCalledClassId.default_effects(), Some(span),
    ));
    Some(dispatch(
        ctx, selection, &signature, method, args, expr, result_type, unrecorded,
        |ctx, class, class_id| {
            if let Some(object) = object_receiver {
                let data = ctx.intern_class_name(class);
                return ctx.emit_value(Op::InstanceOf, vec![object], Some(Immediate::Data(data)),
                    PhpType::Bool, Op::InstanceOf.default_effects(), Some(span));
            }
            let expected = ctx.emit_value(Op::ConstI64, Vec::new(),
                Some(Immediate::I64(class_id as i64)), PhpType::Int,
                Op::ConstI64.default_effects(), Some(span));
            let called = called_class.expect("static:: loads its called class").value;
            ctx.emit_value(Op::ICmp, vec![called, expected.value],
                Some(Immediate::CmpPredicate(CmpPredicate::Eq)), PhpType::Bool,
                Op::ICmp.default_effects(), Some(span))
        },
        |ctx, class, args| {
            let target = class.map(static_receiver_for_class_name);
            let binding = if class.is_some() && object_receiver.is_none() {
                StaticCallBinding::Forwarded
            } else { StaticCallBinding::Virtual };
            lower_static_method_call_bound(
                ctx, target.as_ref().unwrap_or(receiver), method, args, expr, object_receiver, binding,
            )
        },
        None,
    ))
}

/// Finds the overrides below `base` that bind `args` differently from `signature`.
///
/// `instanceof` tests run deepest class first, so a class is tested only when it selects another
/// arm than its nearest tested ancestor. `exact` tests compare class ids (`static::`) instead.
#[allow(clippy::too_many_arguments)]
fn select(
    ctx: &LoweringContext<'_, '_>, base: &str, signature: &FunctionSig, method: &str,
    args: &[Expr], span: Span, table: Table, exact: bool,
) -> Option<Selection> {
    let key = php_symbol_key(method);
    // Without a supplied name, unpack or omission every override binds by position alike.
    let positional = !args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)));
    if positional && args.len() >= crate::types::call_args::regular_param_count(signature) {
        return None;
    }
    let base_info = ctx.classes.get(base);
    if let Some(info) = base_info {
        let (visibilities, finals) = match table {
            Table::Instance => (&info.method_visibilities, &info.final_methods),
            Table::Static => (&info.static_method_visibilities, &info.final_static_methods),
        };
        if info.is_final || finals.contains(&key)
            || visibilities.get(&key) == Some(&Visibility::Private)
        { return None; }
    }
    let mut family = ctx.classes.iter()
        .filter(|(name, _)| name.as_str() != base && !ctx.enums.contains_key(name.as_str())
            && super::method_calls::descends_from(ctx, name, base))
        .map(|(name, info)| (class_depth(ctx, name), info.class_id, name.as_str()))
        .collect::<Vec<_>>();
    family.sort_by_key(|(depth, class_id, _)| (*depth, *class_id));
    let base_impl = base_info.and_then(|_| implementation(ctx, base, &key, table));
    let mut arms: Vec<Arm> = Vec::new();
    let mut by_implementation: HashMap<String, Option<usize>> = HashMap::new();
    let mut selected: HashMap<&str, Option<usize>> = HashMap::new();
    let mut tests = Vec::new();
    // Shallowest first, so every ancestor's selection is known before its subclasses'.
    for (_, class_id, class) in family {
        let info = &ctx.classes[class];
        let inherited = info.parent.as_deref()
            .and_then(|parent| selected.get(parent.trim_start_matches('\\')).copied())
            .flatten();
        let arm = match implementation(ctx, class, &key, table) {
            // An abstract declaration never runs.
            None => inherited,
            Some(implementation) if Some(&implementation) == base_impl.as_ref() => None,
            Some(implementation) => match by_implementation.get(&implementation) {
                Some(arm) => *arm,
                None => {
                    let candidate = match table {
                        Table::Instance => class_method_signature(ctx, class, &key),
                        Table::Static => static_method_implementation_signature(
                            ctx, &static_receiver_for_class_name(class), method),
                    }?;
                    let arm = match super::override_binding::compare(ctx, signature, candidate, args, span)? {
                        OverrideBinding::Same => None,
                        OverrideBinding::Differs(binding) => {
                            arms.push(Arm {
                                class: implementation.clone(), signature: candidate.clone(), binding,
                            });
                            Some(arms.len() - 1)
                        }
                    };
                    by_implementation.insert(implementation, arm);
                    arm
                }
            },
        };
        selected.insert(class, arm);
        tests.push((class.to_string(), class_id, arm, inherited));
    }
    if arms.is_empty() { return None; }
    let mut needed = tests.into_iter()
        .filter(|(_, _, arm, inherited)| if exact { arm.is_some() } else { arm != inherited })
        .map(|(class, class_id, arm, _)| (class, class_id, arm))
        .collect::<Vec<_>>();
    needed.reverse();
    Some(Selection { arms, tests: needed })
}

/// Returns the class whose body `class` runs for method `key`, or `None` when it is abstract or
/// absent from the table.
fn implementation(
    ctx: &LoweringContext<'_, '_>, class: &str, key: &str, table: Table,
) -> Option<String> {
    let info = ctx.classes.get(class)?;
    let (methods, implementations, abstracts) = match table {
        Table::Instance => (&info.methods, &info.method_impl_classes, &info.abstract_methods),
        Table::Static => (&info.static_methods, &info.static_method_impl_classes, &info.abstract_static_methods),
    };
    if !methods.contains_key(key) || abstracts.contains(key) { return None; }
    Some(implementations.get(key).filter(|owner| ctx.classes.contains_key(owner.as_str()))
        .cloned().unwrap_or_else(|| class.to_string()))
}

/// Counts the ancestors of `class`, stopping at a malformed cycle.
fn class_depth(ctx: &LoweringContext<'_, '_>, class: &str) -> usize {
    let mut depth = 0;
    let mut current = ctx.classes.get(class).and_then(|info| info.parent.as_deref());
    while let Some(parent) = current {
        depth += 1;
        if depth > ctx.classes.len() { break; }
        current = ctx.classes.get(parent.trim_start_matches('\\')).and_then(|info| info.parent.as_deref());
    }
    depth
}

/// Emits the class tests, the ordinary call and one arm per differing override, and joins their
/// results. `test` compares the runtime class; `call` lowers the ordinary call (`None`) or one
/// override's.
#[allow(clippy::too_many_arguments)]
fn dispatch(
    ctx: &mut LoweringContext<'_, '_>, selection: Selection, signature: &FunctionSig, method: &str,
    args: &[Expr], expr: &Expr, result_type: PhpType, unrecorded: bool,
    test: impl Fn(&mut LoweringContext<'_, '_>, &str, u64) -> LoweredValue,
    call: impl Fn(&mut LoweringContext<'_, '_>, Option<&str>, &[Expr]) -> LoweredValue,
    receiver_owner: Option<LocalSlotId>,
) -> LoweredValue {
    let span = expr.span;
    let reference_assignment = ctx.reference_call_context.as_ref()
        .is_some_and(|context| context.depth == ctx.expression_depth);
    refuse_unsupported(&selection.arms, method, args, &result_type, signature, reference_assignment, span);
    let has_result = !reference_assignment && !matches!(result_type, PhpType::Void | PhpType::Never);
    let tracked = has_result && Ownership::php_type_needs_lifetime_tracking(&result_type)
        && !matches!(result_type.codegen_repr(), PhpType::Buffer(_));
    let result = has_result.then(|| ctx.declare_owned_hidden_temp(result_type.clone()));
    let result_owner = result.as_ref().filter(|_| tracked).map(|name| ctx.local_slots[name]);
    // Published first, so a destructor that throws while the arguments retire releases it.
    if let Some(slot) = result_owner {
        ctx.emit_void(Op::ZeroLocalSlot, Vec::new(), Some(Immediate::LocalSlot(slot)),
            Op::ZeroLocalSlot.default_effects(), Some(span));
        register_owned_call_operand(ctx, slot, span);
    }
    let (args, staged) = stage_arguments(ctx, &selection.arms, args, signature, span);
    let merge = ctx.builder.create_named_block("override.merge", Vec::new());
    let ordinary = ctx.builder.create_named_block("override.ordinary", Vec::new());
    let blocks = selection.arms.iter()
        .map(|_| ctx.builder.create_named_block("override.arm", Vec::new()))
        .collect::<Vec<_>>();
    for (class, class_id, arm) in &selection.tests {
        let matches = test(ctx, class, *class_id);
        let next = ctx.builder.create_named_block("override.next", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: matches.value, then_target: arm.map_or(ordinary, |arm| blocks[arm]),
            then_args: Vec::new(), else_target: next, else_args: Vec::new(),
        });
        ctx.builder.position_at_end(next);
    }
    branch_to(ctx, ordinary);
    let split_initialized = ctx.initialized_slots_snapshot();
    let mut reachable_initialized = Vec::new();
    let mut lower_arm = |ctx: &mut LoweringContext<'_, '_>, class: Option<&str>, guarded: bool| {
        if reference_assignment {
            ctx.reference_call_context.as_mut().expect("reference assignment context").adopted = false;
        }
        ctx.scalar_guards_unrecorded = unrecorded;
        ctx.guard_selected_arguments = guarded;
        let value = call(ctx, class, &args);
        ctx.scalar_guards_unrecorded = false;
        ctx.guard_selected_arguments = false;
        let arm_type = ctx.builder.value_php_type(value.value);
        finish_private_late_static_arm(
            ctx, result.as_deref(), &result_type, value, merge, &mut reachable_initialized,
            reference_assignment, &arm_type, span,
        );
    };
    ctx.builder.position_at_end(ordinary);
    lower_arm(ctx, None, false);
    for (arm, block) in selection.arms.iter().zip(blocks) {
        ctx.builder.position_at_end(block);
        ctx.restore_initialized_slots(split_initialized.clone());
        if super::selected_method_arguments::reject_invalid_at_call_site(
            ctx, &arm.class, method, &arm.signature, &args, span,
        ) { continue; }
        lower_arm(ctx, Some(&arm.class), arm.binding.guarded);
    }
    ctx.builder.position_at_end(merge);
    let mut merged = reachable_initialized.into_iter();
    let mut initialized = merged.next().unwrap_or(split_initialized);
    for arm in merged { initialized.retain(|slot| arm.contains(slot)); }
    ctx.restore_initialized_slots(initialized);
    if reference_assignment {
        // Every arm that reaches the merge adopted a cell into the assignment's staging.
        ctx.reference_call_context.as_mut().expect("reference assignment context").adopted = true;
    }
    for slot in staged.into_iter().rev() { retire_owned_call_operand(ctx, slot, span); }
    if let Some(owner) = receiver_owner { retire_owned_call_operand(ctx, owner, span); }
    if let Some(slot) = result_owner { unregister_owned_call_operand(ctx, slot, span); }
    match result {
        Some(name) => take_owned_temp(ctx, &name, span),
        None => lower_null(ctx, expr),
    }
}

/// Reports the shapes no arm can lower soundly.
fn refuse_unsupported(
    arms: &[Arm], method: &str, args: &[Expr], result_type: &PhpType, signature: &FunctionSig,
    reference_assignment: bool, span: Span,
) {
    for arm in arms {
        if let Some(argument) = arm.binding.added_references.first() {
            let argument = match args.get(*argument).map(|arg| &arg.kind) {
                Some(ExprKind::NamedArg { name, .. }) => format!("${name}"),
                _ => format!("#{}", argument + 1),
            };
            crate::ir_lower::diagnostics::refuse(span, &format!(
                "Unsupported virtual call: {}::{method}() takes argument {argument} by reference, \
                 but the method this call was checked against takes it by value", arm.class,
            ));
        }
        if reference_assignment && [signature, &arm.signature].iter().any(|signature|
            signature.by_ref_return && !signature.return_type.reference_payload_compatible(result_type))
        {
            crate::ir_lower::diagnostics::refuse(span, &format!(
                "Unsupported reference assignment: {}::{method}() returns a different reference \
                 payload than the method this call was checked against", arm.class,
            ));
        }
    }
}

/// Evaluates every argument up to the last one that contains a call into a published temporary,
/// and returns the arguments every arm then binds with the slots to retire after the merge.
///
/// Arguments after it, and constants, stay in place: reading them in an arm costs nothing and
/// keeps literal typing. A place passed by reference also stays, so it is not staged past.
fn stage_arguments(
    ctx: &mut LoweringContext<'_, '_>, arms: &[Arm], args: &[Expr], signature: &FunctionSig, span: Span,
) -> (Vec<Expr>, Vec<LocalSlotId>) {
    /// Returns the expression a named argument or an unpack supplies.
    fn payload(arg: &Expr) -> &Expr {
        match &arg.kind {
            ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => value,
            _ => arg,
        }
    }
    let mut args = args.to_vec();
    let literal_spread = |arg: &Expr| matches!(&arg.kind, ExprKind::Spread(inner) if matches!(inner.kind,
        ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_) | ExprKind::ArrayLiteralMixed(_)));
    let Some(last) = args.iter().rposition(|arg| contains_call(payload(arg))) else {
        return (args, Vec::new());
    };
    // A literal unpack binds statically only while it is still a literal.
    if args.iter().any(literal_spread) { return (args, Vec::new()); }
    let is_reference = |index: usize| arms.iter().any(|arm| arm.binding.references.contains(&index))
        || (arms.iter().map(|arm| &arm.signature).chain([signature])
            .any(|signature| signature.ref_params.contains(&true))
            && matches!(payload(&args[index]).kind, ExprKind::Variable(_)));
    let references = (0..args.len()).map(is_reference).collect::<Vec<_>>();
    if references.iter().zip(&args).any(|(reference, arg)|
        *reference && !matches!(payload(arg).kind, ExprKind::Variable(_)))
    { return (args, Vec::new()); }
    let mut slots = Vec::new();
    for (arg, reference) in args.iter_mut().take(last + 1).zip(references) {
        let source = match &mut arg.kind {
            ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => value.as_mut(),
            _ => arg,
        };
        if reference || is_immutable(source) { continue; }
        let value = lower_expr(ctx, source);
        let ty = ctx.builder.value_php_type(value.value);
        let name = ctx.declare_synthetic_php_local(ty.clone());
        store_value_into_temp(ctx, &name, ty, value, source.span);
        let slot = ctx.local_slots[&name];
        register_owned_call_operand(ctx, slot, span);
        slots.push(slot);
        // The span stays: the checker records its argument sites by it.
        source.kind = ExprKind::Variable(name);
    }
    (args, slots)
}

/// Whether evaluating `expr` neither runs code nor reads storage a later argument can change.
fn is_immutable(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::This | ExprKind::ConstRef(_)
        | ExprKind::ClassConstant { .. } => true,
        ExprKind::Negate(value) => is_immutable(value),
        ExprKind::ArrayLiteral(items) => items.iter().all(is_immutable),
        ExprKind::ArrayLiteralAssoc(pairs) =>
            pairs.iter().all(|(key, value)| is_immutable(key) && is_immutable(value)),
        _ => false,
    }
}

/// Whether lowering `expr` once per arm would repeat a call, a closure body or a branch.
fn contains_call(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_) | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::StaticPropertyAccess { .. } => false,
        ExprKind::PropertyAccess { object, .. } => contains_call(object),
        ExprKind::ArrayAccess { array, index } => contains_call(array) || contains_call(index),
        ExprKind::BinaryOp { left, right, .. } => contains_call(left) || contains_call(right),
        ExprKind::Not(value) | ExprKind::Negate(value) | ExprKind::BitNot(value)
        | ExprKind::Cast { expr: value, .. } => contains_call(value),
        ExprKind::ArrayLiteral(items) => items.iter().any(contains_call),
        ExprKind::ArrayLiteralAssoc(pairs) =>
            pairs.iter().any(|(key, value)| contains_call(key) || contains_call(value)),
        _ => !is_immutable(expr),
    }
}
