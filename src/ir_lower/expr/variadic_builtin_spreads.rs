//! Purpose:
//! Lowers a call that unpacks a run-time array into a builtin whose variadic the backend takes
//! as separate operands (`var_dump(...$a)`, `printf($f, ...$a)`), whose count is only known at
//! run time.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls::lower_function_call`, before the generic builtin
//!   argument lowering, which would pass the unpacked tail as one array operand.
//!
//! Key details:
//! - Every argument is evaluated once and bound in source order as php-src's SEND_UNPACK binds
//!   it: a string key naming the first parameter binds it, any other string key is an unknown
//!   named argument (refused at the call), and a repeated name, or a positional value after a
//!   named one in the same unpack, throws at once.
//! - `var_dump`/`debug_zval_dump` print each value in turn, which is what one call prints;
//!   `printf`/`sprintf` format through `vprintf`/`vsprintf` with the values after the format,
//!   whose errors are the shared runtime formatter's.
//! - Every hidden slot is a published call operand, so a throw releases what it holds.
//! - Literal unpacks keep the static expansion; named arguments and `Traversable` sources keep
//!   the generic path (which refuses the latter).

use super::*;

/// The builtins rewritten here and the count of required leading parameters of each.
const PACKED_VARIADIC_BUILTINS: &[(&str, usize)] = &[
    ("var_dump", 1),
    ("debug_zval_dump", 1),
    ("printf", 1),
    ("sprintf", 1),
];

