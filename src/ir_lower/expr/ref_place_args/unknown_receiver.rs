//! Purpose:
//! Binds `$object->property` to a by-reference parameter when the receiver's class is only
//! known at run time.
//!
//! Called from:
//! - `rewrite_property_ref_args` and `finish_ref_place_rewrite` in the parent module.
//!
//! Key details:
//! - A receiver whose class stores a boxed reference cell for the property binds that cell, so
//!   the callee writes the property itself.
//! - stdClass and dynamic properties have no cell: the argument gets a fresh one, and its value
//!   is written back after the call. A missing property is created, as PHP does.
//! - A value read through `__get` is never written back, as PHP only passes it a copy.
//! - Arguments that name one property of one object share a cell.

use crate::ir::{Immediate, Op, Terminator};
use crate::ir_lower::context::LoweringContext;
use crate::names::Name;
use crate::parser::ast::{BinOp, CastType, Expr, ExprKind, InstanceOfTarget};
use crate::span::Span;
use crate::types::PhpType;

use super::super::lower_expr;

/// Returns true for a property place whose receiver is a boxed value of no single known class.
pub(super) fn is_unknown_receiver_property(ctx: &LoweringContext<'_, '_>, place: &Expr) -> bool {
    let ExprKind::PropertyAccess { object, .. } = &place.kind else {
        return false;
    };
    let class = super::place_object_class_name(ctx, object);
    // A `stdClass` property is a hash entry that can turn into the shared cell itself.
    if class.as_deref().is_some_and(|class| class.eq_ignore_ascii_case("stdClass")) {
        return true;
    }
    super::static_place_type(ctx, place).is_none() && class.is_none_or(|class| class.is_empty())
}

