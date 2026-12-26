//! Purpose:
//! Composes `array_unique()`, `array_pad()` and `array_fill_keys()` for a local holding an exact
//! PHP `array`, whose boxed storage may be a list or a hash. Their runtimes read neither boxed
//! elements by value nor string keys.
//!
//! Called from:
//! - `function_calls::lower_function_call_unviewed` and `callable_resolution`.
//!
//! Key details:
//! - The home files select these through `BuiltinArgumentLowering::ExactArrayLocal`.
//! - Arguments are evaluated once, in source order, into generated locals and bound to
//!   parameters by the shared planner. Lengths are checked once all are evaluated.
//! - Generated locals are published to the unwinder while they are live, so an error caught in
//!   the same function releases them before its `catch` runs. The records retire in LIFO order.
//! - The result is an exact `array`, the type the builtins' `check` hooks file for this shape
//!   (`checker::builtins::is_exact_array_local`).
//! - Other argument shapes (a run-time spread, a non-local array) keep the ordinary lowering.

use super::exact_array_builtins::{
    argument_value, assign_local, bind_temp, binary, boxes_exact_array, call, cast, release_slot,
};
use super::*;
use crate::builtins::semantics::{BuiltinArgumentLowering, ExactArrayOp};
use crate::parser::ast::CastType;
use crate::types::call_args::PlannedRegularArg;

/// The largest `array_pad()` length PHP accepts, in either direction. The list runtime's guard
/// (`codegen::lower_inst::builtins::arrays::slice_splice`) uses the same bound and message.
const PAD_MAX_LENGTH: i64 = 1_073_741_824;

/// PHP's `ValueError` message for a length past [`PAD_MAX_LENGTH`].
const PAD_TOO_LONG: &str =
    "array_pad(): Argument #2 ($length) must not exceed the maximum allowed array size";

/// The start of PHP's `TypeError` message for a length that is not an integer.
const PAD_LENGTH_TYPE: &str = "array_pad(): Argument #2 ($length) must be of type int, ";

/// Lowers one of the composed builtins, or returns `None` for any other call.
pub(super) fn lower_composed_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let canonical = php_symbol_key(name.trim_start_matches('\\'));
    let lowering = crate::builtins::registry::lookup(&canonical)?.spec.semantics.argument_lowering;
    let BuiltinArgumentLowering::ExactArrayLocal(op) = lowering else {
        return None;
    };
    if ctx.functions.contains_key(name) {
        return None;
    }
    let (sources, parameters) = bind_arguments(ctx, &canonical, args, expr.span)?;
    let ExprKind::Variable(source) = &sources[*parameters.first()?].kind else {
        return None;
    };
    let source_ty = ctx.local_type(source);
    let arity = match op {
        ExactArrayOp::Unique => 1,
        ExactArrayOp::FillKeys => 2,
        ExactArrayOp::Pad => 3,
    };
    if parameters.len() != arity || !(source_ty.is_php_array() || boxes_exact_array(&source_ty)) {
        return None;
    }
    let span = sources[parameters[0]].span;
    // Published first, because the result outlives every other generated local.
    let out = ctx.declare_synthetic_php_local(PhpType::php_array());
    publish(ctx, &out, &PhpType::php_array(), expr.span);
    let mut temps: Vec<(String, PhpType)> = Vec::new();
    // A later argument may assign the source variable, so every value is captured in turn.
    let values: Vec<Expr> =
        sources.iter().map(|source| bind_published_temp(ctx, source, &mut temps)).collect();
    let array = &values[parameters[0]];
    match op {
        ExactArrayOp::Unique => unique(ctx, array, &out, &mut temps, span),
        ExactArrayOp::FillKeys => {
            fill_keys(ctx, array, &values[parameters[1]], &out, &mut temps, span);
        }
        ExactArrayOp::Pad => {
            let length = bind_length(ctx, &values[parameters[1]], &mut temps);
            pad(ctx, array, &length, &values[parameters[2]], &out, &mut temps, span);
        }
    }
    for (temp, ty) in temps.into_iter().rev() {
        retire(ctx, &temp, ty, expr.span);
    }
    let result = ctx.load_local(&out, Some(expr.span));
    let result = crate::ir_lower::ownership::acquire_if_refcounted(ctx, result, Some(expr.span));
    retire(ctx, &out, PhpType::php_array(), expr.span);
    Some(result)
}

