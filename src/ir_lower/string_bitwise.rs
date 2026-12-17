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

use crate::ir::{Immediate, IrType, Module, Op};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::parser::ast::{BinOp, Expr, Stmt};
use crate::synthetic_class::*;
use crate::types::{FunctionSig, PhpType};

const PREFIX: &str = "__eir_string_bitwise@";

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
                s_assign("n", e_call("max", lengths)),
                s_assign("left", e_call("str_pad", vec![e_var("left"), e_var("n"), e_str("\0")])),
                s_assign("right", e_call("str_pad", vec![e_var("right"), e_var("n"), e_str("\0")])),
            ];
            body.extend(collected(e_binop(byte("left"), BinOp::BitOr, byte("right"))));
            body
        }
        _ => {
            let op = if suffix == "and" { BinOp::BitAnd } else { BinOp::BitXor };
            let mut body = vec![s_assign("n", e_call("min", lengths))];
            body.extend(collected(e_binop(byte("left"), op, byte("right"))));
            body
        }
    }
}

/// Materializes only the helpers native bodies called.
pub(super) fn lower_requested(module: &mut Module) {
    for suffix in ["and", "or", "xor", "not"] {
        let name = format!("{PREFIX}{suffix}");
        if !module.data.function_names.contains(&name) { continue; }
        let arity = if suffix == "not" { 1 } else { 2 };
        let params = [("left".to_string(), PhpType::Str), ("right".to_string(), PhpType::Str)]
            .into_iter().take(arity).collect::<Vec<_>>();
        let signature = FunctionSig {
            params,
            param_type_exprs: vec![Some(crate::parser::ast::TypeExpr::Str); arity],
            param_attributes: vec![Vec::new(); arity],
            defaults: vec![None; arity], return_type: PhpType::Str, declared_return: true,
            by_ref_return: false, ref_params: vec![false; arity], declared_params: vec![true; arity],
            variadic: None, deprecation: None, is_generator: false, decl_line: 0,
        };
        let mut function = super::function::lower_builtin_callable_body(
            module, &name, &signature, false, statements(suffix),
        );
        function.flags.is_internal = true;
        function.flags.is_synthetic = true;
        module.add_function(function);
    }
}
