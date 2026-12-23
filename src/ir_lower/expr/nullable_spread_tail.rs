//! Purpose:
//! Binds the elements a runtime unpack hands to a declared `?string` or `?bool` variadic: each
//! one is checked and converted as PHP converts a regular parameter.
//!
//! Called from:
//! - `positional_spreads`, once the regular parameters of the call were checked.
//!
//! Key details:
//! - The number of elements is unknown, so the refused argument's number is computed at run
//!   time and the check is an EIR loop rather than one `Op::ScalarParamGuard` per argument.
//! - `null` is kept as it is. The converted list is published while it is built, so a refusal
//!   or a throwing `__toString()` releases it with the unpacked source.
//! - `?int` and `?float` need PHP's numeric-string and precision rules, which only
//!   `Op::ScalarParamGuard` has; their unpacked elements are left as they were.

use super::dynamic_spreads::{initialize_owned_slot, retire_slot};
use super::scalar_param_guards::{guard_callee_label, override_groups, GuardSlot};
use super::variadic_scalar_args::{bind_nullable, first_tail_argument, root_bound_operands, split_nullable};
use super::*;

/// Returns whether [`bind_unpacked_nullable_tail`] checks the elements unpacked into `sig`'s
/// variadic: a declared `?string` or `?bool` that `source`, the static type of the unpacked
/// list if known, does not prove already bound.
///
/// A call that names no PHP callee, or whose run-time class can select an override that binds
/// differently, is left unchecked.
pub(super) fn checks_unpacked_nullable_tail(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    source: Option<&PhpType>,
) -> bool {
    let Some(declared) = crate::types::param_binding::declared_scalar_variadic_element(sig) else {
        return false;
    };
    let (scalar, nullable) = split_nullable(&declared);
    let already_bound = matches!(
        source, Some(PhpType::Array(element)) if element.codegen_repr() == scalar
    );
    if !nullable || !matches!(scalar, PhpType::Str | PhpType::Bool) || already_bound {
        return false;
    }
    let slot = GuardSlot::Variadic { argument: first_tail_argument(sig) };
    ctx.call_description.as_ref().is_some_and(|callee| {
        override_groups(ctx, callee, sig, slot, &declared).is_some_and(|groups| groups.is_empty())
    })
}

/// Replaces the last operand, the unpacked `array<mixed>` tail, by the list of its converted
/// elements. Only for a call [`checks_unpacked_nullable_tail`] accepts.
pub(super) fn bind_unpacked_nullable_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    operands: &mut Vec<ValueId>,
    span: Span,
) {
    let Some(declared) = crate::types::param_binding::declared_scalar_variadic_element(sig) else {
        return;
    };
    let (scalar, _) = split_nullable(&declared);
    let Some(callee) = ctx.call_description.clone() else { return };
    root_bound_operands(ctx, sig, operands);
    let Some(tail) = operands.pop() else { return };
    let tail = lowered_value_from_id(ctx, tail);
    operands.push(convert_elements(ctx, sig, &callee, &declared, &scalar, tail, span).value);
}