/// Lowers `canonical(...)` over a packed argument list when it unpacks a run-time source into
/// one of [`PACKED_VARIADIC_BUILTINS`]; `None` leaves every other call to the generic path.
pub(super) fn lower_variadic_builtin_spread(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let key = php_symbol_key(canonical.trim_start_matches('\\'));
    let &(name, required) = PACKED_VARIADIC_BUILTINS.iter().find(|(name, _)| *name == key)?;
    if ctx.functions.contains_key(canonical) || ctx.extern_functions.contains_key(canonical) {
        return None;
    }
    let runtime_spread = args.iter().any(|arg| matches!(&arg.kind, ExprKind::Spread(source)
        if !matches!(source.kind, ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_))));
    // The packed literal cannot unpack a `Traversable`; the generic path reports it.
    if !runtime_spread
        || args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. }))
        || super::dynamic_spreads::has_traversable_spread(ctx, args)
    {
        return None;
    }
    let span = expr.span;
    let var = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let int = |value: i64| Expr::new(ExprKind::IntLiteral(value), span);
    let boolean = |value: bool| Expr::new(ExprKind::BoolLiteral(value), span);
    let text = |text: &str| Expr::new(ExprKind::StringLiteral(text.to_string()), span);
    let call = |name: &str, args: Vec<Expr>| Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified(name), args,
    }, span);
    let binary = |left: Expr, op: BinOp, right: Expr| Expr::new(ExprKind::BinaryOp {
        left: Box::new(left), op, right: Box::new(right),
    }, span);
    let concat = |parts: Vec<Expr>| parts.into_iter()
        .reduce(|left, right| binary(left, BinOp::Concat, right))
        .expect("a message has parts");
    let throw = |class: &str, message: Expr| Stmt::new(StmtKind::Throw(Expr::new(ExprKind::NewObject {
        class_name: Name::unqualified(class),
        args: vec![message],
    }, span)), span);
    let when = |condition: Expr, then_body: Vec<Stmt>, else_body: Option<Vec<Stmt>>| Stmt::new(StmtKind::If {
        condition, then_body, elseif_clauses: Vec::new(), else_body,
    }, span);
    let assign = |name: &str, value: Expr| Stmt::new(StmtKind::Assign {
        name: name.to_string(), value,
    }, span);

    // The first parameter (`$value` / `$format`) and the values after it, bound as php-src's
    // SEND_UNPACK binds them; every slot is published so a throw releases what it holds.
    let first_name = if matches!(name, "var_dump" | "debug_zval_dump") { "value" } else { "format" };
    let first = declare(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span));
    let rest = declare(ctx, PhpType::Array(Box::new(PhpType::Mixed)), &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span));
    let positional = declare(ctx, PhpType::Int, &int(0));
    let unpack_named = declare(ctx, PhpType::Bool, &boolean(false));
    let extra_named = declare(ctx, PhpType::Bool, &boolean(false));
    // The unknown names seen so far, each wrapped in NUL bytes, for the overwrite check.
    let names = declare(ctx, PhpType::Str, &text(""));
    let key_slot = declare(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span));
    let value_slot = declare(ctx, PhpType::Mixed, &Expr::new(ExprKind::Null, span));
    let bind_positional = vec![
        when(binary(var(&positional), BinOp::Eq, int(0)),
            vec![assign(&first, var(&value_slot))],
            Some(vec![Stmt::new(StmtKind::ArrayPush { array: rest.clone(), value: var(&value_slot) }, span)])),
        assign(&positional, binary(var(&positional), BinOp::Add, int(1))),
    ];
    let wrapped_key = concat(vec![text("\0"), var(&key_slot), text("\0")]);
    let bind_unpacked = vec![when(
        call("is_string", vec![var(&key_slot)]),
        vec![
            assign(&unpack_named, boolean(true)),
            when(binary(var(&key_slot), BinOp::StrictEq, text(first_name)),
                vec![
                    when(binary(var(&positional), BinOp::Gt, int(0)), vec![throw("Error", text(
                        &format!("Named parameter ${first_name} overwrites previous argument"),
                    ))], None),
                    assign(&first, var(&value_slot)),
                    assign(&positional, int(1)),
                ],
                Some(vec![
                    when(call("str_contains", vec![var(&names), wrapped_key.clone()]), vec![throw("Error", concat(vec![
                        text("Named parameter $"), var(&key_slot), text(" overwrites previous argument"),
                    ]))], None),
                    assign(&names, concat(vec![var(&names), wrapped_key])),
                    assign(&extra_named, boolean(true)),
                ])),
        ],
        Some({
            let mut positional_body = vec![when(var(&unpack_named), vec![throw("Error", text(
                "Cannot use positional argument after named argument during unpacking",
            ))], None)];
            positional_body.extend(bind_positional.clone());
            positional_body
        }),
    )];
    // Each argument is evaluated and bound in source order, so a binding error is thrown before
    // a later argument runs.
    let mut sources = Vec::new();
    for arg in args {
        match &arg.kind {
            ExprKind::Spread(source) => {
                let slot = declare(ctx, PhpType::Mixed, source);
                super::dynamic_spreads::require_unpackable(ctx, &slot, true, source.span);
                let walk = [
                    assign(&unpack_named, boolean(false)),
                    Stmt::new(StmtKind::Foreach {
                        array: var(&slot),
                        key_var: Some(key_slot.clone()),
                        value_var: value_slot.clone(),
                        value_by_ref: false,
                        body: bind_unpacked.clone(),
                    }, span),
                ];
                for stmt in &walk {
                    crate::ir_lower::stmt::lower_stmt(ctx, stmt);
                }
                sources.push(slot);
            }
            _ => {
                // A boxed store: an assignment would retype the slot to the argument's type.
                store_expr_into_temp(ctx, &value_slot, PhpType::Mixed, arg, arg.span);
                for stmt in &bind_positional {
                    crate::ir_lower::stmt::lower_stmt(ctx, stmt);
                }
            }
        }
    }
    // PHP checks the required parameters at the call, before an unknown name reaches the
    // variadic, and a formatter's `$format` type before formatting.
    let noun = if required == 1 { "argument" } else { "arguments" };
    let mut checks = vec![
        when(binary(var(&positional), BinOp::Lt, int(required as i64)), vec![throw("ArgumentCountError", concat(vec![
            text(&format!("{name}() expects at least {required} {noun}, ")), var(&positional), text(" given"),
        ]))], None),
        when(var(&extra_named), vec![throw("ArgumentCountError", text(
            &format!("Internal function {name}() does not accept named variadic arguments"),
        ))], None),
    ];
    if first_name == "format" {
        // `$format` is bound as php-src binds an internal `string` parameter, naming this
        // function rather than the `vprintf`/`vsprintf` the call becomes.
        let refused = |given: Expr| throw("TypeError", concat(vec![
            text(&format!("{name}(): Argument #1 ($format) must be of type string, ")), given, text(" given"),
        ]));
        let not = |expr: Expr| Expr::new(ExprKind::Not(Box::new(expr)), span);
        let name_of_first = super::dynamic_spreads::php_value_name(var(&first), span);
        if crate::source::current_strict_types() {
            checks.push(when(not(call("is_string", vec![var(&first)])), vec![refused(name_of_first)], None));
        } else {
            let stringable = Expr::new(ExprKind::InstanceOf {
                value: Box::new(var(&first)),
                target: InstanceOfTarget::Name(Name::unqualified("Stringable")),
            }, span);
            checks.push(when(
                binary(call("is_array", vec![var(&first)]), BinOp::Or,
                    binary(call("is_object", vec![var(&first)]), BinOp::And, not(stringable))),
                vec![refused(name_of_first)],
                None,
            ));
            checks.push(when(call("is_null", vec![var(&first)]), vec![
                Stmt::new(StmtKind::ExprStmt(call("__elephc_builtin_deprecated", vec![text(&format!(
                    "{name}(): Passing null to parameter #1 ($format) of type string is deprecated"
                ))])), span),
                assign(&first, text("")),
            ], None));
        }
    }
    for stmt in &checks {
        crate::ir_lower::stmt::lower_stmt(ctx, stmt);
    }
    let result = if first_name == "value" {
        let each = [
            Stmt::new(StmtKind::ExprStmt(call(name, vec![var(&first)])), span),
            Stmt::new(StmtKind::Foreach {
                array: var(&rest),
                key_var: None,
                value_var: value_slot.clone(),
                value_by_ref: false,
                body: vec![Stmt::new(StmtKind::ExprStmt(call(name, vec![var(&value_slot)])), span)],
            }, span),
        ];
        for stmt in &each {
            crate::ir_lower::stmt::lower_stmt(ctx, stmt);
        }
        lower_expr(ctx, &Expr::new(ExprKind::Null, span))
    } else {
        // The formatter's own errors (too few values, an unknown specifier) are the ones a
        // direct `printf`/`sprintf` call reports: both share the runtime formatter.
        let formatter = if name == "printf" { "vprintf" } else { "vsprintf" };
        lower_expr(ctx, &call(formatter, vec![var(&first), var(&rest)]))
    };
    for slot in sources.iter().rev().chain([&value_slot, &key_slot, &names, &rest, &first]) {
        retire_owned_call_operand(ctx, ctx.local_slots[slot.as_str()], span);
    }
    Some(result)
}

/// Declares a compiler-private local of type `ty` and stores `init` in it; a heap value is
/// published so a throw during the rewritten call releases it.
fn declare(ctx: &mut LoweringContext<'_, '_>, ty: PhpType, init: &Expr) -> String {
    let slot = ctx.declare_hidden_temp(ty.clone());
    let refcounted = matches!(ty, PhpType::Mixed | PhpType::Array(_) | PhpType::Str);
    store_expr_into_temp(ctx, &slot, ty, init, init.span);
    if refcounted {
        register_owned_call_operand(ctx, ctx.local_slots[&slot], init.span);
    }
    slot
}
