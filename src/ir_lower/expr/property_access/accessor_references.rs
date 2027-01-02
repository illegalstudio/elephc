//! Purpose:
//! Lowers `$local = &$object->property` for a property an accessor answers: a get hook, or
//! `__get()` for a name the class does not declare.
//!
//! Called from:
//! - `super::lower_ref_assign_property()`, before the property's own reference cell is looked up.
//!
//! Key details:
//! - An accessor that returns by reference hands over its cell. `__get()` returning a value leaves
//!   the local with an independent copy, and PHP says so; a get hook that does is an `Error`.
//! - While `__get()` runs for an object and a name, the same access reaches the property itself.
//! - An object of unknown class picks its accessor by its run-time class name.

use super::*;
use crate::codegen_support::runtime::MagicGuardKind;
use crate::ir::{PhpTypePredicate, RuntimeCallTarget, RuntimeFnId};
use crate::names::property_hook_get_method;

/// The error for a typed cell reached through an object of unknown class.
const TYPED_CELL_ERROR: &str = "Cannot return a reference to a property whose stored representation \
    differs from the declared by-reference result type";

/// The method PHP calls for a property of one class.
struct Accessor {
    class: String,
    method: String,
    magic: bool,
    by_reference: bool,
    /// The cell stores the accessor's result unboxed, as one of a typed property does.
    raw_cell: bool,
}

/// The reference assignment being lowered.
struct Place<'a> {
    target: &'a str,
    property: &'a str,
    source: &'a Expr,
    span: Span,
    stable_object: Option<&'a Expr>,
}

/// Returns the accessor that answers `property` of a `class` object in the current scope.
fn accessor(ctx: &LoweringContext<'_, '_>, class: &str, property: &str) -> Option<Accessor> {
    let info = ctx.classes.get(class)?;
    let getter = property_hook_get_method(property);
    let (method, magic) = if info.property_hooks.get(property).is_some_and(|hooks| hooks.requires_get()) {
        (getter, false)
    } else if scoped_property_index(ctx, class, property).is_none() && !info.is_internal {
        ("__get".to_string(), true)
    } else {
        return None;
    };
    let signature = info.methods.get(&php_symbol_key(&method))?;
    Some(Accessor {
        class: class.to_string(),
        by_reference: signature.by_ref_return,
        raw_cell: signature.by_ref_return
            && signature.return_type.codegen_repr() != PhpType::Mixed,
        method,
        magic,
    })
}

/// Binds `target` through the accessor of `property` and returns true, or returns false when no
/// class the receiver can have answers the name with one.
pub(super) fn lower(
    ctx: &mut LoweringContext<'_, '_>,
    target: &str,
    object: LoweredValue,
    property: &str,
    source: &Expr,
    span: Span,
    stable_object: Option<&Expr>,
) -> bool {
    if property.starts_with("__elephc_") || ctx.in_own_property_accessor(property) {
        return false;
    }
    let place = Place { target, property, source, span, stable_object };
    let ty = ctx.builder.value_php_type(object.value);
    if let Some((class, _)) = singular_object_class(&ty) {
        let class = class.trim_start_matches('\\').to_string();
        let Some(accessor) = accessor(ctx, &class, property) else {
            return false;
        };
        bind(ctx, object, &accessor, &place);
        return true;
    }
    let mut classes: Vec<String> = ctx
        .classes
        .iter()
        .filter(|(_, info)| !info.is_abstract)
        .map(|(name, _)| name.clone())
        .collect();
    classes.sort();
    let accessors: Vec<Accessor> =
        classes.iter().filter_map(|class| accessor(ctx, class, property)).collect();
    if accessors.is_empty() {
        return false;
    }
    lower_by_runtime_class(ctx, object, &accessors, &place);
    true
}

