//! Purpose:
//! Lowers `array_merge()` calls that do not pass exactly two plain arrays.
//!
//! Called from:
//! - `super::function_calls::lower_function_call()` before the builtin fast paths.
//!
//! Key details:
//! - The backend merges two operands. Every other shape first collects its operands, in source
//!   order, into one list, then merges them one at a time into a boxed PHP array.

use crate::parser::ast::BinOp;

use super::*;

/// Returns whether `arg` evidently holds a boolean or an object, which the two-array lowering
/// cannot refuse itself.
fn is_bool_or_object(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::BoolLiteral(_) | ExprKind::NewObject { .. } => true,
        ExprKind::Variable(name) => {
            matches!(ctx.local_type(name), PhpType::Bool | PhpType::False | PhpType::Object(_))
        }
        _ => false,
    }
}

/// Lowers a zero-, one-, many-argument or unpacking `array_merge()` call.
///
/// Returns `None` for two operands that may both be arrays and for any other function.
pub(super) fn lower_variadic_array_merge(
    ctx: &mut LoweringContext<'_, '_>, name: &str, args: &[Expr], expr: &Expr,
) -> Option<LoweredValue> {
    let unpacks = args.iter().any(is_spread_arg);
    if php_symbol_key(name.trim_start_matches('\\')) != "array_merge"
        || ctx.functions.contains_key(name)
        || args.len() == 2 && !unpacks && !args.iter().any(|arg| is_bool_or_object(ctx, arg))
    {
        return None;
    }
    let span = expr.span;
    let read = |local: &str| Expr::new(ExprKind::Variable(local.to_string()), span);
    let empty = Expr::new(ExprKind::ArrayLiteral(Vec::new()), span);
    let result = ctx.declare_synthetic_php_local(PhpType::php_array());
    let value = lower_expr(ctx, &empty);
    super::merge_temps::store_value_into_temp(ctx, &result, PhpType::php_array(), value, span);
    // PHP evaluates every argument before the function runs, so bind them all first.
    let mut operands = Vec::with_capacity(args.len());
    for arg in args {
        let (source, unpacked) = match &arg.kind {
            ExprKind::Spread(source) => (source.as_ref(), true),
            _ => (arg, false),
        };
        let value = lower_expr(ctx, source);
        let ty = normalize_value_php_type(ctx.builder.value_php_type(value.value));
        let local = ctx.declare_synthetic_php_local(ty.clone());
        ctx.store_local(&local, value, ty, Some(span));
        if unpacked {
            refuse_non_iterable(ctx, &read(&local), span);
        }
        operands.push((local, unpacked));
    }
    // PHP unpacks every source before the call, refusing string keys, so collect the arguments
    // into one list first and merge them from there.
    let list = ctx.declare_synthetic_php_local(PhpType::php_array());
    let value = lower_expr(ctx, &empty);
    super::merge_temps::store_value_into_temp(ctx, &list, PhpType::php_array(), value, span);
    let push = |operand: &str| {
        Stmt::new(StmtKind::ArrayPush { array: list.clone(), value: read(operand) }, span)
    };
    for (local, unpacked) in &operands {
        if *unpacked {
            let key = ctx.declare_synthetic_php_local(PhpType::Mixed);
            let item = ctx.declare_synthetic_php_local(PhpType::Mixed);
            crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::Foreach {
                array: read(local),
                key_var: Some(key.clone()),
                value_var: item.clone(),
                value_by_ref: false,
                body: vec![refuse_string_key(&read(&key), span), push(&item)],
            }, span));
            release_local(ctx, &key, span);
            release_local(ctx, &item, span);
        } else {
            crate::ir_lower::stmt::lower_stmt(ctx, &push(local));
        }
        release_local(ctx, local, span);
    }
    let item = ctx.declare_synthetic_php_local(PhpType::Mixed);
    // The two-operand merge cannot know an argument's position, so check each one here.
    let position = ctx.declare_synthetic_php_local(PhpType::Int);
    let zero = lower_expr(ctx, &Expr::new(ExprKind::IntLiteral(0), span));
    ctx.store_local(&position, zero, PhpType::Int, Some(span));
    let merge = Expr::new(ExprKind::FunctionCall {
        name: Name::from("array_merge"),
        args: vec![read(&result), read(&item)],
    }, span);
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::Foreach {
        array: read(&list),
        key_var: None,
        value_var: item.clone(),
        value_by_ref: false,
        body: vec![
            Stmt::new(StmtKind::ExprStmt(Expr::new(
                ExprKind::PreIncrement(position.clone()), span,
            )), span),
            refuse_non_array(&read(&item), &read(&position), span),
            Stmt::new(StmtKind::Assign { name: result.clone(), value: merge }, span),
        ],
    }, span));
    release_local(ctx, &item, span);
    release_local(ctx, &position, span);
    release_local(ctx, &list, span);
    Some(super::merge_temps::take_owned_temp(ctx, &result, span))
}

