//! Purpose:
//! The checks the run-time unpack binder adds around its bindings: a declared scalar variadic's
//! per-value check, a builtin's php-src arity messages, and the `Traversable` source rules.
//!
//! Called from:
//! - `crate::ir_lower::expr::dynamic_spreads` (the binder) and the call-argument lowerings that
//!   decide whether a `Traversable` unpack can reach it.
//!
//! Key details:
//! - A variadic value's `TypeError` names its argument number, known only at run time, through
//!   a scalar guard with a run-time message prefix (`d` mode flag).
//! - Only the binder walks an iterator, so a `Traversable` unpack elsewhere is refused.

use super::*;

/// Returns the storage element of a user function's declared by-value scalar variadic, which
/// the binder checks and converts value by value, or `None` when the binder cannot collect it.
///
/// The collector is a list, so only a declared scalar tail binds here: an untyped tail stays on
/// its own path, which keeps the string keys a run-time source may carry, and so does a tail
/// the checker widened to `iterable`. The per-value check also needs the gates of an ordinary
/// scalar parameter check (a named callee, no override that may widen the parameter).
pub(super) fn user_variadic_tail_element(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
) -> Option<(PhpType, Option<PhpType>)> {
    let name = sig.variadic.as_ref()?;
    let index = sig.params.iter().position(|(param, _)| param == name)?;
    if sig.ref_params.get(index).copied().unwrap_or(false)
        || matches!(sig.params[index].1, PhpType::Iterable)
        || !sig.declared_params.get(index).copied().unwrap_or(false)
    {
        return None;
    }
    let PhpType::Array(element) = variadic_array_type(sig) else { return None };
    let element = element.codegen_repr();
    match element {
        PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool
            if super::super::scalar_param_guards::unpacked_variadic_guard_applies(ctx, index, &element) =>
        {
            Some((element.clone(), Some(element)))
        }
        _ => None,
    }
}

/// Returns true when every regular parameter of a builtin is a scalar (`int`, `float`,
/// `string`, `bool`) or a union of scalars and `null`, which the binder's boxed slots reach
/// through the ordinary scalar coercion.
pub(super) fn builtin_params_are_scalar(sig: &FunctionSig) -> bool {
    let scalar = |ty: &PhpType| matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool);
    sig.params.iter().take(crate::types::call_args::regular_param_count(sig)).all(|(_, ty)| {
        let ty = ty.codegen_repr();
        scalar(&ty) || matches!(&ty, PhpType::Union(members)
            if members.iter().all(|member| scalar(member) || matches!(member, PhpType::Void)))
    })
}

/// Returns the bound PHP names in a builtin's arity error and its relation: the required
/// count for a missing argument (`required`), else the parameter count for a surplus one.
pub(super) fn builtin_arity_bound(sig: &FunctionSig, required: bool) -> (&'static str, usize) {
    let regular = crate::types::call_args::regular_param_count(sig);
    let minimum = sig.defaults.iter().take(regular).take_while(|default| default.is_none()).count();
    if minimum == regular {
        ("exactly", regular)
    } else if required {
        ("at least", minimum)
    } else {
        ("at most", regular)
    }
}

/// Builds the static head of php-src's internal arity message; the run-time count and
/// ` given` follow it (`str_pad() expects at least 2 arguments, ` . 0 . ` given`).
pub(super) fn builtin_arity_message(name: &str, relation: &str, bound: usize) -> String {
    let noun = if bound == 1 { "argument" } else { "arguments" };
    format!("{name}() expects {relation} {bound} {noun}, ")
}

/// Throws `ArgumentCountError(head . <count slot> . " given")` when `valid` is false.
pub(super) fn require_with_count(
    ctx: &mut LoweringContext<'_, '_>,
    valid: LoweredValue,
    head: &str,
    count_slot: &str,
    span: Span,
) {
    let ok = ctx.builder.create_named_block("spread.arity.ok", Vec::new());
    let invalid = ctx.builder.create_named_block("spread.arity.invalid", Vec::new());
    conditional(ctx, valid.value, ok, invalid);
    ctx.builder.position_at_end(invalid);
    let text = |text: &str| Expr::new(ExprKind::StringLiteral(text.to_string()), span);
    let concat = |left: Expr, right: Expr| Expr::new(ExprKind::BinaryOp {
        left: Box::new(left), op: BinOp::Concat, right: Box::new(right),
    }, span);
    let message = concat(
        concat(text(head), Expr::new(ExprKind::Variable(count_slot.to_string()), span)),
        text(" given"),
    );
    throw_expression(ctx, "ArgumentCountError", message, span);
    ctx.builder.position_at_end(ok);
}