/// Binds `temp` to the cell of an earlier argument in `earlier` when both name the property of
/// one object, and otherwise as `own` does.
pub(super) fn bind_shared(
    ctx: &mut LoweringContext<'_, '_>,
    temp: &str,
    place: &Expr,
    earlier: &[(Expr, String)],
    span: Span,
    own: impl FnOnce(&mut LoweringContext<'_, '_>),
) {
    let object = match &place.kind {
        ExprKind::PropertyAccess { object, .. } if !earlier.is_empty() => object,
        _ => return own(ctx),
    };
    let bound = ctx.builder.create_named_block("ref.shared.bound", Vec::new());
    for (receiver, source) in earlier {
        let test = binary(object.as_ref().clone(), BinOp::StrictEq, receiver.clone(), span);
        let condition = lower_expr(ctx, &test).value;
        let same = ctx.builder.create_named_block("ref.shared.same", Vec::new());
        let next = ctx.builder.create_named_block("ref.shared.other", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: condition,
            then_target: same,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(same);
        let source = Expr::new(ExprKind::Variable(source.clone()), span);
        crate::ir_lower::stmt::lower_ref_assign(ctx, temp, &source, span);
        super::super::merge_temps::branch_to(ctx, bound);
        ctx.builder.position_at_end(next);
    }
    own(ctx);
    super::super::merge_temps::branch_to(ctx, bound);
    ctx.builder.position_at_end(bound);
}

/// Gives the hidden argument local `temp` the property's own cell, or a fresh cell when the
/// receiver's runtime class stores none. `place` must have a stabilized receiver.
pub(super) fn bind_property_cell(
    ctx: &mut LoweringContext<'_, '_>,
    temp: &str,
    place: &Expr,
    magic_read: Option<&str>,
    span: Span,
) {
    let ExprKind::PropertyAccess { object, property } = &place.kind else {
        return;
    };
    reject_non_object_receiver(ctx, object, property, span);
    // A class whose `&__get` answers for this name binds what the accessor returns, unless the
    // object holds a property of that name. Each is called on a receiver of exactly that class,
    // so the call resolves to one method.
    let classes = by_ref_getter_classes(ctx, property);
    if classes.is_empty() {
        bind_own_cell(ctx, temp, object, property, span);
        return;
    }
    let bound = ctx.builder.create_named_block("ref.receiver.bound", Vec::new());
    for class in classes {
        let test = reads_through_getter(is_exactly(ctx, object, &class, span), magic_read, span);
        let condition = lower_expr(ctx, &test).value;
        let magic = ctx.builder.create_named_block("ref.receiver.getter", Vec::new());
        let next = ctx.builder.create_named_block("ref.receiver.other", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: condition,
            then_target: magic,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(magic);
        let receiver = typed_receiver(ctx, object, &class, span);
        bind_getter_reference(ctx, temp, &receiver, property, span);
        super::super::merge_temps::branch_to(ctx, bound);
        ctx.builder.position_at_end(next);
    }
    bind_own_cell(ctx, temp, object, property, span);
    super::super::merge_temps::branch_to(ctx, bound);
    ctx.builder.position_at_end(bound);
}

/// Returns the test for "the receiver's class is `class` itself, not one extending it".
fn is_exactly(ctx: &LoweringContext<'_, '_>, object: &Expr, class: &str, span: Span) -> Expr {
    let instance = receivers_of(object, vec![class.to_string()], span)
        .expect("one class always yields a test");
    let mut children = ctx
        .classes
        .iter()
        .filter(|(_, info)| info.parent.as_deref() == Some(class))
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    children.sort();
    match receivers_of(object, children, span) {
        Some(child) => binary(
            instance,
            BinOp::And,
            Expr::new(ExprKind::Not(Box::new(child)), span),
            span,
        ),
        None => instance,
    }
}

/// Returns a variable holding the receiver as an object of `class`.
fn typed_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    class: &str,
    span: Span,
) -> Expr {
    let receiver = lower_expr(ctx, object);
    let ty = PhpType::Object(class.to_string());
    let typed = ctx.emit_owned_value(
        Op::MixedUnbox,
        vec![receiver.value],
        None,
        ty.clone(),
        Op::mixed_unbox_effects(&ty),
        Some(span),
    );
    let name = ctx.declare_synthetic_php_local(ty.clone());
    ctx.store_local(&name, typed, ty, Some(span));
    Expr::new(ExprKind::Variable(name), span)
}

/// Narrows a receiver class test to objects that hold no property of the name, so `__get` runs.
fn reads_through_getter(class_test: Expr, magic_read: Option<&str>, span: Span) -> Expr {
    let Some(local) = magic_read else {
        return class_test;
    };
    let read = Expr::new(ExprKind::Variable(local.to_string()), span);
    binary(read, BinOp::And, class_test, span)
}

/// Binds `temp` to the cell the receiver's runtime class stores for `property`, or a fresh one.
fn bind_own_cell(
    ctx: &mut LoweringContext<'_, '_>,
    temp: &str,
    object: &Expr,
    property: &str,
    span: Span,
) {
    let receiver = lower_expr(ctx, object);
    let receiver = if matches!(ctx.builder.value_php_type(receiver.value).codegen_repr(), PhpType::Object(_)) {
        ctx.box_value_as_mixed(receiver, PhpType::Mixed, Some(span))
    } else { receiver };
    let data = ctx.intern_string(property);
    let cell = ctx.emit_value(
        Op::LoadPropRefCellOrNull,
        vec![receiver.value],
        Some(Immediate::Data(data)),
        PhpType::Mixed,
        Op::LoadPropRefCellOrNull.default_effects(),
        Some(span),
    );
    ctx.bind_owned_local_ref_cell_ptr(temp, cell, PhpType::Mixed, Some(span));
    crate::ir_lower::ownership::release_if_owned(ctx, receiver, Some(span));
}

/// Binds `temp` to the reference `$object->__get("property")` returns.
pub(super) fn bind_getter_reference(
    ctx: &mut LoweringContext<'_, '_>,
    temp: &str,
    object: &Expr,
    property: &str,
    span: Span,
) {
    let call = Expr::new(
        ExprKind::MethodCall {
            object: Box::new(object.clone()),
            method: "__get".to_string(),
            args: vec![Expr::new(ExprKind::StringLiteral(property.to_string()), span)],
        },
        span,
    );
    crate::ir_lower::stmt::lower_ref_assign(ctx, temp, &call, span);
}

/// Returns true when `class` reads `property` through a `__get` that returns a reference.
pub(super) fn uses_by_ref_getter(
    ctx: &LoweringContext<'_, '_>,
    class: &str,
    property: &str,
) -> bool {
    let returns_reference = ctx.classes.get(class).is_some_and(|info| {
        info.methods.get("__get").is_some_and(|sig| {
            sig.by_ref_return && sig.return_type.codegen_repr() == PhpType::Mixed
        })
    });
    returns_reference
        && !matches!(
            crate::types::resolve_property_name(
                ctx.classes, class, property, ctx.current_class.as_deref(),
            ),
            crate::types::PropertyNameResolution::Visible
                | crate::types::PropertyNameResolution::ScopePrivate { .. }
        )
}

/// Returns every class that reads `property` through a by-reference `__get`.
fn by_ref_getter_classes(ctx: &LoweringContext<'_, '_>, property: &str) -> Vec<String> {
    let mut classes = ctx
        .classes
        .keys()
        .filter(|class| uses_by_ref_getter(ctx, class, property))
        .cloned()
        .collect::<Vec<_>>();
    classes.sort();
    classes
}

/// Returns the test for "the receiver is one of `classes`", when there is any.
fn receivers_of(object: &Expr, classes: Vec<String>, span: Span) -> Option<Expr> {
    classes
        .into_iter()
        .map(|class| {
            Expr::new(
                ExprKind::InstanceOf {
                    value: Box::new(object.clone()),
                    target: InstanceOfTarget::Name(Name::unqualified(class)),
                },
                span,
            )
        })
        .reduce(|any, next| binary(any, BinOp::Or, next, span))
}

/// Throws PHP's `Attempt to modify property "p" on <type>` when the receiver holds no object,
/// which PHP reports as it binds the reference, before the callee runs.
fn reject_non_object_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    span: Span,
) {
    let node = |kind| Expr::new(kind, span);
    let call = |name: &str| {
        node(ExprKind::FunctionCall {
            name: Name::unqualified(name),
            args: vec![object.clone()],
        })
    };
    let text = |value: String| node(ExprKind::StringLiteral(value));
    // PHP names `null`, `true` and `false` by value and every other receiver by type.
    let is_value = |value| binary(object.clone(), BinOp::StrictEq, node(value), span);
    let named = [
        (is_value(ExprKind::Null), "null"),
        (is_value(ExprKind::BoolLiteral(true)), "true"),
        (is_value(ExprKind::BoolLiteral(false)), "false"),
        (call("is_int"), "int"),
        (call("is_float"), "float"),
        (call("is_string"), "string"),
        (call("is_array"), "array"),
    ]
    .into_iter()
    .rev()
    .fold(text("resource".to_string()), |otherwise, (test, label)| {
        node(ExprKind::Ternary {
            condition: Box::new(test),
            then_expr: Box::new(text(label.to_string())),
            else_expr: Box::new(otherwise),
        })
    });
    let message = binary(
        text(format!("Attempt to modify property \"{property}\" on ")),
        BinOp::Concat,
        named,
        span,
    );
    let error = node(ExprKind::NewObject {
        class_name: Name::unqualified("Error"),
        args: vec![message],
    });
    let guard = binary(
        call("is_object"),
        BinOp::Or,
        node(ExprKind::Throw(Box::new(error))),
        span,
    );
    lower_expr(ctx, &guard);
}

