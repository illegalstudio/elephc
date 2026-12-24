//! Purpose:
//! Lowers PHP's bitwise operators on two strings (`&`, `|`, `^`) and `~` on a string to calls of
//! synthetic helpers that apply the operator byte by byte, as PHP does.
//!
//! Called from:
//! - `crate::ir_lower::expr::numeric_binary` and `crate::ir_lower::expr::unary_logic` record the calls.
//! - `crate::ir_lower::program::lower()` materializes the requested helpers after source bodies are complete.
//!
//! Key details:
//! - `^` and `&` cover the shorter operand's length; `|` the longer one's, the shorter padded with NUL bytes.
//! - `~` flips every byte. Each helper is ordinary EIR built from synthetic AST (`ord`, `chr`, `implode`), so
//!   every supported target lowers it alike and no runtime symbol is added.
//! - A helper is materialized only when a native body calls it.
//! - Operands whose type is only known at run time go through a boxed helper that tests for two
//!   strings and otherwise converts both to integers or throws (`crate::ir_lower::bitwise_refusals`).

use crate::ir::{Immediate, IrHeapKind, IrType, Module, Op};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::parser::ast::{BinOp, CastType, Expr, Stmt, TypeExpr};
use crate::synthetic_class::*;
use crate::types::{FunctionSig, PhpType};

const PREFIX: &str = "__eir_string_bitwise@";
const DYNAMIC_PREFIX: &str = "__eir_string_bitwise@dynamic_";

/// Maps each string operator to its helper's suffix.
fn suffix(op: &BinOp) -> Option<&'static str> {
    match op {
        BinOp::BitAnd => Some("and"),
        BinOp::BitOr => Some("or"),
        BinOp::BitXor => Some("xor"),
        _ => None,
    }
}

/// Calls the byte-wise helper when both operands lowered as strings.
pub(in crate::ir_lower) fn lower_binary(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, op: &BinOp, rhs: LoweredValue, expr: &Expr,
) -> Option<LoweredValue> {
    if lhs.ir_type != IrType::Str || rhs.ir_type != IrType::Str {
        return None;
    }
    Some(call(ctx, suffix(op)?, vec![lhs, rhs], expr))
}

/// Calls the boxed helper when either operand's type is only known at run time.
///
/// Builtin wrappers built during codegen (`_eir_`) keep the integer path: the module's helpers are
/// sealed by then.
pub(in crate::ir_lower) fn lower_dynamic(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, op: &BinOp, rhs: LoweredValue, expr: &Expr,
) -> Option<LoweredValue> {
    if ctx.builder.function().name.starts_with("_eir_") {
        return None;
    }
    call_boxed(ctx, &format!("{DYNAMIC_PREFIX}{}", suffix(op)?), lhs, rhs, PhpType::Mixed, expr)
}

/// Boxes two operands, calls a helper taking both as `mixed`, then retires the temporaries it
/// borrowed. Returns `None` before emitting anything when an operand's storage cannot be boxed.
pub(super) fn call_boxed(
    ctx: &mut LoweringContext<'_, '_>, helper: &str, lhs: LoweredValue, rhs: LoweredValue,
    result: PhpType, expr: &Expr,
) -> Option<LoweredValue> {
    let mixed = IrType::Heap(IrHeapKind::Mixed);
    let supported = |value: LoweredValue| value.ir_type == mixed
        || matches!(value.ir_type, IrType::Str | IrType::TaggedScalar);
    if !supported(lhs) || !supported(rhs) {
        return None;
    }
    let callee = ctx.intern_function_name(helper);
    let mut boxes = Vec::new();
    let operands = [lhs, rhs].into_iter().map(|value| {
        if value.ir_type == mixed { return value.value; }
        let boxed = ctx.emit_value(Op::MixedBox, vec![value.value], None, PhpType::Mixed,
            Op::MixedBox.default_effects(), Some(expr.span));
        boxes.push(boxed);
        boxed.value
    }).collect::<Vec<_>>();
    let mut live = operands.clone();
    live.extend([lhs.value, rhs.value]);
    let pins = super::expr::pin_in_flight_owners(ctx, &live, expr.span);
    let effects = Op::Call.default_effects();
    let result = if result == PhpType::Int {
        ctx.emit_value(Op::Call, operands, Some(Immediate::Data(callee)), result, effects, Some(expr.span))
    } else {
        ctx.emit_owned_value(Op::Call, operands, Some(Immediate::Data(callee)), result, effects, Some(expr.span))
    };
    super::expr::unpin_in_flight_owners(ctx, pins, expr.span);
    for boxed in boxes {
        super::expr::release_binary_operand_temporary(ctx, boxed, expr.span);
    }
    super::expr::release_binary_operand_temporary(ctx, lhs, expr.span);
    if rhs.value != lhs.value {
        super::expr::release_binary_operand_temporary(ctx, rhs, expr.span);
    }
    Some(result)
}