/// Resolves names and literal spreads through the shared planner.
///
/// Returns the argument values in source order and, for each parameter, the index of its value.
/// `None` when an argument is only known at run time or does not bind, which the ordinary path
/// handles or reports.
fn bind_arguments(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    span: Span,
) -> Option<(Vec<Expr>, Vec<usize>)> {
    let sig = call_signature(ctx, name, false)?;
    let plan = crate::types::call_args::plan_call_args(&sig, args, span, false, false).ok()?;
    let positional = plan.first_named_pos.is_none();
    let sources = crate::types::call_args::expand_planned_positional_spreads(&plan.source_args)
        .unwrap_or(plan.source_args);
    if sources.iter().any(is_spread_arg) {
        return None;
    }
    let parameters = if positional {
        (0..sources.len()).collect()
    } else {
        let mut parameters = Vec::new();
        for planned in &plan.regular_args {
            match planned {
                PlannedRegularArg::Source { source_index, .. } => parameters.push(*source_index),
                PlannedRegularArg::Default(_) => {}
                PlannedRegularArg::SpreadElement { .. } => return None,
            }
        }
        parameters
    };
    Some((sources.iter().map(|source| argument_value(source).clone()).collect(), parameters))
}

/// Binds `array_pad()`'s length to its `int` parameter under the file's `strict_types` mode.
///
/// A value PHP refuses raises its `TypeError`. In coercive mode `null` is zero, as for the other
/// builtins compiled here, which do not report PHP's deprecation either.
fn bind_length(
    ctx: &mut LoweringContext<'_, '_>,
    value: &Expr,
    temps: &mut Vec<(String, PhpType)>,
) -> Expr {
    let span = value.span;
    if matches!(&value.kind, ExprKind::Variable(name) if ctx.local_type(name) == PhpType::Int) {
        return value.clone();
    }
    let boxed = declare_temp(ctx, PhpType::Mixed, temps, span);
    assign_local(ctx, &boxed, PhpType::Mixed, value);
    if !crate::source::current_strict_types() {
        let is_null = call("is_null", vec![variable(&boxed, span)], span);
        let zero = assign(&boxed, Expr::new(ExprKind::IntLiteral(0), span), span);
        crate::ir_lower::stmt::lower_stmt(ctx, &branch(is_null, vec![zero], None, span));
    }
    let checked = ctx.load_local(&boxed, Some(span));
    let converted = scalar_param_guards::emit_scalar_guard(
        ctx, checked, &PhpType::Int, PAD_LENGTH_TYPE, " given", span,
        scalar_param_guards::ScalarGuardEmit {
            release_on_refusal: false,
            also_release: Vec::new(),
            diagnostic_span: span,
            complete: false,
            dispatch_receiver: None,
        },
    )
    .expect("an int guard yields the converted length");
    let length = declare_temp(ctx, PhpType::Int, temps, span);
    ctx.store_local(&length, converted, PhpType::Int, Some(span));
    variable(&length, span)
}

