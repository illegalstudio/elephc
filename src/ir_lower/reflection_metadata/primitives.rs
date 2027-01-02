//! Purpose:
//! Lowers the few reflection operations PHP source cannot express: raw slot access, static
//! slots without visibility checks, and allocation without a constructor.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls` for every call named with [`PREFIX`].
//!
//! Key details:
//! - Only generated accessors and the internal prelude spell these names; user source never
//!   reaches them because the prelude is the only internal-mode caller.
//! - Each maps to an existing EIR operation, so every target supports it already.

use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::parser::ast::{Expr, ExprKind};
use crate::reflection_prelude::PRIMITIVE_PREFIX as PREFIX;
use crate::types::PhpType;

/// Lowers a primitive call, or returns `None` for any other function name.
pub(in crate::ir_lower) fn lower_primitive(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let operation = name.trim_start_matches('\\').strip_prefix(PREFIX)?;
    let literal = |index: usize| match args.get(index).map(|arg| &arg.kind) {
        Some(ExprKind::StringLiteral(value)) => Some(value.as_str()),
        _ => None,
    };
    if operation == "alloc" {
        return Some(crate::ir_lower::expr::lower_allocation_without_constructor(ctx, args.first()?, expr));
    }
    if operation == "reference" {
        return Some(crate::ir_lower::expr::lower_array_reference_id(ctx, args, expr));
    }
    if operation == "from" {
        return Some(crate::ir_lower::expr::lower_call_from_line(ctx, args, expr));
    }
    if operation == "place" {
        return Some(crate::ir_lower::expr::lower_throwable_place(ctx, args, expr));
    }
    if operation == "blank" {
        return Some(crate::ir_lower::expr::lower_blank_allocation(ctx, args.first()?, expr));
    }
    if operation == "lazy_part" {
        return Some(crate::ir_lower::expr::lower_lazy_part(ctx, args, expr));
    }
    if operation == "lazy_word" {
        return Some(crate::ir_lower::expr::lower_lazy_word(ctx, args, expr));
    }
    let reader = match operation {
        "closure" => Some((crate::ir::CoreBuiltinOp::ClosurePart, PhpType::Mixed)),
        "coroutine" => Some((crate::ir::CoreBuiltinOp::CoroutinePart, PhpType::Mixed)),
        "trace" => Some((crate::ir::CoreBuiltinOp::CoroutineBacktrace, PhpType::Array(Box::new(PhpType::Mixed)))),
        _ => None,
    };
    if let Some((reader, returns)) = reader {
        return Some(crate::ir_lower::expr::lower_reflection_reader(ctx, reader, returns, args, expr));
    }
    crate::ir_lower::expr::lower_reflection_slot(ctx, operation, literal(0)?, literal(1)?, &args[2..], expr)
}