/// Calls the byte-wise `~` helper when the operand lowered as a string.
pub(in crate::ir_lower) fn lower_not(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, expr: &Expr,
) -> Option<LoweredValue> {
    if value.ir_type != IrType::Str {
        return None;
    }
    Some(call(ctx, "not", vec![value], expr))
}

/// Emits the helper call, then retires the operand temporaries the call borrowed.
fn call(ctx: &mut LoweringContext<'_, '_>, suffix: &str, operands: Vec<LoweredValue>, expr: &Expr) -> LoweredValue {
    let callee = ctx.intern_function_name(&format!("{PREFIX}{suffix}"));
    let values = operands.iter().map(|operand| operand.value).collect::<Vec<_>>();
    let pins = super::expr::pin_in_flight_owners(ctx, &values, expr.span);
    let result = ctx.emit_owned_value(Op::Call, values, Some(Immediate::Data(callee)), PhpType::Str,
        Op::Call.default_effects(), Some(expr.span));
    super::expr::unpin_in_flight_owners(ctx, pins, expr.span);
    let mut released = Vec::new();
    for operand in operands {
        if released.contains(&operand.value) { continue; }
        released.push(operand.value);
        super::expr::release_binary_operand_temporary(ctx, operand, expr.span);
    }
    result
}

/// `ord($name[$i])`.
fn byte(name: &str) -> Expr {
    e_call("ord", vec![e_index(e_var(name), e_var("i"))])
}

/// The loop collecting `chr(<value>)` for every `$i` below `$n` into `$bytes`, then their join.
fn collected(value: Expr) -> Vec<Stmt> {
    vec![
        s_assign("bytes", e_array(Vec::new())),
        s_for(
            Some(s_assign("i", e_int(0))),
            Some(e_binop(e_var("i"), BinOp::Lt, e_var("n"))),
            Some(s_expr(e_post_inc("i"))),
            vec![s_array_push("bytes", e_call("chr", vec![value]))],
        ),
        s_return(e_call("implode", vec![e_str(""), e_var("bytes")])),
    ]
}

/// The helper's statements: the length it covers, padding for `|`, and the byte loop.
fn statements(suffix: &str) -> Vec<Stmt> {
    let lengths = vec![e_call("strlen", vec![e_var("left")]), e_call("strlen", vec![e_var("right")])];
    match suffix {
        "not" => {
            let mut body = vec![s_assign("n", e_call("strlen", vec![e_var("left")]))];
            let flipped = e_binop(Expr::new(crate::parser::ast::ExprKind::BitNot(Box::new(byte("left"))),
                crate::span::Span::dummy()), BinOp::BitAnd, e_int(255));
            body.extend(collected(flipped));
            body
        }
        "or" => {
            let mut body = vec![
                s_assign("n", e_cast(CastType::Int, e_call("max", lengths))),
                s_assign("left", e_call("str_pad", vec![e_var("left"), e_var("n"), e_str("\0")])),
                s_assign("right", e_call("str_pad", vec![e_var("right"), e_var("n"), e_str("\0")])),
            ];
            body.extend(collected(e_binop(byte("left"), BinOp::BitOr, byte("right"))));
            body
        }
        _ => {
            let op = if suffix == "and" { BinOp::BitAnd } else { BinOp::BitXor };
            let mut body = vec![s_assign("n", e_cast(CastType::Int, e_call("min", lengths)))];
            body.extend(collected(e_binop(byte("left"), op, byte("right"))));
            body
        }
    }
}