/// Copies `tail` into a fresh list, checking and converting every element in order.
fn convert_elements(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    callee: &str,
    declared: &PhpType,
    scalar: &PhpType,
    tail: LoweredValue,
    span: Span,
) -> LoweredValue {
    let list_ty = variadic_array_type(sig);
    let list = ctx.emit_value(
        Op::ArrayNew, Vec::new(), Some(Immediate::Capacity(0)), list_ty.clone(),
        Op::ArrayNew.default_effects(), Some(span),
    );
    let owner = publish_constructed_container(ctx, list, span);
    let element = initialize_owned_slot(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span));
    let position = ctx.declare_hidden_temp(PhpType::Int);
    let first = emit_i64_at_span(ctx, first_tail_argument(sig) as i64, span);
    ctx.store_local(&position, first, PhpType::Int, Some(span));

    let (iterator, iterator_owner, _) = ctx.emit_iter_start(tail, false, span);
    let header = ctx.builder.create_named_block("variadic.unpack.next", Vec::new());
    let body = ctx.builder.create_named_block("variadic.unpack.value", Vec::new());
    let exit = ctx.builder.create_named_block("variadic.unpack.done", Vec::new());
    ctx.builder.terminate(Terminator::Br { target: header, args: Vec::new() });
    ctx.builder.position_at_end(header);
    let next = ctx.emit_value(
        Op::IterNext, vec![iterator.value], None, PhpType::Bool, Op::IterNext.default_effects(),
        Some(span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: next.value,
        then_target: body,
        then_args: Vec::new(),
        else_target: exit,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(body);
    let current = ctx.emit_value(
        Op::IterCurrentValue, vec![iterator.value], None, PhpType::Mixed,
        Op::IterCurrentValue.default_effects(), Some(span),
    );
    ctx.store_local(&element, current, PhpType::Mixed, Some(span));
    let boxed = ctx.load_local(&element, Some(span));
    let bound = bind_nullable(ctx, boxed, span, |ctx| {
        refuse_unaccepted(ctx, callee, declared, scalar, &element, &position, span);
        let boxed = ctx.load_local(&element, Some(span));
        match scalar {
            PhpType::Bool => lower_truthy_bool(ctx, boxed, Some(span)),
            _ => coerce_to_string_at_span(ctx, boxed, Some(span)),
        }
    });
    let list = load_published_container(ctx, owner, list_ty.clone(), span);
    ctx.emit_void(
        Op::ArrayPush, vec![list.value, bound.value], None, Op::ArrayPush.default_effects(),
        Some(span),
    );
    crate::ir_lower::stmt::release_indexed_array_write_operand(ctx, Some(&PhpType::Mixed), bound, span);
    let advanced = Expr::binop(Expr::var(&position), BinOp::Add, Expr::new(ExprKind::IntLiteral(1), span));
    store_expr_into_temp(ctx, &position, PhpType::Int, &advanced, span);
    ctx.builder.terminate(Terminator::Br { target: header, args: Vec::new() });

    ctx.builder.position_at_end(exit);
    if let Some(slot) = iterator_owner {
        ctx.retire_iter_start_owner(slot, span);
    }
    retire_slot(ctx, &element, span);
    take_published_container(ctx, owner, list_ty, span)
}

/// Throws PHP's argument `TypeError` unless the value in `element` binds to `scalar` under the
/// calling file's `strict_types` mode. `position` holds the argument's 1-based number.
fn refuse_unaccepted(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &str,
    declared: &PhpType,
    scalar: &PhpType,
    element: &str,
    position: &str,
    span: Span,
) {
    let test = |name: &str| Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified(name),
        args: vec![Expr::var(element)],
    }, span);
    let accepted = match (crate::source::current_strict_types(), scalar) {
        (true, PhpType::Bool) => test("is_bool"),
        (true, _) => test("is_string"),
        (false, PhpType::Bool) => test("is_scalar"),
        (false, _) => Expr::binop(test("is_scalar"), BinOp::Or, Expr::new(ExprKind::InstanceOf {
            value: Box::new(Expr::var(element)),
            target: crate::parser::ast::InstanceOfTarget::Name(Name::unqualified("Stringable")),
        }, span)),
    };
    let accepted = lower_expr(ctx, &accepted);
    let ok = ctx.builder.create_named_block("variadic.unpack.accepted", Vec::new());
    let refused = ctx.builder.create_named_block("variadic.unpack.refused", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: accepted.value,
        then_target: ok,
        then_args: Vec::new(),
        else_target: refused,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(refused);
    throw_refused_element(ctx, callee, declared, element, position, span);
    ctx.builder.position_at_end(ok);
}

/// Throws PHP's `TypeError` for the variadic argument in `element`, whose 1-based number is only
/// known at run time and held in `position`.
pub(super) fn throw_refused_element(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &str,
    declared: &PhpType,
    element: &str,
    position: &str,
    span: Span,
) {
    let label = guard_callee_label(ctx, callee);
    let prefix = Expr::binop(
        Expr::binop(
            Expr::string_lit(&format!("{label}(): Argument #")), BinOp::Concat, Expr::var(position),
        ),
        BinOp::Concat,
        Expr::string_lit(&format!(
            " must be of type {}, ", crate::types::diagnostic_names::php_type_name(declared),
        )),
    );
    let line = ctx.call_site_span.unwrap_or(span).line;
    let file = ctx.source_path().unwrap_or("unknown").to_string();
    let value = ctx.load_local(element, Some(span));
    crate::ir_lower::object_boundary_checks::throw_object_boundary_error(
        ctx, value, prefix, &format!(" given, called in {file} on line {line}"), false, span,
    );
}