/// Compares the class of `object` with each class that has an accessor, and binds the property's
/// own cell when none matches.
fn lower_by_runtime_class(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    accessors: &[Accessor],
    place: &Place<'_>,
) {
    let span = place.span;
    let (object, owner) = root_owned_call_operand(ctx, object, span);
    let initial = ctx.initialized_slots_snapshot();
    let select = ctx.builder.create_named_block("property.reference.select", Vec::new());
    let ordinary = ctx.builder.create_named_block("property.reference.ordinary", Vec::new());
    let done = ctx.builder.create_named_block("property.reference.done", Vec::new());
    let is_object = ctx.emit_value(
        Op::TypePredicate,
        vec![object.value],
        Some(Immediate::TypePredicate(PhpTypePredicate::Object)),
        PhpType::Bool,
        Op::TypePredicate.default_effects(),
        Some(span),
    );
    branch_if(ctx, is_object, select, ordinary);
    ctx.builder.position_at_end(select);
    let get_class = RuntimeFnId::GetClass;
    let name = ctx.emit_value(
        Op::RuntimeCall,
        vec![object.value],
        Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(get_class))),
        PhpType::Str,
        get_class.effects(),
        Some(span),
    );
    let class_name = ctx.declare_hidden_temp(PhpType::Str);
    store_value_into_temp(ctx, &class_name, PhpType::Str, name, span);
    // Every arm binds the target, and must first retire what the target held before the split.
    let references = ctx.reference_bindings_snapshot();
    let types = ctx.local_types_snapshot();
    let mut reached = Vec::new();
    for accessor in accessors {
        let matched = ctx.builder.create_named_block("property.reference.accessor", Vec::new());
        let next = ctx.builder.create_named_block("property.reference.next", Vec::new());
        let name = ctx.load_local(&class_name, Some(span));
        ctx.builder.set_value_ownership(name.value, Ownership::Borrowed);
        let data = ctx.intern_runtime_class_name(&accessor.class);
        let expected = ctx.emit_value(
            Op::ConstStr,
            Vec::new(),
            Some(Immediate::Data(data)),
            PhpType::Str,
            Op::ConstStr.default_effects(),
            Some(span),
        );
        let same = ctx.emit_value(
            Op::StrictEq,
            vec![name.value, expected.value],
            None,
            PhpType::Bool,
            Op::StrictEq.default_effects(),
            Some(span),
        );
        branch_if(ctx, same, matched, next);
        ctx.builder.position_at_end(matched);
        if accessor.raw_cell {
            // The alias is `mixed` for every class the receiver can have, so it cannot share a
            // cell that holds a typed payload. Direct typed properties raise the same error.
            crate::ir_lower::stmt::lower_throw_access_error_expr(ctx, TYPED_CELL_ERROR, span);
        } else {
            let ty = PhpType::Object(accessor.class.clone());
            let effects = Op::mixed_unbox_effects(&ty);
            let receiver = ctx
                .emit_owned_value(Op::MixedUnbox, vec![object.value], None, ty, effects, Some(span));
            bind(ctx, receiver, accessor, place);
        }
        if branch_to_reached(ctx, done) {
            reached.push(ctx.initialized_slots_snapshot());
        }
        ctx.builder.position_at_end(next);
        ctx.restore_initialized_slots(initial.clone());
        ctx.restore_reference_bindings(references.clone());
        ctx.restore_local_types(types.clone());
    }
    branch_to(ctx, ordinary);
    ctx.builder.position_at_end(ordinary);
    ctx.restore_initialized_slots(initial);
    let receiver = borrow_rooted_receiver(ctx, object, owner.is_some(), span);
    bind_property_reference_cell(
        ctx, place.target, receiver, place.property, place.source, span, place.stable_object, None,
    );
    branch_to(ctx, done);
    let bound = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(done);
    let merged = reached
        .iter()
        .fold(bound, |all, slots| all.intersection(slots).copied().collect());
    ctx.restore_initialized_slots(merged);
    if let Some(owner) = owner {
        retire_owned_call_operand(ctx, owner, span);
    }
}

