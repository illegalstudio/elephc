//! Purpose:
//! Raises PHP's `TypeError: Unsupported operand types` when a bitwise or shift operator, `%` or `/`
//! meets a run-time operand it cannot convert: a non-numeric string beside a number, an array, a
//! resource, or an object without an integer conversion.
//!
//! Called from:
//! - `crate::ir_lower::expr::numeric_binary` for operands whose type is only known at run time.
//! - `crate::ir_lower::string_bitwise` for the statements its boxed helpers share.
//! - `crate::ir_lower::program::lower()` materializes the requested helpers.
//!
//! Key details:
//! - Helpers are ordinary EIR built from synthetic AST, so every supported target lowers them alike.
//! - An operand beside a statically typed scalar converts through a helper that takes the message
//!   around its own type name; the scalar is never boxed.
//! - Operands proven numeric (`types::bitwise_operands`, `CheckResult::integer_operand_sites`)
//!   keep the inline conversion, which leaves hash and mask loops unchanged.
//! - `+`, `-`, `*` and `**` refuse operands in the runtime instead (`__rt_mixed_operator_*`).

use crate::ir::{
    Immediate, IrHeapKind, IrType, MixedNumericOp, Module, Op, ValueId,
};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::parser::ast::{BinOp, CastType, Expr, Stmt};
use crate::synthetic_class::*;
use crate::types::bitwise_operands::{never_refused, type_may_be_refused};
use crate::types::PhpType;

const PREFIX: &str = "__eir_bitwise_operands@";
const MESSAGE: &str = "Unsupported operand types: ";
const OPERATORS: [BinOp; 7] = [
    BinOp::BitAnd, BinOp::BitOr, BinOp::BitXor, BinOp::ShiftLeft, BinOp::ShiftRight, BinOp::Mod, BinOp::Div,
];

/// Returns the operator's helper suffix and PHP spelling.
fn spelling(op: &BinOp) -> Option<(&'static str, &'static str)> {
    match op {
        BinOp::BitAnd => Some(("and", "&")),
        BinOp::BitOr => Some(("or", "|")),
        BinOp::BitXor => Some(("xor", "^")),
        BinOp::ShiftLeft => Some(("shl", "<<")),
        BinOp::ShiftRight => Some(("shr", ">>")),
        BinOp::Mod => Some(("mod", "%")),
        BinOp::Div => Some(("div", "/")),
        _ => None,
    }
}

/// Returns the scalar type `op` converts its operands to, which is also its result type.
fn operand_type(op: &BinOp) -> PhpType {
    if matches!(op, BinOp::Div) { PhpType::Float } else { PhpType::Int }
}

/// Converts a statically typed scalar to the operator's operand type.
fn coerce_scalar(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, op: &BinOp, source: &Expr) -> LoweredValue {
    if operand_type(op) == PhpType::Float {
        super::expr::coerce_to_float_at_span(ctx, value, Some(source.span))
    } else {
        super::expr::coerce_to_int_at_span(ctx, value, Some(source.span))
    }
}

/// Returns whether converting this lowered operand can raise the `TypeError`.
fn may_be_refused(ctx: &LoweringContext<'_, '_>, value: LoweredValue, source: &Expr) -> bool {
    matches!(value.ir_type, IrType::Str | IrType::Heap(IrHeapKind::Mixed))
        && type_may_be_refused(&ctx.builder.value_php_type(value.value))
        && !never_refused(source)
        && !ctx.integer_operand_sites.contains(&source.span)
        && !produces_number(ctx, value.value)
}

/// Returns whether the instruction behind a boxed value can only answer an int or a float.
///
/// Checked integer arithmetic boxes its result because of overflow, and `+` unites two arrays
/// only when both operands are arrays, so one numeric operand settles it. Later passes fuse these
/// producers with the inline integer conversion.
fn produces_number(ctx: &LoweringContext<'_, '_>, value: ValueId) -> bool {
    let Some(inst) = ctx.builder.value_defining_instruction(value) else { return false; };
    match (inst.op, inst.immediate.as_ref()) {
        (Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul, _) => true,
        (Op::MixedNumericBinop, Some(Immediate::MixedNumericOp(MixedNumericOp::Add))) => {
            inst.operands.iter().any(|&operand| {
                matches!(ctx.builder.value_type(operand), IrType::I64 | IrType::F64)
                    || produces_number(ctx, operand)
            })
        }
        _ => false,
    }
}

/// Returns PHP's name for a scalar whose type is known before run time.
fn static_type_name(ctx: &LoweringContext<'_, '_>, value: LoweredValue) -> Option<&'static str> {
    match (value.ir_type, ctx.builder.value_php_type(value.value)) {
        (IrType::I64, PhpType::Int) => Some("int"),
        (IrType::I64, PhpType::Bool) => Some("bool"),
        (IrType::I64, PhpType::Void) => Some("null"),
        (IrType::F64, _) => Some("float"),
        _ => None,
    }
}