/// Releases a generated local once its value is no longer read.
fn release_local(ctx: &mut LoweringContext<'_, '_>, name: &str, span: Span) {
    let ty = ctx.local_type(name);
    let slot = ctx.declare_local(name, ty);
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
}

/// Builds the statement throwing PHP's `ArgumentCountError` for a string key in an unpacked
/// source, which PHP passes as a named argument `array_merge()` does not take.
fn refuse_string_key(key: &Expr, span: Span) -> Stmt {
    let is_string = Expr::new(ExprKind::FunctionCall {
        name: Name::from("is_string"),
        args: vec![key.clone()],
    }, span);
    let message = "array_merge() does not accept unknown named parameters".to_string();
    throw_if(is_string, "ArgumentCountError",
        Expr::new(ExprKind::StringLiteral(message), span), span)
}

/// Builds the expression naming a non-array value the way PHP's argument `TypeError` does.
fn given_type_name(value: &Expr, span: Span) -> Expr {
    let call = |name: &str| {
        Expr::new(ExprKind::FunctionCall { name: Name::from(name), args: vec![value.clone()] }, span)
    };
    let text = |text: &str| Expr::new(ExprKind::StringLiteral(text.to_string()), span);
    let pick = |condition: Expr, then_expr: Expr, else_expr: Expr| {
        Expr::new(ExprKind::Ternary {
            condition: Box::new(condition),
            then_expr: Box::new(then_expr),
            else_expr: Box::new(else_expr),
        }, span)
    };
    let boolean = pick(value.clone(), text("true"), text("false"));
    [("is_int", text("int")), ("is_string", text("string")), ("is_float", text("float")),
        ("is_null", text("null")), ("is_bool", boolean), ("is_object", call("get_class"))]
        .into_iter()
        .rev()
        .fold(text("resource"), |otherwise, (test, name)| pick(call(test), name, otherwise))
}

/// Builds the statement throwing PHP's `TypeError` for an operand that is not an array, naming
/// its position and type.
fn refuse_non_array(value: &Expr, position: &Expr, span: Span) -> Stmt {
    let call = |name: &str, value: &Expr| {
        Expr::new(ExprKind::FunctionCall { name: Name::from(name), args: vec![value.clone()] }, span)
    };
    let text = |text: &str| Expr::new(ExprKind::StringLiteral(text.to_string()), span);
    let concat = |left: Expr, right: Expr| {
        Expr::new(ExprKind::BinaryOp {
            left: Box::new(left), op: BinOp::Concat, right: Box::new(right),
        }, span)
    };
    let message = [
        position.clone(),
        text(" must be of type array, "),
        given_type_name(value, span),
        text(" given"),
    ]
    .into_iter()
    .fold(text("array_merge(): Argument #"), concat);
    let not_array = Expr::new(ExprKind::Not(Box::new(call("is_array", value))), span);
    throw_if(not_array, "TypeError", message, span)
}

/// Builds `if (condition) throw new Class(message);`.
fn throw_if(condition: Expr, class: &str, message: Expr, span: Span) -> Stmt {
    let error = Expr::new(ExprKind::NewObject {
        class_name: Name::from(class),
        args: vec![message],
    }, span);
    Stmt::new(StmtKind::If {
        condition,
        then_body: vec![Stmt::new(StmtKind::Throw(error), span)],
        elseif_clauses: Vec::new(),
        else_body: None,
    }, span)
}

/// Throws PHP's `Error` when the value being unpacked is neither an array nor Traversable.
fn refuse_non_iterable(ctx: &mut LoweringContext<'_, '_>, value: &Expr, span: Span) {
    let is_iterable = Expr::new(ExprKind::FunctionCall {
        name: Name::from("is_iterable"),
        args: vec![value.clone()],
    }, span);
    let message = "Only arrays and Traversables can be unpacked".to_string();
    let refusal = throw_if(Expr::new(ExprKind::Not(Box::new(is_iterable)), span), "Error",
        Expr::new(ExprKind::StringLiteral(message), span), span);
    crate::ir_lower::stmt::lower_stmt(ctx, &refusal);
}
