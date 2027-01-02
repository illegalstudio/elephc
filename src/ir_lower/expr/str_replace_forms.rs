//! Purpose:
//! Routes the `str_replace()`/`str_ireplace()`/`strtr()` calls the native helpers cannot serve
//! to the helpers of `crate::str_replace_prelude`.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls::lower_function_call_unviewed()`.
//!
//! Key details:
//! - A call stays native only with three operands certain not to be arrays; an expression whose
//!   static type is a guess is routed.
//! - A subject that is not certain to be a scalar takes the `*_ANY` helper, whose result is
//!   `mixed`.

use crate::ir::{Immediate, Op};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::names::Name;
use crate::parser::ast::{BinOp, CastType, Expr, ExprKind, Stmt, StmtKind};
use crate::str_replace_prelude::{
    IREPLACE_ANY, IREPLACE_SPREAD, IREPLACE_STRING, REPLACE_ANY, REPLACE_SPREAD, REPLACE_STRING,
    STRTR_PAIRS, STRTR_SPREAD,
};
use crate::types::PhpType;

use super::function_calls::lower_function_call;
use super::merge_temps::materialized_expr_type_for_merge;

/// Lowers a routed `str_replace()` family call, or returns `None` to keep the native path.
pub(super) fn lower_str_replace_forms(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    // The helpers' own calls reach the native path with strings; routing them would recurse.
    if ctx.builder.function().name.starts_with("__elephc_str") {
        return None;
    }
    let builtin = name.trim_start_matches('\\').to_ascii_lowercase();
    if builtin == "strtr" {
        return lower_strtr_pairs(ctx, args, expr);
    }
    let (string_helper, any_helper, spread_helper) = match builtin.as_str() {
        "str_replace" => (REPLACE_STRING, REPLACE_ANY, REPLACE_SPREAD),
        "str_ireplace" => (IREPLACE_STRING, IREPLACE_ANY, IREPLACE_SPREAD),
        _ => return None,
    };
    // A program that never names the builtin has no helpers; its calls are compiler-built and
    // pass strings.
    if !ctx.functions.contains_key(string_helper) {
        return None;
    }
    let spread = args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)));
    let mut native_operands = true;
    let mut array_subject = false;
    let mut counted = args.len() > 3;
    for (position, arg) in args.iter().enumerate() {
        let (parameter, value) = match &arg.kind {
            ExprKind::NamedArg { name, value } => (name.as_str(), value.as_ref()),
            ExprKind::Spread(_) => continue,
            _ => (
                ["search", "replace", "subject", "count"].get(position).copied()?,
                arg,
            ),
        };
        if parameter == "count" {
            counted = true;
            continue;
        }
        if !provably_scalar(ctx, value) {
            native_operands = false;
            if parameter == "subject" {
                array_subject = true;
            }
        }
    }
    // Named arguments make the planner supply the `$count` default, which only a helper takes.
    let named = args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. }));
    if !spread && !counted && !named && native_operands {
        return None;
    }
    let helper = if spread && !counted {
        spread_helper
    } else if array_subject || spread {
        // A spread can hand over an array subject.
        any_helper
    } else {
        string_helper
    };
    Some(call_and_assign_count(ctx, helper, args, expr))
}