/// Returns the expression that reads the property's current value without reporting a
/// missing or uninitialized one, which PHP creates when it binds the reference. A class with
/// `__get` is read plainly: PHP calls the accessor, never `__isset`.
/// A by-reference `__get` is not called again: `temp` already holds what it returned.
pub(super) fn quiet_read(
    ctx: &LoweringContext<'_, '_>,
    place: &Expr,
    temp: &str,
    magic_read: Option<&str>,
) -> Expr {
    let plain = quiet_property_read(ctx, place);
    let ExprKind::PropertyAccess { object, property } = &place.kind else {
        return plain;
    };
    let Some(bound) = by_ref_getter_classes(ctx, property)
        .iter()
        .map(|class| is_exactly(ctx, object, class, place.span))
        .reduce(|any, next| binary(any, BinOp::Or, next, place.span))
    else {
        return plain;
    };
    let bound = reads_through_getter(bound, magic_read, place.span);
    Expr::new(
        ExprKind::Ternary {
            condition: Box::new(bound),
            then_expr: Box::new(Expr::new(ExprKind::Variable(temp.to_string()), place.span)),
            else_expr: Box::new(plain),
        },
        place.span,
    )
}

/// Reads the property itself, through `__get` for a class that declares one.
fn quiet_property_read(ctx: &LoweringContext<'_, '_>, place: &Expr) -> Expr {
    let quiet = Expr::new(
        ExprKind::NullCoalesce {
            value: Box::new(place.clone()),
            default: Box::new(Expr::new(ExprKind::Null, place.span)),
        },
        place.span,
    );
    let Some(magic) = magic_receiver(ctx, place) else {
        return quiet;
    };
    Expr::new(
        ExprKind::Ternary {
            condition: Box::new(magic),
            then_expr: Box::new(place.clone()),
            else_expr: Box::new(quiet),
        },
        place.span,
    )
}