/// Keeps the first element, with its key, of every group whose string forms are equal.
fn unique(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    out: &str,
    temps: &mut Vec<(String, PhpType)>,
    span: Span,
) {
    let empty = Expr::new(ExprKind::ArrayLiteral(Vec::new()), span);
    assign_local(ctx, out, PhpType::php_array(), &empty);
    let seen = declare_temp(ctx, PhpType::php_array(), temps, span);
    assign_local(ctx, &seen, PhpType::php_array(), &empty);
    let key = declare_temp(ctx, PhpType::Mixed, temps, span);
    let value = declare_temp(ctx, PhpType::Mixed, temps, span);
    let text = declare_temp(ctx, PhpType::Str, temps, span);
    let is_new = Expr::new(ExprKind::Not(Box::new(call(
        "array_key_exists", vec![variable(&text, span), variable(&seen, span)], span,
    ))), span);
    let body = vec![
        assign(&text, cast(CastType::String, variable(&value, span), span), span),
        branch(
            is_new,
            vec![
                assign_element(
                    &seen, variable(&text, span), Expr::new(ExprKind::BoolLiteral(true), span), span,
                ),
                assign_element(out, variable(&key, span), variable(&value, span), span),
            ],
            None,
            span,
        ),
    ];
    // PHP returns fewer than two elements as they are, without converting them to strings.
    let several = binary(
        BinOp::Gt, call("count", vec![array.clone()], span),
        Expr::new(ExprKind::IntLiteral(1), span), span,
    );
    let compare = branch(
        several,
        vec![for_each(array, Some(key), value, body, span)],
        Some(vec![assign(out, array.clone(), span)]),
        span,
    );
    crate::ir_lower::stmt::lower_stmt(ctx, &compare);
}

/// Maps every element, as an integer or string key, to `value`.
fn fill_keys(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    value: &Expr,
    out: &str,
    temps: &mut Vec<(String, PhpType)>,
    span: Span,
) {
    assign_local(ctx, out, PhpType::php_array(), &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span));
    let key = declare_temp(ctx, PhpType::Mixed, temps, span);
    // PHP converts every key that is not an integer to a string: `1.5` is "1.5" and `true` is "1".
    let text = cast(CastType::String, variable(&key, span), span);
    let body = vec![branch(
        call("is_int", vec![variable(&key, span)], span),
        vec![assign_element(out, variable(&key, span), value.clone(), span)],
        Some(vec![assign_element(out, text, value.clone(), span)]),
        span,
    )];
    crate::ir_lower::stmt::lower_stmt(ctx, &for_each(array, None, key, body, span));
}

/// Adds copies of `value` after the elements, or before them for a negative `length`.
///
/// An array that is already long enough is returned with its keys; padding renumbers the
/// integer ones, which is what `array_merge()` does.
fn pad(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    length: &Expr,
    value: &Expr,
    out: &str,
    temps: &mut Vec<(String, PhpType)>,
    span: Span,
) {
    let int = |value: i64| Expr::new(ExprKind::IntLiteral(value), span);
    let too_long = binary(
        BinOp::Or,
        binary(BinOp::Gt, length.clone(), int(PAD_MAX_LENGTH), span),
        binary(BinOp::Lt, length.clone(), int(-PAD_MAX_LENGTH), span),
        span,
    );
    let error = Expr::new(ExprKind::NewObject {
        class_name: Name::unqualified("ValueError"),
        args: vec![Expr::new(ExprKind::StringLiteral(PAD_TOO_LONG.to_string()), span)],
    }, span);
    let reject = branch(too_long, vec![Stmt::new(StmtKind::Throw(error), span)], None, span);
    crate::ir_lower::stmt::lower_stmt(ctx, &reject);
    let missing = declare_temp(ctx, PhpType::Int, temps, span);
    let count = call("count", vec![array.clone()], span);
    let size = call("abs", vec![length.clone()], span);
    assign_local(ctx, &missing, PhpType::Int,
        &cast(CastType::Int, binary(BinOp::Sub, size, count, span), span));
    let left = declare_temp(ctx, PhpType::Int, temps, span);
    assign_local(ctx, &left, PhpType::Int, &variable(&missing, span));
    let fill = declare_temp(ctx, PhpType::php_array(), temps, span);
    assign_local(ctx, &fill, PhpType::php_array(), &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span));
    let next = cast(CastType::Int, binary(BinOp::Sub, variable(&left, span), int(1), span), span);
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::While {
        condition: binary(BinOp::Gt, variable(&left, span), int(0), span),
        body: vec![
            Stmt::new(StmtKind::ArrayPush { array: fill.clone(), value: value.clone() }, span),
            assign(&left, next, span),
        ],
    }, span));
    let fill = variable(&fill, span);
    // Statements, not a ternary: a merge of arms has no checker type to take here.
    let merge = |first: &Expr, second: &Expr| {
        assign(out, call("array_merge", vec![first.clone(), second.clone()], span), span)
    };
    assign_local(ctx, out, PhpType::php_array(), array);
    let side = branch(
        binary(BinOp::Lt, length.clone(), int(0), span),
        vec![merge(&fill, array)],
        Some(vec![merge(array, &fill)]),
        span,
    );
    let padded = branch(
        binary(BinOp::Gt, variable(&missing, span), int(0), span), vec![side], None, span,
    );
    crate::ir_lower::stmt::lower_stmt(ctx, &padded);
}