/// Applies the operator through a boxed helper when neither operand's type is known statically.
///
/// The caller has excluded two strings, so the result is always an `int`, or a `float` for `/`. Builtin wrappers built
/// during codegen (`_eir_`) keep the inline conversion: the module's helpers are sealed by then.
pub(in crate::ir_lower) fn lower_pair(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, op: &BinOp, rhs: LoweredValue,
    left: &Expr, right: &Expr, expr: &Expr,
) -> Option<LoweredValue> {
    let (suffix, _) = spelling(op)?;
    if ctx.builder.function().name.starts_with("_eir_")
        || !may_be_refused(ctx, lhs, left) && !may_be_refused(ctx, rhs, right)
        || static_type_name(ctx, lhs).is_some() || static_type_name(ctx, rhs).is_some()
    {
        return None;
    }
    super::string_bitwise::call_boxed(ctx, &format!("{PREFIX}{suffix}"), lhs, rhs, operand_type(op), expr)
}

/// Converts both operands to the operator's scalar type when one of them may be refused and the other one is a
/// scalar whose type is known statically.
pub(in crate::ir_lower) fn convert_operands(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, op: &BinOp, rhs: LoweredValue,
    left: &Expr, right: &Expr, expr: &Expr,
) -> Option<(LoweredValue, LoweredValue)> {
    let (_, symbol) = spelling(op)?;
    if ctx.builder.function().name.starts_with("_eir_") { return None; }
    if let (true, Some(other)) = (may_be_refused(ctx, lhs, left), static_type_name(ctx, rhs)) {
        let lhs = convert(ctx, lhs, op, MESSAGE.to_string(), format!(" {symbol} {other}"), expr);
        return Some((lhs, coerce_scalar(ctx, rhs, op, right)));
    }
    if let (Some(other), true) = (static_type_name(ctx, lhs), may_be_refused(ctx, rhs, right)) {
        let rhs = convert(ctx, rhs, op, format!("{MESSAGE}{other} {symbol} "), String::new(), expr);
        return Some((coerce_scalar(ctx, lhs, op, left), rhs));
    }
    None
}

/// Names the converting helper for the operator's scalar type.
fn conversion(op: &BinOp) -> &'static str {
    if matches!(op, BinOp::Div) { "float" } else { "int" }
}

/// Calls the converting helper with the message text around the operand's own type name.
fn convert(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, op: &BinOp, before: String, after: String, expr: &Expr,
) -> LoweredValue {
    let boxed = if value.ir_type == IrType::Str {
        ctx.emit_value(Op::MixedBox, vec![value.value], None, PhpType::Mixed,
            Op::MixedBox.default_effects(), Some(expr.span))
    } else { value };
    let before = super::expr::lower_expr(ctx, &e_str(&before));
    let after = super::expr::lower_expr(ctx, &e_str(&after));
    let callee = ctx.intern_function_name(&format!("{PREFIX}{}", conversion(op)));
    let pins = super::expr::pin_in_flight_owners(ctx, &[value.value, boxed.value], expr.span);
    let result = ctx.emit_value(Op::Call, vec![boxed.value, before.value, after.value],
        Some(Immediate::Data(callee)), operand_type(op), Op::Call.default_effects(), Some(expr.span));
    super::expr::unpin_in_flight_owners(ctx, pins, expr.span);
    if boxed.value != value.value {
        super::expr::release_binary_operand_temporary(ctx, boxed, expr.span);
    }
    super::expr::release_binary_operand_temporary(ctx, value, expr.span);
    result
}

/// Finds the module's classes whose objects PHP converts to an integer operand.
pub(super) fn convertible_classes(module: &Module) -> Vec<String> {
    let mut names = module.class_infos.keys().filter(|name| {
        elephc_builtin_contract::lookup_class(name).and_then(|class| class.operators)
            .and_then(|operators| operators.cast_method(elephc_builtin_contract::ObjectCast::Int))
            .is_some()
    }).cloned().collect::<Vec<_>>();
    names.sort_unstable();
    names
}

/// Statements that set `$<name>_refused`, following PHP's `zendi_try_get_long`: a string needs a
/// numeric prefix after leading whitespace.
fn refusal(name: &str, convertible: &[String]) -> Vec<Stmt> {
    let flag = format!("{name}_refused");
    let value = || e_var(name);
    let accepts = |chars: &str, offset: Expr| e_binop(
        e_call("strspn", vec![e_var("text"), e_str(chars), offset, e_int(1)]), BinOp::StrictEq, e_int(1));
    let digit = |offset: Expr| accepts("0123456789", offset);
    let number_at = |start: i64| e_binop(digit(e_int(start)), BinOp::Or,
        e_binop(accepts(".", e_int(start)), BinOp::And, digit(e_int(start + 1))));
    let numeric = e_ternary(accepts("+-", e_int(0)), number_at(1), number_at(0));
    let object = convertible.iter().fold(e_bool(true), |refused, class| e_binop(
        refused, BinOp::And, e_not(e_instance_of(value(), class))));
    vec![s_if(
        e_call("is_string", vec![value()]),
        vec![
            s_assign("text", e_call("ltrim", vec![e_cast(CastType::String, value()), e_str(" \n\r\t\x0b\x0c")])),
            s_assign(&flag, e_not(numeric)),
        ],
        vec![(e_call("is_object", vec![value()]), vec![s_assign(&flag, object)])],
        Some(vec![s_assign(&flag, e_binop(
            e_call("is_array", vec![value()]), BinOp::Or, is_resource(name)))]),
    )]
}

