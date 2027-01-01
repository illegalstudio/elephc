//! Purpose:
//! Runs a by-reference builtin on an alias of a boxed `--web` superglobal (`$x = &$_GET;
//! sort($x)`).
//!
//! Called from:
//! - `lower_builtin_ref_place_call` in the parent module.
//!
//! Key details:
//! - The alias names the superglobal's boxed cell, while array builtins work on the hash
//!   itself: the value is taken into a local of the superglobal's layout, and assigned back
//!   through the alias, which the superglobal and every other alias of it then read.

use crate::ir_lower::context::LoweringContext;
use crate::names::Name;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType};

use super::super::{lower_expr, LoweredValue};

/// Lowers the call through temporaries when a by-reference argument is such an alias.
pub(super) fn lower_superglobal_alias_ref_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    sig: &FunctionSig,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let mut call_args = args.to_vec();
    let mut writebacks = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        let Some(place) = super::ref_param_place(sig, index, arg) else {
            continue;
        };
        let ExprKind::Variable(alias) = &place.kind else {
            continue;
        };
        if !ctx.superglobal_aliases.contains(alias)
            || ctx.local_type(alias).codegen_repr() != PhpType::Mixed
        {
            continue;
        }
        let ty = crate::superglobals::superglobal_type();
        let read = lower_expr(ctx, place);
        let value = super::lower_place_writeback_value(ctx, read, &ty, place.span);
        let temp = ctx.declare_synthetic_php_local(ty.clone());
        ctx.store_local(&temp, value, ty.clone(), Some(place.span));
        let variable = Expr::new(ExprKind::Variable(temp.clone()), place.span);
        call_args[index] = super::renamed_argument(arg, variable);
        writebacks.push((alias.clone(), temp, ty, place.span));
    }
    if writebacks.is_empty() {
        return None;
    }
    let call = Expr::new(
        ExprKind::FunctionCall {
            name: name.clone(),
            args: call_args,
        },
        expr.span,
    );
    let result = lower_expr(ctx, &call);
    for (alias, temp, ty, span) in writebacks {
        let value = Expr::new(ExprKind::Variable(temp.clone()), span);
        super::write_place_back(ctx, &Expr::new(ExprKind::Variable(alias), span), &value);
        super::release_plan_local(ctx, &temp, &ty, span);
    }
    Some(result)
}