/// Makes a generated local's value visible to the unwinder until `retire` is called for it.
fn publish(ctx: &mut LoweringContext<'_, '_>, name: &str, ty: &PhpType, span: Span) {
    if Ownership::php_type_needs_lifetime_tracking(ty) {
        let slot = ctx.local_slots[name];
        register_owned_call_operand(ctx, slot, span);
    }
}

/// Withdraws the most recent live `publish` and releases the local it covered.
fn retire(ctx: &mut LoweringContext<'_, '_>, name: &str, ty: PhpType, span: Span) {
    if Ownership::php_type_needs_lifetime_tracking(&ty) {
        let slot = ctx.local_slots[name];
        unregister_owned_call_operand(ctx, slot, span);
    }
    release_slot(ctx, name, ty, span);
}

/// Evaluates `source` into a published local recorded in `temps` and returns a read of it.
fn bind_published_temp(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
    temps: &mut Vec<(String, PhpType)>,
) -> Expr {
    let read = bind_temp(ctx, source, temps);
    let (name, ty) = temps.last().expect("bind_temp records the local it declares");
    publish(ctx, name, ty, source.span);
    read
}

/// Declares a published local that the caller retires with `temps`.
fn declare_temp(
    ctx: &mut LoweringContext<'_, '_>,
    ty: PhpType,
    temps: &mut Vec<(String, PhpType)>,
    span: Span,
) -> String {
    let name = ctx.declare_synthetic_php_local(ty.clone());
    publish(ctx, &name, &ty, span);
    temps.push((name.clone(), ty));
    name
}

/// Builds a by-value `foreach` over `array`.
fn for_each(
    array: &Expr,
    key_var: Option<String>,
    value_var: String,
    body: Vec<Stmt>,
    span: Span,
) -> Stmt {
    Stmt::new(StmtKind::Foreach {
        array: array.clone(), key_var, value_var, value_by_ref: false, body,
    }, span)
}

/// Builds a read of the local `name`.
fn variable(name: &str, span: Span) -> Expr {
    Expr::new(ExprKind::Variable(name.to_string()), span)
}

/// Builds `if (condition) { then_body } else { else_body }`.
fn branch(
    condition: Expr,
    then_body: Vec<Stmt>,
    else_body: Option<Vec<Stmt>>,
    span: Span,
) -> Stmt {
    Stmt::new(
        StmtKind::If { condition, then_body, elseif_clauses: Vec::new(), else_body }, span,
    )
}

/// Builds `$name = value;`.
fn assign(name: &str, value: Expr, span: Span) -> Stmt {
    Stmt::new(StmtKind::Assign { name: name.to_string(), value }, span)
}

/// Builds `$array[index] = value;`.
fn assign_element(array: &str, index: Expr, value: Expr, span: Span) -> Stmt {
    Stmt::new(StmtKind::ArrayAssign { array: array.to_string(), index, value }, span)
}