/// Throws PHP's `TypeError` for an unpack source that is neither an array nor a `Traversable`
/// (`Only arrays and Traversables can be unpacked, Plain given`). `may_be_array` is false for
/// a source whose storage is an object, which only the `Traversable` test can accept.
pub(in crate::ir_lower::expr) fn require_unpackable(
    ctx: &mut LoweringContext<'_, '_>,
    source: &str,
    may_be_array: bool,
    span: Span,
) {
    let value = Expr::new(ExprKind::Variable(source.to_string()), span);
    let mut accepted = Expr::new(ExprKind::InstanceOf {
        value: Box::new(value.clone()),
        target: InstanceOfTarget::Name(Name::unqualified("Traversable")),
    }, span);
    if may_be_array {
        let is_array = Expr::new(ExprKind::FunctionCall {
            name: Name::unqualified("is_array"), args: vec![value.clone()],
        }, span);
        accepted = Expr::new(ExprKind::BinaryOp {
            left: Box::new(is_array), op: BinOp::Or, right: Box::new(accepted),
        }, span);
    }
    let accepted = lower_expr(ctx, &accepted);
    let ok = ctx.builder.create_named_block("spread.source.ok", Vec::new());
    let invalid = ctx.builder.create_named_block("spread.source.invalid", Vec::new());
    conditional(ctx, accepted.value, ok, invalid);
    ctx.builder.position_at_end(invalid);
    let message = Expr::new(ExprKind::BinaryOp {
        left: Box::new(Expr::new(ExprKind::BinaryOp {
            left: Box::new(Expr::new(ExprKind::StringLiteral(
                "Only arrays and Traversables can be unpacked, ".to_string(),
            ), span)),
            op: BinOp::Concat,
            right: Box::new(php_value_name(value, span)),
        }, span)),
        op: BinOp::Concat,
        right: Box::new(Expr::new(ExprKind::StringLiteral(" given".to_string()), span)),
    }, span);
    throw_expression(ctx, "TypeError", message, span);
    ctx.builder.position_at_end(ok);
}

/// Builds php-src's name of a value in a type error (`zend_zval_value_name`): the class of an
/// object, `true`/`false` for a bool, else the type (`int`, `float`, `string`, `null`, `array`).
pub(in crate::ir_lower::expr) fn php_value_name(value: Expr, span: Span) -> Expr {
    let test = |function: &str| Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified(function), args: vec![value.clone()],
    }, span);
    let text = |text: &str| Expr::new(ExprKind::StringLiteral(text.to_string()), span);
    let choose = |condition: Expr, then_expr: Expr, else_expr: Expr| Expr::new(ExprKind::Ternary {
        condition: Box::new(condition), then_expr: Box::new(then_expr), else_expr: Box::new(else_expr),
    }, span);
    let class = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("get_class"), args: vec![value.clone()],
    }, span);
    choose(test("is_object"), class,
        choose(test("is_null"), text("null"),
            choose(test("is_bool"), choose(Expr::new(ExprKind::BinaryOp {
                left: Box::new(value.clone()), op: BinOp::StrictEq,
                right: Box::new(Expr::new(ExprKind::BoolLiteral(true), span)),
            }, span), text("true"), text("false")),
                choose(test("is_int"), text("int"),
                    choose(test("is_float"), text("float"),
                        choose(test("is_string"), text("string"),
                            choose(test("is_array"), text("array"), text("resource"))))))))
}

/// Returns true when a call unpacks a source that can only be a `Traversable` object.
pub(in crate::ir_lower::expr) fn has_traversable_spread(ctx: &LoweringContext<'_, '_>, args: &[Expr]) -> bool {
    args.iter().any(|arg| matches!(&arg.kind,
        ExprKind::Spread(source) if traversable_spread_source(ctx, source)))
}

/// Reports a `Traversable` unpack into a call surface whose lowering cannot iterate it.
pub(in crate::ir_lower::expr) fn refuse_traversable_spread(args: &[Expr]) {
    if let Some(arg) = args.iter().find(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        crate::ir_lower::diagnostics::refuse(
            arg.span,
            "Unpacking a Traversable into this call is not supported yet; unpack an array",
        );
    }
}

/// Returns true for an unpack source that can only be a `Traversable` object, which only the
/// run-time iteration here can unpack.
pub(in crate::ir_lower::expr) fn traversable_spread_source(ctx: &LoweringContext<'_, '_>, source: &Expr) -> bool {
    matches!(
        spread_source_storage_type_for_ir(ctx, source).codegen_repr(),
        PhpType::Object(_) | PhpType::Iterable
    )
}

/// Checks one surplus value against a declared scalar variadic, as PHP binds it (weak
/// coercion, the precision deprecation, `strict_types`, `TypeError` naming its argument
/// number), and appends the converted value to the tail.
pub(super) fn push_checked_tail_value(
    ctx: &mut LoweringContext<'_, '_>,
    state: &SpreadBindings,
    checked: &CheckedTail,
    collector: &str,
    next: LoweredValue,
    value: &str,
) {
    let span = state.span;
    let one = emit_i64_at_span(ctx, 1, span);
    let argument = ctx.emit_value(Op::IAdd, vec![next.value, one.value], None, PhpType::Int,
        Op::IAdd.default_effects(), Some(span));
    ctx.store_local(&checked.argument, argument, PhpType::Int, Some(span));
    let boxed = ctx.load_local(value, Some(span));
    let guarded = super::scalar_param_guards::guard_unpacked_variadic_value(
        ctx, &checked.callee, checked.variadic_index, &checked.declared, boxed,
        &checked.argument, &checked.prefix, span,
    );
    let converted = match (&checked.declared, guarded) {
        (_, Some(converted)) => converted,
        (PhpType::Str, None) => coerce_to_string_at_span(ctx, boxed, Some(span)),
        (_, None) => lower_expr(ctx, &Expr::new(ExprKind::Cast {
            target: CastType::Bool,
            expr: Box::new(Expr::new(ExprKind::Variable(value.to_string()), span)),
        }, span)),
    };
    store_value_into_temp(ctx, &checked.converted, checked.declared.clone(), converted, span);
    let push = Stmt::new(StmtKind::ArrayPush {
        array: collector.to_string(),
        value: Expr::new(ExprKind::Variable(checked.converted.clone()), span),
    }, span);
    crate::ir_lower::stmt::lower_stmt(ctx, &push);
}