/// Records, before the callee runs, whether reading `place` goes through `__get`: its class
/// declares one and the object holds no property of that name. Returns the local holding it.
pub(super) fn record_magic_read(
    ctx: &mut LoweringContext<'_, '_>,
    place: &Expr,
) -> Option<String> {
    let magic = magic_receiver(ctx, place)?;
    let ExprKind::PropertyAccess { object, property } = &place.kind else {
        return None;
    };
    // The array cast reads the object itself, so no accessor runs.
    let name = Expr::new(ExprKind::StringLiteral(property.clone()), place.span);
    let properties = Expr::new(
        ExprKind::Cast { target: CastType::Array, expr: Box::new(object.as_ref().clone()) },
        place.span,
    );
    let exists = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("array_key_exists"),
            args: vec![name, properties],
        },
        place.span,
    );
    let missing = Expr::new(ExprKind::Not(Box::new(exists)), place.span);
    let value = lower_expr(ctx, &binary(magic, BinOp::And, missing, place.span));
    let local = ctx.declare_synthetic_php_local(PhpType::Bool);
    ctx.store_local(&local, value, PhpType::Bool, Some(place.span));
    Some(local)
}

/// Narrows the write-back condition so it skips a value `__get` handed over, which PHP passes
/// as a copy.
pub(super) fn exclude_magic_reads(condition: Expr, magic_read: Option<&str>) -> Expr {
    let Some(local) = magic_read else {
        return condition;
    };
    let span = condition.span;
    let read = Expr::new(ExprKind::Variable(local.to_string()), span);
    let ordinary = Expr::new(ExprKind::Not(Box::new(read)), span);
    binary(ordinary, BinOp::And, condition, span)
}

/// Returns the test for "the receiver's class declares `__get`", when any class does.
fn magic_receiver(ctx: &LoweringContext<'_, '_>, place: &Expr) -> Option<Expr> {
    let ExprKind::PropertyAccess { object, .. } = &place.kind else {
        return None;
    };
    let mut magic = ctx
        .classes
        .iter()
        .filter(|(_, info)| info.methods.contains_key("__get"))
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    magic.sort();
    receivers_of(object, magic, place.span)
}

/// Builds a binary expression at `span`.
fn binary(left: Expr, op: BinOp, right: Expr, span: Span) -> Expr {
    Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(left),
            op,
            right: Box::new(right),
        },
        span,
    )
}