/// Calls a replacement helper, handing a variable or dynamic-property `$count` a temporary and
/// assigning it afterwards.
///
/// An ordinary assignment writes whatever storage the place has (a typed, `global`, `static` or
/// reference-shared variable), which binding it to the helper's `mixed &` parameter cannot.
/// A dynamic property's object and name are held where php binds them, at `$count`'s place in
/// source order, so neither a later argument nor the call can redirect the write.
fn call_and_assign_count(
    ctx: &mut LoweringContext<'_, '_>,
    helper: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let mut args = args.to_vec();
    let held = hold_dynamic_count_place(ctx, &mut args);
    let place = args.iter_mut().enumerate().find_map(|(position, arg)| {
        let value = if matches!(arg.kind, ExprKind::NamedArg { .. }) {
            match &mut arg.kind {
                ExprKind::NamedArg { name, value } if name == "count" => value.as_mut(),
                _ => return None,
            }
        } else if position == 3 {
            arg
        } else {
            return None;
        };
        matches!(
            value.kind,
            ExprKind::Variable(_) | ExprKind::DynamicPropertyAccess { .. }
        )
        .then_some(value)
    });
    let Some(place) = place else {
        return lower_function_call(ctx, &Name::unqualified(helper), &args, expr);
    };
    let temp = ctx.declare_hidden_temp(PhpType::Mixed);
    let read = Expr::new(ExprKind::Variable(temp.clone()), place.span);
    let target = std::mem::replace(place, read.clone());
    let span = target.span;
    let result = lower_function_call(ctx, &Name::unqualified(helper), &args, expr);
    let cast = |read: Expr| {
        Expr::new(ExprKind::Cast { target: CastType::Int, expr: Box::new(read) }, span)
    };
    let assign = match target.kind {
        // A variable this frame owns is boxed, as the checker typed it, and takes the cell.
        ExprKind::Variable(name) => {
            let owned = !ctx.is_ref_bound_local(&name)
                && !matches!(
                    ctx.local_kinds.get(&name),
                    Some(crate::ir::LocalKind::StaticLocal | crate::ir::LocalKind::GlobalAlias)
                );
            if owned && ctx.local_type(&name).codegen_repr() != PhpType::Int {
                ctx.set_local_type(&name, PhpType::Mixed);
                StmtKind::Assign { name, value: read }
            } else {
                StmtKind::Assign { name, value: cast(read) }
            }
        }
        ExprKind::DynamicPropertyAccess { object, property } => StmtKind::ExprStmt(Expr::new(
            ExprKind::Assignment {
                target: Box::new(Expr::new(
                    ExprKind::DynamicPropertyAccess { object, property },
                    span,
                )),
                value: Box::new(cast(read)),
                result_target: None,
                prelude: Vec::new(),
                conditional_value_temp: None,
            },
            span,
        )),
        _ => unreachable!("only variables and dynamic properties take the temporary"),
    };
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(assign, span));
    // Released here, not at function exit, so the held object's destructor runs on time.
    for name in held {
        // Zeroing rather than assigning null keeps the slot's type.
        let slot = ctx.local_slots[&name];
        ctx.release_stored_local_value(&name, slot, Some(expr.span));
        ctx.emit_void(
            Op::ZeroLocalSlot,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::ZeroLocalSlot.default_effects(),
            Some(expr.span),
        );
    }
    result
}

/// Evaluates a dynamic-property `$count`'s object and name variables at its place in source
/// order, and the arguments before it first when one of them can run code. Rewrites `args` to read
/// the temporaries and returns their names.
fn hold_dynamic_count_place(
    ctx: &mut LoweringContext<'_, '_>,
    args: &mut [Expr],
) -> Vec<String> {
    let is_count = |(position, arg): (usize, &Expr)| match &arg.kind {
        ExprKind::NamedArg { name, value } => {
            (name == "count" && matches!(value.kind, ExprKind::DynamicPropertyAccess { .. }))
                .then_some(position)
        }
        ExprKind::DynamicPropertyAccess { .. } => (position == 3).then_some(position),
        _ => None,
    };
    let Some(count) = args.iter().enumerate().find_map(is_count) else {
        return Vec::new();
    };
    let mut held = Vec::new();
    let runs_code = args[..count].iter().any(|arg| {
        let value = match &arg.kind {
            ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => value.as_ref(),
            _ => arg,
        };
        !reads_only(value)
    });
    if runs_code {
        for arg in &mut args[..count] {
            match &mut arg.kind {
                ExprKind::NamedArg { value, .. } => hold(ctx, value, &mut held),
                // The spread itself stays, over the held array.
                ExprKind::Spread(value) => hold(ctx, value, &mut held),
                _ => hold(ctx, arg, &mut held),
            }
        }
    }
    let place = match &mut args[count].kind {
        ExprKind::NamedArg { value, .. } => value.as_mut(),
        _ => &mut args[count],
    };
    if let ExprKind::DynamicPropertyAccess { object, property } = &mut place.kind {
        for part in [object, property] {
            if matches!(part.kind, ExprKind::Variable(_)) {
                hold(ctx, part, &mut held);
            }
        }
    }
    held
}

/// Returns whether evaluating `expr` only reads values: no call, assignment or other effect.
fn reads_only(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null => true,
        ExprKind::ArrayLiteral(items) => items.iter().all(reads_only),
        ExprKind::ArrayLiteralAssoc(pairs) => {
            pairs.iter().all(|(key, value)| reads_only(key) && reads_only(value))
        }
        _ => false,
    }
}