/// The boxed helper's statements: bytes for two strings, else integers or a `TypeError`.
fn dynamic_statements(op: BinOp, convertible: &[String]) -> Vec<Stmt> {
    use super::bitwise_refusals::{both_integers, checked_operation, integers};
    let is_string = |name: &str| e_call("is_string", vec![e_var(name)]);
    let text = |name: &str| e_cast(CastType::String, e_var(name));
    let mut body = vec![
        s_if(both_integers(), vec![s_return(integers(&op))], Vec::new(), None),
        s_if(e_binop(is_string("left"), BinOp::And, is_string("right")),
            vec![s_return(e_binop(text("left"), op.clone(), text("right")))], Vec::new(), None),
    ];
    body.extend(checked_operation(&op, convertible));
    body
}

/// Returns whether a body called the helper and no earlier round materialized it.
pub(super) fn is_missing(module: &Module, name: &str) -> bool {
    module.data.function_names.iter().any(|requested| requested == name)
        && !module.functions.iter().any(|function| function.name == name)
}

/// Materializes only the helpers native bodies called.
///
/// The boxed helpers come first, because their bodies call the byte-wise ones.
pub(super) fn lower_requested(module: &mut Module) {
    for op in [BinOp::BitAnd, BinOp::BitOr, BinOp::BitXor] {
        let name = format!("{DYNAMIC_PREFIX}{}", suffix(&op).expect("a byte-wise operator"));
        if is_missing(module, &name) {
            let convertible = super::bitwise_refusals::convertible_classes(module);
            add_helper(module, &name, &[
                ("left", PhpType::Mixed, t_mixed()), ("right", PhpType::Mixed, t_mixed()),
            ], PhpType::Mixed, dynamic_statements(op, &convertible));
        }
    }
    for suffix in ["and", "or", "xor", "not"] {
        let name = format!("{PREFIX}{suffix}");
        if is_missing(module, &name) {
            let arity = if suffix == "not" { 1 } else { 2 };
            let params = [("left", PhpType::Str, TypeExpr::Str), ("right", PhpType::Str, TypeExpr::Str)];
            add_helper(module, &name, &params[..arity], PhpType::Str, statements(suffix));
        }
    }
}

/// Adds one synthetic helper with by-value parameters, given by name, type and declaration.
pub(super) fn add_helper(
    module: &mut Module, name: &str, params: &[(&str, PhpType, TypeExpr)], return_type: PhpType,
    body: Vec<Stmt>,
) {
    let arity = params.len();
    let signature = FunctionSig {
        params: params.iter().map(|(name, ty, _)| (name.to_string(), ty.clone())).collect(),
        param_type_exprs: params.iter().map(|(_, _, declared)| Some(declared.clone())).collect(),
        param_attributes: vec![Vec::new(); arity],
        defaults: vec![None; arity], return_type, declared_return: true,
        by_ref_return: false, ref_params: vec![false; arity], declared_params: vec![true; arity],
        variadic: None, deprecation: None, is_generator: false,
    };
    let mut function = super::function::lower_builtin_callable_body(
        module, name, &signature, false, body,
    );
    function.flags.is_internal = true;
    function.flags.is_synthetic = true;
    module.add_function(function);
}