/// Tests for a resource, closed ones included, which `is_resource()` rejects.
fn is_resource(name: &str) -> Expr {
    e_call("str_starts_with", vec![e_call("gettype", vec![e_var(name)]), e_str("resource")])
}

/// Statements that set `$<name>_type` to the type name PHP prints in the message.
fn type_name(name: &str) -> Vec<Stmt> {
    let ty = format!("{name}_type");
    let is = |test: &str, printed: &str| {
        (e_call(test, vec![e_var(name)]), vec![s_assign(&ty, e_str(printed))])
    };
    let class = vec![
        s_assign(&ty, e_call("get_class", vec![e_var(name)])),
        // An anonymous class name ends in a unique suffix that PHP does not print.
        s_assign(&ty, e_call("substr", vec![
            e_var(&ty), e_int(0), e_call("strcspn", vec![e_var(&ty), e_str("\0#")]),
        ])),
    ];
    vec![s_if(
        e_call("is_object", vec![e_var(name)]), class,
        vec![is("is_int", "int"), is("is_string", "string"), is("is_array", "array"),
            is("is_float", "float"), is("is_bool", "bool"), is("is_null", "null")],
        Some(vec![s_assign(&ty, e_str("resource"))]),
    )]
}

/// Throws the `TypeError` with the given message.
fn throw(message: Vec<Expr>) -> Stmt {
    s_throw(e_new_fq("TypeError", vec![e_concat_all(message)]))
}

/// Statements that apply `op` to `$left` and `$right` as scalars or throw. The left operand's
/// failure and the right one's give the same message, so the order between them is not visible.
pub(super) fn checked_operation(op: &BinOp, convertible: &[String]) -> Vec<Stmt> {
    let (_, symbol) = spelling(op).expect("a bitwise or shift operator");
    let mut refused = type_name("left");
    refused.extend(type_name("right"));
    refused.push(throw(vec![
        e_str(MESSAGE), e_var("left_type"), e_str(&format!(" {symbol} ")), e_var("right_type"),
    ]));
    let mut body = refusal("left", convertible);
    body.extend(refusal("right", convertible));
    body.push(s_if(e_binop(e_var("left_refused"), BinOp::Or, e_var("right_refused")),
        refused, Vec::new(), None));
    body.push(s_return(scalars(op)));
    body
}

/// `(int) $left <op> (int) $right`, with `(float)` for `/`.
pub(super) fn scalars(op: &BinOp) -> Expr {
    let cast = |name: &str| e_cast(
        if matches!(op, BinOp::Div) { CastType::Float } else { CastType::Int }, e_var(name));
    e_binop(cast("left"), op.clone(), cast("right"))
}

/// `is_int($left) && is_int($right)`.
pub(super) fn both_integers() -> Expr {
    e_binop(e_call("is_int", vec![e_var("left")]), BinOp::And, e_call("is_int", vec![e_var("right")]))
}

/// Materializes the helpers native bodies called and no earlier round added.
pub(super) fn lower_requested(module: &mut Module) {
    let convertible = convertible_classes(module);
    for op in OPERATORS {
        let (suffix, _) = spelling(&op).expect("a bitwise or shift operator");
        let name = format!("{PREFIX}{suffix}");
        if super::string_bitwise::is_missing(module, &name) {
            let mut body = vec![s_if(both_integers(), vec![s_return(scalars(&op))], Vec::new(), None)];
            body.extend(checked_operation(&op, &convertible));
            super::string_bitwise::add_helper(module, &name, &[
                ("left", PhpType::Mixed, t_mixed()), ("right", PhpType::Mixed, t_mixed()),
            ], operand_type(&op), body);
        }
    }
    for (cast, result) in [(CastType::Int, PhpType::Int), (CastType::Float, PhpType::Float)] {
        let name = format!("{PREFIX}{}", if result == PhpType::Int { "int" } else { "float" });
        if !super::string_bitwise::is_missing(module, &name) { continue; }
        let converted = || s_return(e_cast(cast.clone(), e_var("value")));
        let mut body = vec![s_if(
            e_binop(e_call("is_int", vec![e_var("value")]), BinOp::Or, e_call("is_float", vec![e_var("value")])),
            vec![converted()], Vec::new(), None,
        )];
        body.extend(refusal("value", &convertible));
        let mut refused = type_name("value");
        refused.push(throw(vec![e_var("before"), e_var("value_type"), e_var("after")]));
        body.push(s_if(e_var("value_refused"), refused, Vec::new(), None));
        body.push(converted());
        let text = crate::parser::ast::TypeExpr::Str;
        super::string_bitwise::add_helper(module, &name, &[
            ("value", PhpType::Mixed, t_mixed()), ("before", PhpType::Str, text.clone()),
            ("after", PhpType::Str, text),
        ], result, body);
    }
}