/// Ends the current block with a conditional branch.
fn branch_if(
    ctx: &mut LoweringContext<'_, '_>,
    condition: LoweredValue,
    yes: crate::ir::BlockId,
    no: crate::ir::BlockId,
) {
    ctx.builder.terminate(Terminator::CondBr {
        cond: condition.value,
        then_target: yes,
        then_args: Vec::new(),
        else_target: no,
        else_args: Vec::new(),
    });
}

/// Branches to `target` unless the current block already threw, and reports whether it did.
fn branch_to_reached(ctx: &mut LoweringContext<'_, '_>, target: crate::ir::BlockId) -> bool {
    if ctx.builder.insertion_block_is_terminated() {
        return false;
    }
    branch_to(ctx, target);
    true
}

/// Binds the target for a receiver of the accessor's class.
fn bind(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    accessor: &Accessor,
    place: &Place<'_>,
) {
    let span = place.span;
    let ty = ctx.builder.value_php_type(object.value);
    let receiver = ctx.declare_synthetic_php_local(ty.clone());
    store_value_into_temp(ctx, &receiver, ty, object, span);
    let variable = Expr::new(ExprKind::Variable(receiver.clone()), span);
    let args = if accessor.magic {
        vec![Expr::new(ExprKind::StringLiteral(place.property.to_string()), span)]
    } else {
        Vec::new()
    };
    let call = Expr::new(
        ExprKind::MethodCall {
            object: Box::new(variable.clone()),
            method: accessor.method.clone(),
            args,
        },
        span,
    );
    if !accessor.magic {
        if accessor.by_reference {
            lower_ref_assign_call(ctx, place.target, &call, span);
        } else {
            let message = format!(
                "Indirect modification of {}::${} is not allowed",
                accessor.class, place.property
            );
            crate::ir_lower::stmt::lower_throw_access_error_expr(ctx, &message, span);
            return;
        }
    } else {
        let guarded = lower_expr(ctx, &variable);
        super::super::magic_guards::lower_guarded_magic_call_or(
            ctx,
            guarded,
            place.property,
            MagicGuardKind::Get,
            place.source,
            |ctx| {
                if accessor.by_reference {
                    lower_ref_assign_call(ctx, place.target, &call, span);
                } else {
                    let value = lower_expr(ctx, &call);
                    report_lost_modification(ctx, value, accessor, place);
                    bind_independent_property_reference(ctx, place.target, value, span);
                }
            },
            |ctx| {
                let object = lower_expr(ctx, &variable);
                bind_property_reference_cell(
                    ctx, place.target, object, place.property, place.source, span, Some(&variable), None,
                );
            },
        );
    }
    let slot = ctx.local_slots[&receiver];
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
}

/// Reports that a change made through the reference does not reach the object, unless `__get()`
/// returned an object, which the reference then shares.
fn report_lost_modification(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    accessor: &Accessor,
    place: &Place<'_>,
) {
    let span = place.span;
    let is_object = ctx.emit_value(
        Op::TypePredicate,
        vec![value.value],
        Some(Immediate::TypePredicate(PhpTypePredicate::Object)),
        PhpType::Bool,
        Op::TypePredicate.default_effects(),
        Some(span),
    );
    let copied = ctx.builder.create_named_block("property.reference.copied", Vec::new());
    let done = ctx.builder.create_named_block("property.reference.reported", Vec::new());
    branch_if(ctx, is_object, done, copied);
    ctx.builder.position_at_end(copied);
    let notice = format!(
        "Notice: Indirect modification of overloaded property {}::${} has no effect\n",
        accessor.class, place.property,
    );
    let notice = lower_expr(ctx, &Expr::new(ExprKind::StringLiteral(notice), span));
    ctx.emit_void(
        Op::RuntimeCall,
        vec![notice.value],
        Some(Immediate::RuntimeCall(RuntimeCallTarget::WriteDiagnostic)),
        crate::ir::Effects::all(),
        Some(span),
    );
    branch_to(ctx, done);
    ctx.builder.position_at_end(done);
}