/// Evaluates `expr` into a fresh local of the value's own type and rewrites it to read that local.
fn hold(ctx: &mut LoweringContext<'_, '_>, expr: &mut Expr, held: &mut Vec<String>) {
    let span = expr.span;
    let value = crate::ir_lower::expr::lower_expr(ctx, expr);
    let ty = ctx.builder.value_php_type(value.value);
    let name = ctx.declare_synthetic_php_local(ty.clone());
    crate::ir_lower::expr::store_value_into_temp(ctx, &name, ty, value, span);
    *expr = Expr::new(ExprKind::Variable(name.clone()), span);
    held.push(name);
}

/// Returns whether the static type of `value` is reliable before lowering it.
///
/// Builtin calls (judged by [`provably_scalar`] from their declaration) and `yield` are excluded: their syntactic type is only a guess
/// (`json_decode()` can answer an array, `yield` receives anything).
fn has_reliable_type(ctx: &LoweringContext<'_, '_>, value: &Expr) -> bool {
    match &value.kind {
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::PropertyAccess { .. }
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::StaticMethodCall { .. }
        | ExprKind::ConstRef(_)
        | ExprKind::ClassConstant { .. }
        | ExprKind::BinaryOp { op: BinOp::Concat, .. }
        | ExprKind::Cast { .. } => true,
        ExprKind::FunctionCall { name, .. } => {
            ctx.functions.contains_key(name.as_str().trim_start_matches('\\'))
        }
        _ => false,
    }
}

/// Returns whether `value` is certain to be a scalar, which the native helper can read; arrays
/// and objects are converted by the prelude helpers.
fn provably_scalar(ctx: &mut LoweringContext<'_, '_>, value: &Expr) -> bool {
    // A builtin's declared scalar return holds at run time, unlike the syntactic guess
    // (`json_encode()` is declared `string|false`).
    if let ExprKind::FunctionCall { name, .. } = &value.kind {
        let name = name.as_str().trim_start_matches('\\');
        if !ctx.functions.contains_key(name) {
            return crate::types::signatures::builtin_call_sig(name).is_some_and(|sig| {
                matches!(
                    sig.return_type,
                    PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool
                )
            });
        }
    }
    has_reliable_type(ctx, value)
        && matches!(
            materialized_expr_type_for_merge(ctx, value).codegen_repr(),
            PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Void
        )
}

/// Returns whether `from` is certain to be an array holding only strings.
fn provably_string_pairs(ctx: &mut LoweringContext<'_, '_>, from: &Expr) -> bool {
    let is_string = |ctx: &mut LoweringContext<'_, '_>, value: &Expr| {
        has_reliable_type(ctx, value)
            && materialized_expr_type_for_merge(ctx, value).codegen_repr() == PhpType::Str
    };
    match &from.kind {
        ExprKind::ArrayLiteral(items) => items.iter().all(|item| is_string(ctx, item)),
        ExprKind::ArrayLiteralAssoc(pairs) => {
            pairs.iter().all(|(_, value)| is_string(ctx, value))
        }
        _ if has_reliable_type(ctx, from) => {
            match materialized_expr_type_for_merge(ctx, from).codegen_repr() {
                PhpType::Array(value) | PhpType::AssocArray { value, .. } => {
                    matches!(value.codegen_repr(), PhpType::Str | PhpType::Never)
                }
                // A string `$from` is refused by the checker in this form.
                _ => false,
            }
        }
        _ => false,
    }
}

/// Routes a two-argument `strtr()` whose pair values are not statically strings to the helper,
/// or returns `None` to keep the native path.
fn lower_strtr_pairs(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    // The helper's own call reaches the native pair path through a string-valued array, which
    // must not be routed back.
    if !ctx.functions.contains_key(STRTR_PAIRS) {
        return None;
    }
    // A literal string-keyed spread is the named call it spells.
    let args = crate::types::call_args::expand_static_assoc_spread_args(args);
    if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        return Some(lower_function_call(ctx, &Name::unqualified(STRTR_SPREAD), &args, expr));
    }
    if args.len() != 2 {
        return None;
    }
    let from = args
        .iter()
        .find_map(|arg| match &arg.kind {
            ExprKind::NamedArg { name, value } => (name == "from").then_some(value.as_ref()),
            _ => None,
        })
        .unwrap_or(match &args[1].kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => &args[1],
        });
    let needs_conversion = !provably_string_pairs(ctx, from);
    needs_conversion
        .then(|| lower_function_call(ctx, &Name::unqualified(STRTR_PAIRS), &args, expr))
}
