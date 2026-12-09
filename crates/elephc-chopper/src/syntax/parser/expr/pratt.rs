//! Purpose:
//! Implements Pratt parsing for PHP infix, postfix, access, call, and assignment expressions.
//! Encodes operator precedence and associativity into binding-power tables.
//!
//! Called from:
//! - `crate::syntax::parser::expr::parse_expr()` and recursive expression parsing paths.
//!
//! Key details:
//! - Binding powers must match PHP precedence exactly because downstream passes trust the AST shape.

use crate::syntax::parser::validation_only;
use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::names::Name;
use crate::syntax::parser::ast::{
    ArrayEntry, BinOp, CallableTarget, Expr, ExprKind, InstanceOfTarget, Stmt, StmtKind, TypeExpr,
};
use crate::syntax::parser::stmt::{
    assignment_target_append_stmt,
    is_valid_reference_source,
    lower_destructuring_assignment_expression,
    parse_name,
    try_parse_destructuring_assignment_expression_pattern,
};
use crate::syntax::span::Span;

use super::assignment_targets::{
    AssignmentExpressionLowerer, is_assignment_expression_target, is_non_local_assignment_target,
    delayed_static_assignment_target,
};
use super::calls::{dynamic_first_class_callable, parse_first_class_callable_parens};
use super::parse_args;
use super::prefix::parse_prefix;
use super::parse_expr;

/// Parses an expression using Pratt parsing, starting with a prefix expression and
/// extending it via infix, postfix, access, call, and assignment operators.
///
/// `min_bp` is the minimum binding power required to continue parsing. Lower
/// binding powers indicate looser binding (e.g., lower precedence). The function
/// returns when it encounters a token whose binding power is below `min_bp` or
/// when no more infix operators apply.
///
/// # Inputs
/// - `tokens`: the token stream
/// - `pos`: current position (updated to the token after the parsed expression)
/// - `min_bp`: minimum binding power threshold
///
/// # Returns
/// The parsed left-hand side expression with all applicable operators applied.
///
/// # Algorithm
/// 1. Parse an initial prefix expression (`parse_prefix`)
/// 2. In the first loop, consume postfix operators: array access (`[]`),
///    object access (`->` / `?->`), and callable invocation (`()`)
/// 3. In the second loop, consume ternary (`? :`), instanceof, assignments
///    (`=`, `+=`, `??=`, etc.), pipe (`|>`), and remaining binary operators
pub(super) fn parse_expr_bp(
    tokens: &[SpannedToken],
    pos: &mut usize,
    min_bp: u8,
) -> Result<Expr, CompileError> {
    // Every expression-recursion cycle passes through here, so this single
    // guard bounds the whole expression grammar: when less than 64 KiB of
    // stack remains, the recursion continues on a fresh 4 MiB segment instead
    // of overflowing. Deeply nested expressions (builtin preludes, generated
    // code) otherwise abort 2 MiB test-thread stacks, and the headroom on
    // linux-aarch64 was thin enough that adding a handful of locals to parser
    // frames tipped it over.
    stacker::maybe_grow(64 * 1024, 4 * 1024 * 1024, || {
        parse_expr_bp_inner(tokens, pos, min_bp, None, false)
    })
}

/// Applies scoped capture naming only to the outer statement assignment, never nested expressions.
pub(super) fn parse_scoped_write_expr(tokens: &[SpannedToken], pos: &mut usize) -> Result<Expr, CompileError> {
    stacker::maybe_grow(64 * 1024, 4 * 1024 * 1024, || parse_expr_bp_inner(tokens, pos, 0, None, true))
}

/// Identifies whether the prefix operand increments an append or a property of its null value.
pub(super) enum PrefixIncrementTarget { Regular, Append, AppendProperty }

/// Parses a prefix increment operand with write context for its outer append dimension.
pub(super) fn parse_prefix_increment_operand(
    tokens: &[SpannedToken], pos: &mut usize,
) -> Result<(Expr, PrefixIncrementTarget), CompileError> {
    let mut appended = PrefixIncrementTarget::Regular;
    let operand_bp = if crate::syntax::parser::runtime_fragment() { u8::MAX } else { 35 };
    let expression = stacker::maybe_grow(64 * 1024, 4 * 1024 * 1024, || {
        parse_expr_bp_inner(tokens, pos, operand_bp, Some(&mut appended), false)
    })?;
    Ok((expression, appended))
}

/// Parses a TOKEN_PARSE prefix-update operand above every infix binding power.
///
/// The append-write parser needs to know this is a prefix-update operand so an assignment
/// after `++$a[]` stays outside it; a plain `parse_expr_bp` call loses that context.
pub(super) fn parse_prefix_update_operand(
    tokens: &[SpannedToken], pos: &mut usize,
) -> Result<Expr, CompileError> {
    let mut appended = PrefixIncrementTarget::Regular;
    stacker::maybe_grow(64 * 1024, 4 * 1024 * 1024, || {
        parse_expr_bp_inner(tokens, pos, u8::MAX, Some(&mut appended), false)
    })
}

/// The actual Pratt loop behind the stack-growth guard of [`parse_expr_bp`].
#[allow(unreachable_code)]
fn parse_expr_bp_inner(
    tokens: &[SpannedToken],
    pos: &mut usize,
    min_bp: u8,
    mut prefix_increment: Option<&mut PrefixIncrementTarget>,
    scoped_write: bool,
) -> Result<Expr, CompileError> {
    let validating = validation_only();
    let lhs_start = *pos;
    let mut lhs = if min_bp <= 7 {
        let span = tokens
            .get(*pos)
            .map(|(_, metadata)| metadata.span)
            .unwrap_or(Span::dummy());
        match try_parse_destructuring_assignment_expression_pattern(tokens, pos, span)? {
            Some(pattern) => {
                let value = parse_expr_bp(tokens, pos, 6)?;
                let span = span.merge(value.span);
                lower_destructuring_assignment_expression(pattern, value, span)
            }
            None => parse_prefix(tokens, pos)?,
        }
    } else {
        parse_prefix(tokens, pos)?
    };
    // PHP needs parentheses around an increment/decrement result before a dereference:
    // `($o->p++)[0]` is valid, `$o->p++[0]` is not.
    let mut postfix_locked = false;

    loop {
        if *pos >= tokens.len() {
            break;
        }

        if postfix_locked
            && matches!(
                tokens[*pos].0,
                Token::LBracket
                    | Token::Arrow
                    | Token::QuestionArrow
                    | Token::DoubleColon
                    | Token::LParen
            )
        {
            break;
        }

        if matches!(
            tokens[*pos].0,
            Token::LBracket | Token::Arrow | Token::QuestionArrow | Token::DoubleColon | Token::LParen
        ) && (validating || crate::syntax::parser::runtime_fragment())
            && starts_with_numeric_literal(tokens, lhs_start)
        {
            // PHP's grammar only dereferences a parenthesized expression, a variable, a
            // string, or an array literal; an unparenthesized number is a ParseError.
            return Err(CompileError::new(
                tokens[*pos].1.span,
                "Numeric literal cannot be dereferenced",
            ));
        }

        if validating && is_exit_construct(&lhs) && !matches!(tokens[*pos].0, Token::LParen) {
            break;
        }

        match &tokens[*pos].0 {
            // `$this->n++` / `$a[0]--` in EXPRESSION position. A bare `$x++` never reaches here
            // — `parse_variable` consumes it — so this only sees the l-values the dedicated
            // increment node cannot name, which until now simply failed to parse. Purely
            // additive: a target the desugaring declines leaves the original error in place.
            Token::PlusPlus | Token::MinusMinus => {
                if validating {
                    if parenthesized_expression_covers(tokens, lhs_start, *pos) {
                        break;
                    }
                    // `variable T_INC`: literals, constants and assignment results are parse
                    // errors, while a call result or a dereference of a variable is accepted
                    // and only rejected later, at compile time, when it is not writable.
                    if !is_increment_target(&lhs) {
                        return Err(CompileError::new(
                            tokens[*pos].1.span,
                            "Invalid increment/decrement target",
                        ));
                    }
                }
                let span = tokens[*pos].1.span;
                let increment = tokens[*pos].0 == Token::PlusPlus;
                if crate::syntax::parser::runtime_fragment() && is_runtime_write_target(&lhs) {
                    *pos += 1;
                    lhs = super::runtime_members::property_update(lhs,
                        crate::syntax::parser::ast::RuntimeWrite::IncDec { increment, prefix: false }, span);
                    postfix_locked = true;
                    continue;
                }
                if let Some(error) = super::append_writes::lower_null_property_write(&lhs, None, span) {
                    *pos += 1;
                    lhs = error;
                    continue;
                }
                if validating {
                    *pos += 1;
                    lhs = Expr::new(ExprKind::Null, span);
                    postfix_locked = true;
                    continue;
                }
                if !validating {
                    // Every place takes the generic update desugaring (the old/new capture the
                    // lowering reads once): an element target so its write half is the dimension its
                    // read converted (`$a[1.9]++` reports its deprecation once), a property so the
                    // checked sum feeds it directly. When it declines (a call, say, which cannot be
                    // read twice) the operator is left unconsumed so the caller reports the error it
                    // always did.
                    let op_span = tokens[*pos].1.span;
                    match crate::syntax::parser::expr::assignment_targets::desugar_lvalue_incdec(
                        lhs.clone(),
                        increment,
                        false,
                        op_span,
                    ) {
                        Some(desugared) => {
                            *pos += 1;
                            lhs = desugared;
                            postfix_locked = true;
                            continue;
                        }
                        None => break,
                    }
                }
            }
            Token::LBracket => {
                let span = tokens[*pos].1.span;
                // `$GLOBALS[] = v` is php's compile-time fatal: the superglobal has no append.
                if matches!(&lhs.kind, ExprKind::Variable(name) if name == "GLOBALS")
                    && matches!(tokens.get(*pos + 1).map(|(token, _)| token), Some(Token::RBracket))
                {
                    return Err(CompileError::new(span, "Cannot append to $GLOBALS"));
                }
                if !validating
                    && !crate::syntax::parser::runtime_fragment()
                    && matches!(
                        (
                            tokens.get(*pos + 1).map(|(token, _)| token),
                            tokens.get(*pos + 2).map(|(token, _)| token),
                        ),
                        (Some(Token::RBracket), Some(Token::Assign))
                    )
                {
                    *pos += 3; // consume `[] =`
                    let rhs = parse_expr_bp(tokens, pos, 6)?;
                    let span = span.merge(rhs.span);
                    let mut lowerer = AssignmentExpressionLowerer::new(span);
                    let append_target = lowerer.stabilize_non_local_target(lhs, &rhs);
                    let result = lowerer.bind_result_value(rhs);
                    let mut prelude = lowerer.finish();
                    prelude.push(assignment_target_append_stmt(
                        append_target,
                        result.clone(),
                        span,
                    )?);
                    lhs = Expr::new(
                        ExprKind::Assignment {
                            target: Box::new(result.clone()),
                            value: Box::new(result),
                            result_target: None,
                            prelude,
                            conditional_value_temp: None,
                        },
                        span,
                    );
                    continue;
                }
                *pos += 1;
                if crate::syntax::parser::runtime_fragment() && !validating && prefix_increment.is_none()
                    && matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::RBracket))
                {
                    // The runtime keeps the element an append would create as written; the
                    // consumer decides whether it is a write target or a reference source.
                    *pos += 1;
                    lhs = Expr::new(ExprKind::Runtime(Box::new(
                        crate::syntax::parser::ast::RuntimeExpr::AppendSlot(lhs))), span);
                    continue;
                }
                if matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::RBracket)) {
                    lhs = super::append_writes::parse_append_write(
                        lhs, tokens, pos, span, prefix_increment.is_some(),
                    )?;
                    if let Some(appended) = prefix_increment.as_mut() {
                        if !matches!(tokens.get(*pos).map(|(token, _)| token),
                            Some(Token::Arrow | Token::QuestionArrow)) {
                            **appended = PrefixIncrementTarget::Append;
                            return Ok(lhs);
                        }
                        **appended = PrefixIncrementTarget::AppendProperty;
                    }
                    continue;
                }
                let index = parse_expr(tokens, pos)?;
                if *pos >= tokens.len() || tokens[*pos].0 != Token::RBracket {
                    return Err(CompileError::new(span, "Expected ']'"));
                }
                *pos += 1;
                // Rewrite the supported `$GLOBALS['name']` subset to an unforgeable variable
                // alias. Later checker/lowering phases route that alias directly to the program's
                // `_eir_global_name` storage instead of treating `$GLOBALS` as an ordinary array.
                if !crate::syntax::parser::runtime_fragment()
                    && matches!(&lhs.kind, ExprKind::Variable(name) if name == "GLOBALS")
                {
                    let ExprKind::StringLiteral(key) = &index.kind else {
                        // A computed key stays `$GLOBALS[$key]` for `crate::globals_dynamic`, which
                        // knows the closed world's names: it turns a read into a snapshot element
                        // and a write into a dispatch over them.
                        lhs = Expr::new(
                            ExprKind::ArrayAccess {
                                array: Box::new(lhs),
                                index: Box::new(index),
                            },
                            span,
                        );
                        continue;
                    };
                    if !crate::syntax::globals_array::is_php_variable_name(key) {
                        return Err(CompileError::new(
                            span,
                            crate::syntax::globals_array::BARE_USE_MESSAGE,
                        ));
                    }
                    lhs = Expr::new(
                        ExprKind::Variable(crate::syntax::globals_array::alias_name(key)),
                        lhs.span,
                    );
                    continue;
                }
                lhs = Expr::new(
                    ExprKind::ArrayAccess {
                        array: Box::new(lhs),
                        index: Box::new(index),
                    },
                    span,
                );
            }
            Token::DoubleColon => {
                // A `::` reaching the postfix loop has a dynamic (variable/expression) class
                // receiver — named-class static calls are fully parsed in the prefix parser.
                // `$cls::method(args)` / `$cls::$method(args)` desugars to
                // `call_user_func([$cls, $method], ...args)`, reusing the runtime dispatch path.
                let span = tokens[*pos].1.span;
                *pos += 1; // consume '::'
                if crate::syntax::parser::runtime_fragment() {
                    lhs = super::runtime_members::parse_static_member(tokens, pos, span,
                        crate::syntax::parser::ast::RuntimeClassReceiver::Computed(lhs))?;
                    continue;
                }
                if matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::Class)) {
                    crate::syntax::parser::tokenizer_feedback::record(&tokens[*pos].1, "class");
                    *pos += 1;
                    if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
                        // `$object::class(...)` is a static method call to a method literally
                        // named `class` on the object's runtime class. Keep the dynamic receiver
                        // path; calling the class-name string would invoke an unrelated function.
                        *pos += 1; // consume '('
                        let dynamic_args = crate::syntax::parser::expr::parse_args(tokens, pos, span)?;
                        let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                        reject_named_args_in_dynamic_call(&dynamic_args, span)?;
                        // The receiver may be a class-name string or an object. Keep strings
                        // unchanged for the ordinary class-name callable, and resolve an
                        // object's runtime class only after checking its type. A simple
                        // variable is safe to read twice; complex receivers keep the
                        // object-only `get_class` path.
                        let receiver = match &lhs.kind {
                            ExprKind::StringLiteral(_) => lhs.clone(),
                            ExprKind::Variable(_) | ExprKind::This => {
                                let condition = Expr::new(
                                    ExprKind::FunctionCall {
                                        name: crate::syntax::names::Name::unqualified("is_object"),
                                        args: vec![lhs.clone()],
                                    },
                                    span,
                                );
                                let object_name = Expr::new(
                                    ExprKind::FunctionCall {
                                        name: crate::syntax::names::Name::unqualified("get_class"),
                                        args: vec![lhs.clone()],
                                    },
                                    span,
                                );
                                Expr::new(
                                    ExprKind::Ternary {
                                        condition: Box::new(condition),
                                        then_expr: Box::new(object_name),
                                        else_expr: Box::new(lhs.clone()),
                                    },
                                    span,
                                )
                            }
                            _ => Expr::new(
                                ExprKind::FunctionCall {
                                    name: crate::syntax::names::Name::unqualified("get_class"),
                                    args: vec![lhs],
                                },
                                span,
                            ),
                        };
                        let method = Expr::new(
                            ExprKind::StringLiteral("class".to_string()),
                            span,
                        );
                        let mut call_args =
                            vec![Expr::new(ExprKind::ArrayLiteral(vec![receiver, method]), span)];
                        call_args.extend(dynamic_args);
                        lhs = Expr::new(
                            ExprKind::FunctionCall {
                                name: crate::syntax::names::Name::unqualified("call_user_func"),
                                args: call_args,
                            },
                            span,
                        );
                        continue;
                    }
                    let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                    lhs = Expr::new(
                        ExprKind::ObjectClassName {
                            object: Box::new(lhs),
                        },
                        span,
                    );
                    continue;
                }
                let member = match tokens
                    .get(*pos)
                    .map(|(token, metadata)| (token.clone(), metadata.span))
                {
                    Some((Token::Variable(name), var_span)) => {
                        *pos += 1;
                        Expr::new(ExprKind::Variable(name), var_span)
                    }
                    Some((Token::LBrace, _)) => {
                        *pos += 1;
                        let member = parse_expr(tokens, pos)?;
                        if *pos >= tokens.len() || tokens[*pos].0 != Token::RBrace {
                            return Err(CompileError::new(span, "Expected '}'"));
                        }
                        *pos += 1;
                        member
                    }
                    // Any identifier or semi-reserved word is a member name here (`$cls::MATCH`),
                    // exactly like `C::MATCH` on the named-class path. The shared helper records
                    // the tokenizer feedback that reclassifies the keyword in the public stream.
                    Some((token, token_span)) => {
                        let Some(name) = crate::syntax::parser::keyword_name::bareword_name_from_token(
                            &token,
                            &tokens[*pos].1,
                        ) else {
                            return Err(CompileError::new(
                                span,
                                "Expected method name after '::'",
                            ));
                        };
                        *pos += 1;
                        Expr::new(ExprKind::StringLiteral(name), token_span)
                    }
                    None => {
                        return Err(CompileError::new(span, "Expected method name after '::'"));
                    }
                };
                if validating {
                    // The parser view only needs the grammar, but the assignment and increment
                    // checks read the target shape. `::$var` is a writable static property and
                    // any member followed by `(` is a call; other members (`::CONST`,
                    // `::{expr}`) are not write targets and stay opaque.
                    let call_args = if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
                        *pos += 1;
                        Some(crate::syntax::parser::expr::parse_args(tokens, pos, span)?)
                    } else {
                        None
                    };
                    lhs = if let Some(call_args) = call_args {
                        let mut args =
                            vec![Expr::new(ExprKind::ArrayLiteral(vec![lhs, member]), span)];
                        args.extend(call_args);
                        Expr::new(
                            ExprKind::FunctionCall {
                                name: crate::syntax::names::Name::unqualified("call_user_func"),
                                args,
                            },
                            span,
                        )
                    } else if let ExprKind::Variable(name) = member.kind {
                        Expr::new(
                            ExprKind::PropertyAccess {
                                object: Box::new(lhs),
                                property: name,
                            },
                            span,
                        )
                    } else {
                        Expr::new(ExprKind::Null, span)
                    };
                    continue;
                }
                if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
                    *pos += 1; // consume '('
                    if parse_first_class_callable_parens(tokens, pos)? {
                        let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                        lhs = super::prefix_complex::dynamic_member_closure(lhs, member, span);
                        continue;
                    }
                    let dynamic_args = crate::syntax::parser::expr::parse_args(tokens, pos, span)?;
                    let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                    if has_named_args(&dynamic_args) {
                        let target = Expr::new(ExprKind::ArrayLiteral(vec![lhs, member]), span);
                        lhs = named_args_dynamic_call(target, &dynamic_args, span);
                        continue;
                    }
                    let mut call_args =
                        vec![Expr::new(ExprKind::ArrayLiteral(vec![lhs, member]), span)];
                    call_args.extend(dynamic_args);
                    lhs = Expr::new(
                        ExprKind::FunctionCall {
                            name: crate::syntax::names::Name::unqualified("call_user_func"),
                            args: call_args,
                        },
                        span,
                    );
                } else {
                    // `$class::$property` (Laravel's `$this->resource::$forceWrapping`): the class is
                    // the run-time object's, so a subclass's redeclared static answers. Read it by
                    // name through reflection, which resolves that class when the line runs.
                    // `$class::CONST` is a dynamic class-constant read.
                    let member_span = member.span;
                    lhs = match member.kind {
                        ExprKind::Variable(property) => Expr::new(
                            ExprKind::MethodCall {
                                object: Box::new(Expr::new(
                                    ExprKind::NewObject {
                                        class_name: crate::syntax::names::Name::from_parts(
                                            crate::syntax::names::NameKind::FullyQualified,
                                            vec!["ReflectionClass".to_string()],
                                        ),
                                        args: vec![lhs],
                                    },
                                    span,
                                )),
                                method: "getStaticPropertyValue".to_string(),
                                args: vec![Expr::new(ExprKind::StringLiteral(property), member_span)],
                            },
                            span,
                        ),
                        // The class is a run-time value (a class-string or an object), which
                        // `DynamicScopedConstantAccess` resolves; `ScopedConstantAccess` names a
                        // compile-time receiver and the checker refuses a dynamic one.
                        ExprKind::StringLiteral(name) => Expr::new(
                            ExprKind::DynamicScopedConstantAccess {
                                receiver: Box::new(lhs),
                                name,
                            },
                            span,
                        ),
                        _ => {
                            return Err(CompileError::new(
                                span,
                                "Dynamic class access requires a literal member name",
                            ));
                        }
                    };
                }
            }
            Token::Arrow | Token::QuestionArrow => {
                let arrow_span = tokens[*pos].1.span;
                let nullsafe = tokens[*pos].0 == Token::QuestionArrow;
                *pos += 1;
                let member = match parse_object_member(tokens, pos, arrow_span, nullsafe)? {
                    ObjectMember::Named(member_name) => member_name,
                    ObjectMember::Dynamic(property) => {
                        if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
                            if super::append_writes::is_null_append_receiver(&lhs)
                                || super::append_writes::is_null_append_property(&lhs) {
                                return Err(CompileError::new(lhs.span, "Cannot use [] for reading"));
                            }
                            if crate::syntax::parser::runtime_fragment() {
                                lhs = super::runtime_members::parse_object_call(
                                    tokens, pos, arrow_span, lhs, property, nullsafe)?;
                                continue;
                            }
                            *pos += 1; // consume '('
                            if parse_first_class_callable_parens(tokens, pos)? {
                                if nullsafe {
                                    return Err(CompileError::new(
                                        arrow_span,
                                        "Cannot combine nullsafe operator with Closure creation",
                                    ));
                                }
                                let arrow_span = crate::syntax::parser::expr::span_through_prev_token(
                                    tokens, *pos, arrow_span,
                                );
                                lhs = super::prefix_complex::dynamic_member_closure(
                                    lhs, property, arrow_span,
                                );
                                continue;
                            }
                            let dynamic_args =
                                crate::syntax::parser::expr::parse_args(tokens, pos, arrow_span)?;
                            let arrow_span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, arrow_span);
                            if has_named_args(&dynamic_args) && !nullsafe {
                                let target = Expr::new(
                                    ExprKind::ArrayLiteral(vec![lhs, property]),
                                    arrow_span,
                                );
                                lhs = named_args_dynamic_call(target, &dynamic_args, arrow_span);
                                continue;
                            }
                            reject_named_args_in_dynamic_call(&dynamic_args, arrow_span)?;
                            if nullsafe {
                                lhs = Expr::new(
                                    ExprKind::NullsafeDynamicMethodCall {
                                        object: Box::new(lhs),
                                        method: Box::new(property),
                                        args: dynamic_args,
                                    },
                                    arrow_span,
                                );
                                continue;
                            }
                            // `$obj->$method(args)` reuses the runtime dynamic-dispatch path by
                            // desugaring to `call_user_func([$obj, $method], ...args)`.
                            //
                            // A call whose ONLY argument is a spread goes to
                            // `call_user_func_array` instead: php binds a spread's string keys to
                            // the parameters NAMED by them (`$this->{$method}(...['view' => 'v'])`),
                            // which is what `call_user_func_array` does with its array, while
                            // `call_user_func`'s variadic passes every entry positionally. Laravel's
                            // `ViewController::callAction` is exactly `$this->{$method}(...$parameters)`.
                            let target = Expr::new(
                                ExprKind::ArrayLiteral(vec![lhs, property]),
                                arrow_span,
                            );
                            lhs = match dynamic_args.as_slice() {
                                [only] if matches!(only.kind, ExprKind::Spread(_)) => {
                                    let ExprKind::Spread(inner) = &only.kind else {
                                        unreachable!("guarded by the match arm");
                                    };
                                    Expr::new(
                                        ExprKind::FunctionCall {
                                            name: crate::syntax::names::Name::unqualified(
                                                "call_user_func_array",
                                            ),
                                            args: vec![target, inner.as_ref().clone()],
                                        },
                                        arrow_span,
                                    )
                                }
                                _ => {
                                    let mut call_args = vec![target];
                                    call_args.extend(dynamic_args);
                                    Expr::new(
                                        ExprKind::FunctionCall {
                                            name: crate::syntax::names::Name::unqualified(
                                                "call_user_func",
                                            ),
                                            args: call_args,
                                        },
                                        arrow_span,
                                    )
                                }
                            };
                            continue;
                        }
                        lhs = Expr::new(
                            if nullsafe {
                                ExprKind::NullsafeDynamicPropertyAccess {
                                    object: Box::new(lhs),
                                    property: Box::new(property),
                                }
                            } else {
                                ExprKind::DynamicPropertyAccess {
                                    object: Box::new(lhs),
                                    property: Box::new(property),
                                }
                            },
                            arrow_span,
                        );
                        continue;
                    }
                };
                if crate::syntax::parser::runtime_fragment() {
                    if let Some((type_args, arguments)) = super::runtime_members::parse_generic_method_arguments(tokens, pos, arrow_span)? {
                        lhs = Expr::new(ExprKind::Runtime(Box::new(
                            crate::syntax::parser::ast::RuntimeExpr::GenericObjectMethod {
                                object: lhs, method: member, type_args, arguments, nullsafe,
                            }
                        )), arrow_span);
                        continue;
                    }
                }
                // `$box->map<string>($f)` — a generic METHOD call that writes its type argument
                // instead of leaving it to inference. Recognized exactly like the function form:
                // a balanced argument list followed by `(`, which the comparison reading cannot
                // be (`<` is non-associative in PHP 8, so php-src rejects the chain outright).
                //
                // The arguments go into the method NAME, because that is already the spelling a
                // call site gets once inference has chosen them — `generics::methods` renames it
                // to `map<string>` — so the written form arrives where the inferred form lands.
                let member_name = match crate::syntax::parser::stmt::type_arguments_end(tokens, *pos) {
                    Some(after)
                        if tokens.get(after).map(|(token, _)| token) == Some(&Token::LParen) =>
                    {
                        let args = crate::syntax::parser::stmt::parse_type_arguments_only(
                            tokens, pos, arrow_span,
                        )?;
                        let rendered = args
                            .iter()
                            .map(crate::syntax::generics::describe_written_type)
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!("{}<{}>", member, rendered)
                    }
                    _ => member,
                };
                if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
                    if super::append_writes::is_null_append_receiver(&lhs)
                        || super::append_writes::is_null_append_property(&lhs) {
                        return Err(CompileError::new(lhs.span, "Cannot use [] for reading"));
                    }
                    *pos += 1;
                    if parse_first_class_callable_parens(tokens, pos)? {
                        if nullsafe {
                            return Err(CompileError::new(
                                arrow_span,
                                "Cannot combine nullsafe operator with Closure creation",
                            ));
                        }
                        lhs = Expr::new(
                            ExprKind::FirstClassCallable(CallableTarget::Method {
                                object: Box::new(lhs),
                                method: member_name,
                            }),
                            arrow_span,
                        );
                    } else {
                        let args = parse_args(tokens, pos, arrow_span)?;
                        let arrow_span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, arrow_span);
                        lhs = Expr::new(
                            if nullsafe {
                                ExprKind::NullsafeMethodCall {
                                    object: Box::new(lhs),
                                    method: member_name,
                                    args,
                                }
                            } else {
                                ExprKind::MethodCall {
                                    object: Box::new(lhs),
                                    method: member_name,
                                    args,
                                }
                            },
                            arrow_span,
                        );
                    }
                } else {
                    lhs = Expr::new(
                        if nullsafe {
                            ExprKind::NullsafePropertyAccess {
                                object: Box::new(lhs),
                                property: member_name,
                            }
                        } else {
                            ExprKind::PropertyAccess {
                                object: Box::new(lhs),
                                property: member_name,
                            }
                        },
                        arrow_span,
                    );
                }
            }
            Token::LParen => {
                // The runtime evaluates the callee before deciding whether it is callable.
                let call_applies = crate::syntax::parser::runtime_fragment() || postfix_call_applies(&lhs)
                    || validating && (
                        starts_with_predefined_constant_name(tokens, lhs_start)
                        || parenthesized_expression_covers(tokens, lhs_start, *pos)
                    );
                if call_applies {
                    let call_span = tokens[*pos].1.span;
                    *pos += 1;
                    if parse_first_class_callable_parens(tokens, pos)? {
                        let call_span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, call_span);
                        lhs = dynamic_first_class_callable(lhs, call_span);
                        continue;
                    }
                    let args = parse_args(tokens, pos, call_span)?;
                    let call_span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, call_span);
                    lhs = Expr::new(
                        ExprKind::ExprCall {
                            callee: Box::new(lhs),
                            args,
                        },
                        call_span,
                    );
                } else {
                    break;
                }
            }
            _ => break,
        }
    }

    loop {
        if *pos >= tokens.len() {
            break;
        }

        if tokens[*pos].0 == Token::Question {
            let ternary_bp = 7;
            if ternary_bp < min_bp {
                break;
            }

            let span = tokens[*pos].1.span;
            *pos += 1;
            if *pos < tokens.len() && tokens[*pos].0 == Token::Colon {
                *pos += 1;
                let default = parse_expr_bp(tokens, pos, ternary_bp)?;
                lhs = Expr::new(
                    ExprKind::ShortTernary {
                        value: Box::new(lhs),
                        default: Box::new(default),
                    },
                    span,
                );
                continue;
            }

            let then_expr = parse_expr(tokens, pos)?;
            if *pos >= tokens.len() || tokens[*pos].0 != Token::Colon {
                return Err(CompileError::new(span, "Expected ':' in ternary operator"));
            }
            *pos += 1;
            let else_expr = parse_expr_bp(tokens, pos, ternary_bp)?;
            lhs = Expr::new(
                ExprKind::Ternary {
                    condition: Box::new(lhs),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                },
                span,
            );
            continue;
        }

        if prefix_increment.is_none() && super::append_writes::is_null_append_property(&lhs)
            && assignment_bp(&tokens[*pos].0).is_none() {
            return Err(CompileError::new(lhs.span, "Cannot use [] for reading"));
        }
        if tokens[*pos].0 == Token::InstanceOf {
            let instanceof_bp = 35;
            if instanceof_bp < min_bp {
                break;
            }

            let span = tokens[*pos].1.span;
            *pos += 1;
            let target = parse_instanceof_target(tokens, pos, span)?;
            lhs = Expr::new(
                ExprKind::InstanceOf {
                    value: Box::new(lhs),
                    target,
                },
                span,
            );
            continue;
        }

        if let Some((op, l_bp, r_bp)) = assignment_bp(&tokens[*pos].0) {
            // PHP binds assignment to the adjacent lvalue even when that lvalue is the operand of
            // a tighter prefix/infix expression: `!$x = value` means `!($x = value)`. Only yield
            // to the enclosing Pratt frame when the expression accumulated so far is not itself
            // an assignment target.
            let lhs_is_target = is_assignment_expression_target(&lhs);
            if l_bp < min_bp && !lhs_is_target {
                break;
            }

            if !lhs_is_target
                || validating && parenthesized_expression_covers(tokens, lhs_start, *pos)
            {
                return Err(CompileError::new(lhs.span, "Invalid assignment target"));
            }

            let span = tokens[*pos].1.span;
            *pos += 1;
            if matches!(op, AssignmentOperator::Assign)
                && matches!(
                    tokens.get(*pos).map(|(token, _)| token),
                    Some(Token::Ampersand)
                )
            {
                if validating {
                    // TOKEN_PARSE only needs the grammar of the reference source.
                    *pos += 1;
                    let source = parse_expr_bp(tokens, pos, r_bp)?;
                    // PHP's grammar takes `variable` after the ampersand, so a literal or a
                    // `new` expression is a syntax error, as it is for the statement form.
                    if matches!(
                        source.kind,
                        ExprKind::IntLiteral(_)
                            | ExprKind::FloatLiteral(_)
                            | ExprKind::StringLiteral(_)
                            | ExprKind::BoolLiteral(_)
                            | ExprKind::Null
                            | ExprKind::NewObject { .. }
                            | ExprKind::NewGeneric { .. }
                            | ExprKind::NewDynamic { .. }
                            | ExprKind::NewDynamicObject { .. }
                            | ExprKind::NewScopedObject { .. }
                    ) {
                        return Err(CompileError::new(
                            source.span,
                            "Reference assignment source must be a variable, array/property element, or a by-reference call",
                        ));
                    }
                    lhs = Expr::new(ExprKind::Null, span);
                    continue;
                }
                // `f()[0] = &$x`: php evaluates the call, then throws, because a call result is a
                // temporary with no storage to bind.
                if let ExprKind::ArrayAccess { array, .. } = &lhs.kind {
                    if matches!(
                        &array.kind,
                        ExprKind::FunctionCall { .. }
                            | ExprKind::MethodCall { .. }
                            | ExprKind::StaticMethodCall { .. }
                            | ExprKind::NullsafeMethodCall { .. }
                            | ExprKind::ExprCall { .. }
                            | ExprKind::ClosureCall { .. }
                    ) {
                        *pos += 1;
                        let source = parse_expr_bp(tokens, pos, r_bp)?;
                        let span = span.merge(source.span);
                        let error = Expr::new(
                            ExprKind::NewObject {
                                class_name: crate::syntax::names::Name::from_parts(
                                    crate::syntax::names::NameKind::FullyQualified,
                                    vec!["Error".to_string()],
                                ),
                                args: vec![Expr::new(
                                    ExprKind::StringLiteral(
                                        "Cannot assign by reference to an array dimension of an object"
                                            .to_string(),
                                    ),
                                    span,
                                )],
                            },
                            span,
                        );
                        lhs = Expr::new(
                            ExprKind::Assignment {
                                target: Box::new(Expr::new(ExprKind::Variable(crate::syntax::names::generated_local_name("__elephc_ref_call_dim")), span)),
                                value: Box::new(Expr::new(ExprKind::Variable(crate::syntax::names::generated_local_name("__elephc_ref_call_dim")), span)),
                                result_target: None,
                                prelude: vec![
                                    Stmt::new(StmtKind::ExprStmt((**array).clone()), span),
                                    Stmt::new(StmtKind::Throw(error), span),
                                ],
                                conditional_value_temp: None,
                            },
                            span,
                        );
                        continue;
                    }
                }
                if crate::syntax::parser::runtime_fragment() {
                    *pos += 1;
                    let source = parse_expr_bp(tokens, pos, r_bp)?;
                    if !is_valid_reference_source(&source.kind) {
                        return Err(CompileError::new(
                            source.span,
                            "Reference assignment source must be a variable, array/property element, or a by-reference call",
                        ));
                    }
                    let span = span.merge(source.span);
                    lhs = super::runtime_members::property_update(
                        lhs, crate::syntax::parser::ast::RuntimeWrite::BindReference(source), span);
                    continue;
                }
                let ExprKind::Variable(target_name) = &lhs.kind else {
                    return Err(CompileError::new(
                        lhs.span,
                        "Reference assignment expression target must be a variable",
                    ));
                };
                let target_name = target_name.clone();
                let target = lhs.clone();
                *pos += 1;
                let source = parse_expr_bp(tokens, pos, r_bp)?;
                if !is_valid_reference_source(&source.kind) {
                    return Err(CompileError::new(
                        source.span,
                        "Reference assignment source must be a variable, array/property element, or a by-reference call",
                    ));
                }
                let span = span.merge(source.span);
                lhs = Expr::new(
                    ExprKind::Assignment {
                        target: Box::new(target.clone()),
                        value: Box::new(target),
                        result_target: None,
                        prelude: vec![Stmt::new(
                            StmtKind::RefAssign {
                                target: target_name,
                                source,
                            },
                            span,
                        )],
                        conditional_value_temp: None,
                    },
                    span,
                );
                continue;
            }
            let rhs = parse_expr_bp(tokens, pos, r_bp)?;
            // Widen only the END so the span covers through the value expression;
            // the start stays on the operator token, keeping diagnostics anchored.
            let span = span.merge(rhs.span);
            if crate::syntax::parser::runtime_fragment() && !validating && is_runtime_write_target(&lhs) {
                let operation = match op {
                    AssignmentOperator::Assign => crate::syntax::parser::ast::RuntimeWrite::Assign { op: None, value: rhs },
                    AssignmentOperator::Compound(op) => {
                        crate::syntax::parser::ast::RuntimeWrite::Assign { op: Some(op), value: rhs }
                    }
                    AssignmentOperator::NullCoalesce => crate::syntax::parser::ast::RuntimeWrite::NullCoalesce(rhs),
                };
                lhs = super::runtime_members::property_update(lhs, operation, span);
                continue;
            }
            if crate::syntax::parser::runtime_fragment() && matches!(op, AssignmentOperator::NullCoalesce)
                && !super::append_writes::is_null_append_property(&lhs)
            {
                lhs = super::runtime_members::property_update(
                    lhs, crate::syntax::parser::ast::RuntimeWrite::NullCoalesce(rhs), span);
                continue;
            }
            if crate::syntax::parser::runtime_fragment() && matches!(
                lhs.kind, ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }
            ) {
                if let AssignmentOperator::Compound(op) = op {
                    lhs = super::runtime_members::property_update(lhs,
                        crate::syntax::parser::ast::RuntimeWrite::Assign { op: Some(op), value: rhs }, span);
                    continue;
                }
            }
            if super::append_writes::is_null_append_property(&lhs) {
                if matches!(op, AssignmentOperator::NullCoalesce) {
                    return Err(CompileError::new(lhs.span, "Cannot use [] for reading"));
                }
                lhs = super::append_writes::lower_null_property_write(&lhs, Some(&rhs), span)
                    .expect("recognized null append property chain");
                continue;
            }
            if validating {
                lhs = Expr::new(ExprKind::Null, span);
                continue;
            }
            if op == AssignmentOperator::Assign {
                lhs = super::plain_assignment_expression(lhs, rhs, span);
                continue;
            }
            if is_non_local_assignment_target(&lhs) {
                if let AssignmentOperator::Compound(op) = op {
                    lhs = if scoped_write {
                        super::assignment_targets::scoped_compound_assignment_expression(lhs, op, rhs, span)
                    } else { super::compound_assignment_expression(lhs, op, rhs, span) };
                    continue;
                }
                let null_coalesce_assign = matches!(op, AssignmentOperator::NullCoalesce);

                let mut lowerer = if scoped_write { AssignmentExpressionLowerer::new_scoped(span) } else { AssignmentExpressionLowerer::new(span) };
                let target = lowerer.stabilize_non_local_target(lhs, &rhs);
                let conditional_value_temp =
                    null_coalesce_assign.then(|| lowerer.reserve_value_temp());
                let delayed_static_write = delayed_static_assignment_target(&target);
                let rhs = if null_coalesce_assign {
                    rhs
                } else if delayed_static_write {
                    lowerer.bind_result_value(rhs)
                } else {
                    lowerer.bind_value(&target, rhs)
                };
                let (value, result_target) = match op {
                    AssignmentOperator::Assign => (rhs.clone(), rhs),
                    AssignmentOperator::NullCoalesce => {
                        let value = assignment_value(
                            target.clone(),
                            AssignmentOperator::NullCoalesce,
                            rhs,
                            span,
                        );
                        (value, target.clone())
                    }
                    AssignmentOperator::Compound(_) => unreachable!("compound expressions use the shared builder"),
                };
                let prelude = lowerer.finish();
                lhs = Expr::new(
                    ExprKind::Assignment {
                        target: Box::new(target.clone()),
                        value: Box::new(value),
                        result_target: Some(Box::new(result_target)),
                        prelude,
                        conditional_value_temp,
                    },
                    span,
                );
            } else {
                let value = match op {
                    AssignmentOperator::Assign => rhs,
                    op => assignment_value(lhs.clone(), op, rhs, span),
                };
                lhs = Expr::new(
                    ExprKind::Assignment {
                        target: Box::new(lhs),
                        value: Box::new(value),
                        result_target: None,
                        prelude: Vec::new(),
                        conditional_value_temp: None,
                    },
                    span,
                );
            }
            continue;
        }

        // PHP 8.5 pipe operator `|>`: left-associative, BP (24, 25) — sits between
        // comparisons (23, 24) and shifts (25, 26), matching php-src/RFC precedence
        // (lower than `.`, shifts, `+`/`-`, higher than comparisons, `??`, ternary,
        // logical, and assignment). Built as a dedicated `ExprKind::Pipe` node, not a
        // `BinOp`, so that LHS-first evaluation order and pipe-specific diagnostics are
        // preserved through later passes.
        if matches!(tokens[*pos].0, Token::PipeArrow) {
            let (l_bp, r_bp) = (24u8, 25u8);
            if l_bp < min_bp {
                break;
            }
            let span = tokens[*pos].1.span;
            *pos += 1;
            // PHP's compiler rejects an unparenthesized arrow function after `|>`, but
            // TOKEN_PARSE accepts the grammar; only the compiler enforces the rule.
            if !validating && starts_unparenthesized_arrow_function(tokens, *pos) {
                return Err(CompileError::new(
                    tokens[*pos].1.span,
                    "Arrow functions used as pipe targets must be parenthesized",
                ));
            }
            let rhs = parse_expr_bp(tokens, pos, r_bp)?;
            lhs = Expr::new(
                ExprKind::Pipe {
                    value: Box::new(lhs),
                    callable: Box::new(rhs),
                },
                span,
            );
            continue;
        }

        let (op, l_bp, r_bp) = match infix_bp(&tokens[*pos].0) {
            Some(binding) => binding,
            None => break,
        };

        if l_bp < min_bp {
            break;
        }

        if validating {
            if let Some(group) = comparison_group(&op) {
                let repeated = matches!(
                    &lhs.kind,
                    ExprKind::BinaryOp { op: left, .. } if comparison_group(left) == Some(group)
                );
                if repeated && !parenthesized_expression_covers(tokens, lhs_start, *pos) {
                    return Err(CompileError::new(
                        tokens[*pos].1.span,
                        "Comparison operators are non-associative",
                    ));
                }
            }
        }

        let span = tokens[*pos].1.span;
        *pos += 1;
        let rhs = parse_expr_bp(tokens, pos, r_bp)?;
        // Widen only the END through the right operand; the start stays on the
        // operator token, keeping diagnostics anchored.
        let span = span.merge(rhs.span);
        if op == BinOp::NullCoalesce {
            lhs = Expr::new(
                ExprKind::NullCoalesce {
                    value: Box::new(lhs),
                    default: Box::new(rhs),
                },
                span,
            );
        } else {
            lhs = Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(lhs),
                    op,
                    right: Box::new(rhs),
                },
                span,
            );
        }
    }

    if prefix_increment.is_none() && super::append_writes::is_null_append_property(&lhs) {
        return Err(CompileError::new(lhs.span, "Cannot use [] for reading"));
    }
    Ok(lhs)
}

/// Targets the runtime keeps as a source-level write: everything but a plain variable.
pub(super) fn is_runtime_write_target(target: &Expr) -> bool {
    matches!(
        target.kind,
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. } | ExprKind::ArrayAccess { .. }
    ) || matches!(&target.kind, ExprKind::Runtime(runtime) if matches!(runtime.as_ref(),
        crate::syntax::parser::ast::RuntimeExpr::AppendSlot(_)
            | crate::syntax::parser::ast::RuntimeExpr::VariableVariable(_)
            | crate::syntax::parser::ast::RuntimeExpr::StaticMember {
                member: crate::syntax::parser::ast::RuntimeClassMember::Property(_)
                    | crate::syntax::parser::ast::RuntimeClassMember::ComputedProperty(_),
                ..
            }))
}

/// Returns whether the expression at `start` begins with a numeric literal token.
///
/// The AST folds predefined constants such as `PHP_INT_MAX` and `INF` into the same literal
/// nodes, but PHP only rejects the unparenthesized NUMBER forms as a dereference base.
fn starts_with_numeric_literal(tokens: &[SpannedToken], start: usize) -> bool {
    match tokens.get(start).map(|(token, _)| token) {
        Some(Token::IntLiteral(_)) | Some(Token::FloatLiteral(_)) => true,
        Some(Token::Minus) | Some(Token::Plus) => matches!(
            tokens.get(start + 1).map(|(token, _)| token),
            Some(Token::IntLiteral(_)) | Some(Token::FloatLiteral(_))
        ),
        _ => false,
    }
}

/// Returns whether the expression at `start` names a predefined constant that PHP also accepts
/// as a function name in call position.
///
/// The lexer gives these names dedicated tokens and `parse_prefix` folds them into literal
/// nodes, so the folded value cannot tell `PHP_INT_MAX()` (a valid call to an undefined
/// function) from `1()` (a syntax error). Zend keeps the name meaning in call position; a
/// leading `\` names the same global function.
fn starts_with_predefined_constant_name(tokens: &[SpannedToken], start: usize) -> bool {
    let mut index = start;
    while matches!(tokens.get(index).map(|(token, _)| token), Some(Token::Backslash)) {
        index += 1;
    }
    matches!(
        tokens.get(index).map(|(token, _)| token),
        Some(
            Token::True
                | Token::False
                | Token::Null
                | Token::Inf
                | Token::Nan
                | Token::PhpIntMax
                | Token::PhpIntMin
                | Token::PhpFloatMax
                | Token::MPi
                | Token::ME
                | Token::MSqrt2
                | Token::MPi2
                | Token::MPi4
                | Token::MLog2e
                | Token::MLog10e
                | Token::PhpFloatMin
                | Token::PhpFloatEpsilon
                | Token::Stdin
                | Token::Stdout
                | Token::Stderr
                | Token::PhpEol
                | Token::PhpOs
                | Token::DirectorySeparator
        )
    )
}

/// PHP's two non-associative comparison precedence groups.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ComparisonGroup {
    Equality,
    Relational,
}

/// Returns the comparison precedence group an operator belongs to.
///
/// Equality and ordering are separate groups: `$a < $b == $c` is legal because `<` binds
/// tighter, while two operators from the same group (`$a == $b == $c`, `$a < $b < $c`) are
/// rejected.
fn comparison_group(op: &BinOp) -> Option<ComparisonGroup> {
    match op {
        // Zend's grammar puts the spaceship with equality, not with the ordering operators:
        // `$a <=> $b == $c` is rejected while `$a < $b <=> $c` parses as `($a < $b) <=> $c`.
        BinOp::Eq | BinOp::NotEq | BinOp::StrictEq | BinOp::StrictNotEq | BinOp::Spaceship => {
            Some(ComparisonGroup::Equality)
        }
        BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => Some(ComparisonGroup::Relational),
        _ => None,
    }
}

/// Returns whether an expression is a PHP `variable` for the increment/decrement grammar.
///
/// Zend's grammar puts `T_INC variable` and `variable T_INC` around the update operators, so a
/// literal, a bare constant or a parenthesized expression is a syntax error while a function
/// call and any dereference are grammar-valid. Writability is a separate compile-time error
/// that TOKEN_PARSE does not raise, so `$a[0]++`-shaped targets are accepted even when the
/// base is a call result.
///
/// The base of an array/property dereference is not inspected: PHP's `dereferencable` rule
/// accepts any PARENTHESIZED expression (`(new Foo)[0]++`, `(1 + 2)[0]++`, `(clone $o)->p++`),
/// and the AST no longer carries the parentheses that would distinguish those from the
/// grammar-invalid unparenthesized forms.
pub(crate) fn is_increment_target(expr: &Expr) -> bool {
    matches!(
        &expr.kind,
        ExprKind::Variable(_)
            | ExprKind::This
            | ExprKind::ArrayAccess { .. }
            | ExprKind::PropertyAccess { .. }
            | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::NullsafePropertyAccess { .. }
            | ExprKind::NullsafeDynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
            | ExprKind::FunctionCall { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::NullsafeMethodCall { .. }
            | ExprKind::NullsafeDynamicMethodCall { .. }
            | ExprKind::StaticMethodCall { .. }
            | ExprKind::ExprCall { .. }
            | ExprKind::ClosureCall { .. }
            | ExprKind::FirstClassCallable(_)
    )
}

/// Returns whether the compiler or validation grammar permits a postfix call here.
///
/// PHP also calls string and keyed/mixed array literals directly (`'strlen'('hello')`,
/// `[0 => 'strlen']('hello')`); validation accepts forms beyond the compiled subset.
fn postfix_call_applies(expr: &Expr) -> bool {
    if matches!(
        expr.kind,
        ExprKind::ArrayAccess { .. }
            | ExprKind::ExprCall { .. }
            | ExprKind::ClosureCall { .. }
            | ExprKind::FunctionCall { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::NullsafeMethodCall { .. }
            | ExprKind::NullsafeDynamicMethodCall { .. }
            | ExprKind::StaticMethodCall { .. }
            | ExprKind::ObjectClassName { .. }
            | ExprKind::ClassConstant { .. }
            | ExprKind::ArrayLiteral(_)
            | ExprKind::ArrayLiteralAssoc(_)
            // `$o->m(...)()` / `strlen(...)('ab')`: php calls the Closure it just made.
            | ExprKind::FirstClassCallable(_)
    ) {
        return true;
    }
    if validation_only() && matches!(
        expr.kind,
        ExprKind::StringLiteral(_)
            | ExprKind::ArrayLiteralAssoc(_)
            | ExprKind::ArrayLiteralMixed(_)
            | ExprKind::StaticPropertyAccess { .. }
            // PHP 8.5 calls a completed construction directly (`new Runner()()`).
            | ExprKind::NewObject { .. }
            | ExprKind::NewScopedObject { .. }
            | ExprKind::NewGeneric { .. }
            | ExprKind::NewDynamic { .. }
            | ExprKind::NewDynamicObject { .. }
    ) {
        return true;
    }
    false
}

/// Returns whether the expression is the `exit`/`die` language construct in its bare form.
fn is_exit_construct(expr: &Expr) -> bool {
    matches!(
        &expr.kind,
        ExprKind::ConstRef(name)
            if name.kind == crate::syntax::names::NameKind::Unqualified
                && name.parts.len() == 1
                && matches!(name.parts[0].to_ascii_lowercase().as_str(), "exit" | "die")
    )
}

/// Returns whether the tokens `[start, end)` are exactly one parenthesized expression.
pub(super) fn parenthesized_expression_covers(tokens: &[SpannedToken], start: usize, end: usize) -> bool {
    if !matches!(tokens.get(start).map(|(t, _)| t), Some(Token::LParen)) {
        return false;
    }
    let mut depth = 0usize;
    for index in start..end {
        match tokens[index].0 {
            Token::LParen => depth += 1,
            Token::RParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1 == end;
                }
            }
            _ => {}
        }
    }
    false
}

/// Returns `true` if the token at `pos` is an arrow function (`fn`) or a static
/// arrow function (`static fn`) that is not wrapped in parentheses.
///
/// Used by pipe operator (`|>`) parsing to reject unparenthesized arrow functions
/// as pipe targets, since PHP requires them to be parenthesized.
fn starts_unparenthesized_arrow_function(tokens: &[SpannedToken], pos: usize) -> bool {
    matches!(tokens.get(pos).map(|(token, _)| token), Some(Token::Fn))
        || (matches!(tokens.get(pos).map(|(token, _)| token), Some(Token::Static))
            && matches!(tokens.get(pos + 1).map(|(token, _)| token), Some(Token::Fn)))
}

/// Represents the member accessed after an object operator (`->` or `?->`).
///
/// `Named` holds a static identifier string. `Dynamic` holds an expression
/// inside braces (`{$expr}`) used for computed property/method names.
pub(super) enum ObjectMember {
    Named(String),
    Dynamic(Expr),
}

/// Parses the member or property name following an object operator (`->` or `?->`).
///
/// Handles three forms:
/// - Static identifier: `->foo`
/// - Dynamic expression in braces: `->{$expr}`
/// - PHP 8 semi-reserved keywords as member names: any keyword (e.g. `->self`, `->parent`,
///   `->static`, `->class`, `->list`, `->print`) is accepted via the shared bareword mapper.
///
/// Returns `ObjectMember::Named` for identifiers and keywords, or
/// `ObjectMember::Dynamic` for brace-enclosed expressions.
///
/// # Inputs
/// - `arrow_span`: span of the `->` or `?->` token, used for error reporting
/// - `nullsafe`: whether the operator was `?->` (changes error messages)
pub(super) fn parse_object_member(
    tokens: &[SpannedToken],
    pos: &mut usize,
    arrow_span: Span,
    nullsafe: bool,
) -> Result<ObjectMember, CompileError> {
    if let Some((Token::LBrace, _)) = tokens.get(*pos) {
        *pos += 1;
        let property = parse_expr(tokens, pos)?;
        if *pos >= tokens.len() || tokens[*pos].0 != Token::RBrace {
            return Err(CompileError::new(arrow_span, "Expected '}'"));
        }
        *pos += 1;
        return Ok(ObjectMember::Dynamic(property));
    }
    // `->$var` selects a member whose name is the runtime value of `$var`.
    if let Some((Token::Variable(name), var_span)) = tokens
        .get(*pos)
        .map(|(token, metadata)| (token.clone(), metadata.span))
    {
        *pos += 1;
        return Ok(ObjectMember::Dynamic(Expr::new(
            ExprKind::Variable(name),
            var_span,
        )));
    }
    // PHP 8 allows identifiers and any semi-reserved keyword as a member name after `->`/`?->`.
    if let Some(name) = tokens
        .get(*pos)
        .and_then(|(token, metadata)| {
            crate::syntax::parser::keyword_name::bareword_name_from_token(token, metadata)
        })
    {
        *pos += 1;
        return Ok(ObjectMember::Named(name));
    }
    Err(CompileError::new(
        arrow_span,
        if nullsafe {
            "Expected property or method name after '?->'"
        } else {
            "Expected property or method name after '->'"
        },
    ))
}

/// Represents the specific assignment operator encountered during parsing.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum AssignmentOperator {
    Assign,
    Compound(BinOp),
    NullCoalesce,
}

/// Desugars a dynamic call that carries named arguments to
/// `call_user_func_array($target, [positional..., ...spread, 'name' => value])`.
///
/// The callee's parameter names are unknown at compile time, so the names cannot be matched to
/// positions here. `call_user_func_array` binds string keys to the parameters they name at run
/// time -- exactly php's rule for `$obj->{$m}(...$args, boolean: $b)` -- so the call is rebuilt
/// around one ordered array literal. Callers gate it on [`has_named_args`], leaving the
/// positional `call_user_func` desugaring untouched for every other call.
pub(in crate::syntax::parser) fn named_args_dynamic_call(
    target: Expr,
    args: &[Expr],
    span: Span,
) -> Expr {
    let entries = args
        .iter()
        .map(|arg| match &arg.kind {
            ExprKind::NamedArg { name, value } => ArrayEntry::Keyed(
                Expr::new(ExprKind::StringLiteral(name.clone()), arg.span),
                value.as_ref().clone(),
            ),
            ExprKind::Spread(inner) => ArrayEntry::Spread(inner.as_ref().clone()),
            _ => ArrayEntry::Value(arg.clone()),
        })
        .collect();
    Expr::new(
        ExprKind::FunctionCall {
            name: crate::syntax::names::Name::unqualified("call_user_func_array"),
            args: vec![
                target,
                Expr::new(ExprKind::ArrayLiteralMixed(entries), span),
            ],
        },
        span,
    )
}

/// Reports whether any argument of a call is a `name: value` named argument.
pub(in crate::syntax::parser) fn has_named_args(args: &[Expr]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. }))
}

/// Rejects named arguments in a dynamic call (`$obj->$m(...)`, `$cls::$m(...)`, `C::$m(...)`).
///
/// The callee method name is a runtime value, so its parameter names are unknown at compile time
/// and named arguments cannot be matched to positions. Emits a clear diagnostic instead of letting
/// the internal `call_user_func` desugaring surface a confusing error.
///
/// TOKEN_PARSE only applies the syntactic ordering rules: PHP accepts named arguments on a
/// dynamic call, and source-checking tools must not see the compiler's narrower restriction.
pub(in crate::syntax::parser) fn reject_named_args_in_dynamic_call(
    args: &[Expr],
    span: Span,
) -> Result<(), CompileError> {
    if !validation_only() {
        crate::syntax::call_args::validate_dynamic_call_argument_order(args, "Dynamic method call")?;
        if args
            .iter()
            .any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. }))
        {
            return Err(CompileError::new(
                span,
                "Named arguments are not supported in dynamic calls; the target method is not known at compile time",
            ));
        }
    }
    // TOKEN_PARSE accepts these ordering combinations; PHP rejects them only while compiling
    // the call, after the parser has produced its AST.
    Ok(())
}

/// Looks up assignment operator binding power.
///
/// Returns `None` for non-assignment tokens. For recognized tokens, returns
/// `(AssignmentOperator, left_bp, right_bp)` with binding powers `(7, 6)`,
/// enforcing right-associativity (rhs binds tighter than lhs).
pub(super) fn assignment_bp(token: &Token) -> Option<(AssignmentOperator, u8, u8)> {
    let op = match token {
        Token::Assign => AssignmentOperator::Assign,
        Token::PlusAssign => AssignmentOperator::Compound(BinOp::Add),
        Token::MinusAssign => AssignmentOperator::Compound(BinOp::Sub),
        Token::StarAssign => AssignmentOperator::Compound(BinOp::Mul),
        Token::StarStarAssign => AssignmentOperator::Compound(BinOp::Pow),
        Token::SlashAssign => AssignmentOperator::Compound(BinOp::Div),
        Token::PercentAssign => AssignmentOperator::Compound(BinOp::Mod),
        Token::DotAssign => AssignmentOperator::Compound(BinOp::Concat),
        Token::AmpAssign => AssignmentOperator::Compound(BinOp::BitAnd),
        Token::PipeAssign => AssignmentOperator::Compound(BinOp::BitOr),
        Token::CaretAssign => AssignmentOperator::Compound(BinOp::BitXor),
        Token::LessLessAssign => AssignmentOperator::Compound(BinOp::ShiftLeft),
        Token::GreaterGreaterAssign => AssignmentOperator::Compound(BinOp::ShiftRight),
        Token::QuestionQuestionAssign => AssignmentOperator::NullCoalesce,
        _ => return None,
    };
    Some((op, 7, 6))
}

/// Computes the value expression for an assignment operator applied to `target`
/// and `rhs`.
///
/// - `Assign`: returns `rhs`
/// - `Compound(op)`: returns `BinaryOp { left: target, op, right: rhs }`
/// - `NullCoalesce`: returns `NullCoalesce { value: target, default: rhs }`
///
/// The `target` is consumed and placed on the left side of the derived expression.
fn assignment_value(target: Expr, op: AssignmentOperator, rhs: Expr, span: Span) -> Expr {
    match op {
        AssignmentOperator::Assign => rhs,
        AssignmentOperator::Compound(op) => Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(target),
                op,
                right: Box::new(rhs),
            },
            span,
        ),
        AssignmentOperator::NullCoalesce => Expr::new(
            ExprKind::NullCoalesce {
                value: Box::new(target),
                default: Box::new(rhs),
            },
            span,
        ),
    }
}

/// Parses the target of an `instanceof` operator.
///
/// Handles the PHP 8.0 class-name forms and the dynamic expression form:
/// - `self`, `parent`, `static` keyword → `InstanceOfTarget::Name`
/// - Variable, `$this`, or parenthesized expression → parsed as `Expr`, wrapped in
///   `InstanceOfTarget::Expr` with binding power 36 (above comparisons)
/// - Class/interface name → resolved via `parse_name` into a qualified `Name`
///
/// The dynamic form is parsed with `min_bp = 36` to ensure it captures everything
/// with tighter precedence than comparison operators.
fn parse_instanceof_target(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<InstanceOfTarget, CompileError> {
    // `self::$fallback` and `Config::$class` read a static property holding the class name.
    let target = if names_static_property(tokens, *pos) {
        let target = parse_expr_bp(tokens, pos, 36)?;
        reject_called_instanceof_target(&target)?;
        InstanceOfTarget::Expr(Box::new(target))
    } else {
        match tokens.get(*pos).map(|(token, _)| token) {
            Some(Token::Self_) => {
                *pos += 1;
                InstanceOfTarget::Name(Name::unqualified("self"))
            }
            Some(Token::Parent) => {
                *pos += 1;
                InstanceOfTarget::Name(Name::unqualified("parent"))
            }
            Some(Token::Static) => {
                *pos += 1;
                InstanceOfTarget::Name(Name::unqualified("static"))
            }
            // A variable expression names the class at run time: `$name`, `$this->className`,
            // `$config['type']`.
            Some(Token::Variable(_)) | Some(Token::This) => {
                let target = parse_expr_bp(tokens, pos, 36)?;
                reject_called_instanceof_target(&target)?;
                InstanceOfTarget::Expr(Box::new(target))
            }
            // `(expr)` is the one parenthesized form, and the group is the WHOLE target: PHP
            // binds nothing after its `)`, so `($f)()` is not a call of the group here.
            Some(Token::LParen) => {
                let open_span = tokens[*pos].1.span;
                *pos += 1;
                let inner = parse_expr(tokens, pos)?;
                if !matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::RParen)) {
                    return Err(CompileError::new(open_span, "Expected closing ')'"));
                }
                *pos += 1;
                InstanceOfTarget::Expr(Box::new(inner))
            }
            _ => {
                let name_start = *pos;
                let name = parse_name(
                    tokens,
                    pos,
                    span,
                    "Expected class or interface name after 'instanceof'",
                )?;
                crate::syntax::parser::runtime_templates::record_reference(&name, tokens[name_start].1.span);
                match generic_instanceof_arguments(tokens, pos) {
                    Some(end) => {
                        let (_, args) = crate::syntax::parser::stmt::parse_inherited_name_at(
                            tokens, pos, span, &name,
                        )?;
                        debug_assert_eq!(*pos, end, "type argument list consumed to its recognized end");
                        InstanceOfTarget::Generic(TypeExpr::GenericClass { name, args })
                    }
                    None => InstanceOfTarget::Name(name),
                }
            }
        }
    };
    // An argument list straight after the target is a call of it, which PHP's grammar has no
    // place for (`$x instanceof self::$method()` is a syntax error).
    if matches!(&target, InstanceOfTarget::Name(_))
        && matches!(tokens.get(*pos), Some((Token::DoubleColon, _)))
        && tokens.get(*pos + 1).is_some_and(|(token, metadata)| {
            !matches!(token, Token::Class)
                && crate::syntax::parser::keyword_name::bareword_name_from_token(token, metadata).is_some()
        })
    {
        if let Some((Token::LParen, metadata)) = tokens.get(*pos + 2) {
            return Err(called_instanceof_target_error(metadata.span));
        }
    }
    if let Some((Token::LParen, metadata)) = tokens.get(*pos) {
        return Err(called_instanceof_target_error(metadata.span));
    }
    Ok(target)
}

/// Recognizes `instanceof Box<int>` without stealing `($x instanceof Box) < BAR > $y`.
///
/// This is the one generic mention with no disambiguating token after it. `new Box<int>(` has
/// its `(` and `Box<int>::` has its `::`, but `instanceof Name < … >` is followed by whatever
/// the surrounding expression continues with — and a comparison chain against two constants is
/// the same token sequence.
///
/// So the list is only read as type arguments when what FOLLOWS it cannot begin an expression.
/// `instanceof Box<int>;` and `instanceof Box<int> && $y` are unambiguous; `instanceof Box < A >
/// $y` still parses as two comparisons, because `$y` could be an operand. That keeps every
/// program that parses today parsing the same way, and only claims the sequences PHP has no
/// reading for.
///
/// Measured: php-src REJECTS `$x instanceof Foo < BAR > $z` outright — `<` is non-associative
/// in PHP 8, so the chain is `syntax error, unexpected token ">"`. The conservative rule
/// therefore gives up nothing a PHP program could have meant; it only declines to reinterpret
/// a sequence this parser happens to accept more loosely than php-src does.
fn generic_instanceof_arguments(tokens: &[SpannedToken], pos: &mut usize) -> Option<usize> {
    let end = crate::syntax::parser::stmt::type_arguments_end(tokens, *pos)?;
    if crate::syntax::parser::runtime_fragment() {
        return Some(end);
    }
    match tokens.get(end).map(|(token, _)| token) {
        None
        | Some(Token::Semicolon)
        | Some(Token::RParen)
        | Some(Token::Comma)
        | Some(Token::RBracket)
        | Some(Token::RBrace)
        | Some(Token::AndAnd)
        | Some(Token::OrOr)
        | Some(Token::Question)
        | Some(Token::QuestionQuestion)
        | Some(Token::Colon)
        | Some(Token::DoubleArrow) => Some(end),
        _ => None,
    }
}

/// Rejects an `instanceof` target whose variable chain contains a call (issue #1454).
///
/// PHP's `class_name_reference` is a class name, `(expr)`, or a variable chain of property
/// fetches, array dimensions and static properties, never a call: `$x instanceof Foo::$method()`
/// and `$x instanceof $this->cls()` are syntax errors. The chain parser shared with ordinary
/// expressions consumes such a call eagerly (`Foo::$method()` even desugars to
/// `call_user_func`), so the parsed chain is checked instead. Only the chain itself is examined:
/// a call INSIDE a dimension or a braced property name (`$map[key()]`) is ordinary PHP.
fn reject_called_instanceof_target(target: &Expr) -> Result<(), CompileError> {
    match instanceof_target_chain_call(target) {
        Some(call_span) => Err(called_instanceof_target_error(call_span)),
        None => Ok(()),
    }
}

/// Returns the span of the first call found along an `instanceof` target's variable chain.
fn instanceof_target_chain_call(expr: &Expr) -> Option<Span> {
    match &expr.kind {
        ExprKind::FunctionCall { .. }
        | ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::NullsafeMethodCall { .. }
        | ExprKind::NullsafeDynamicMethodCall { .. }
        | ExprKind::StaticMethodCall { .. }
        | ExprKind::FirstClassCallable(_) => Some(expr.span),
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. }
        | ExprKind::DynamicPropertyAccess { object, .. }
        | ExprKind::NullsafeDynamicPropertyAccess { object, .. } => {
            instanceof_target_chain_call(object)
        }
        ExprKind::ArrayAccess { array, .. } => instanceof_target_chain_call(array),
        _ => None,
    }
}

/// Builds the diagnostic for a call used as an `instanceof` target.
fn called_instanceof_target_error(span: Span) -> CompileError {
    CompileError::new(
        span,
        "Cannot use an unparenthesized call as an instanceof target; wrap the call in parentheses",
    )
}

/// Returns true when the tokens at `pos` are a class reference followed by `::$name`, the
/// static-property form of an `instanceof` target. Name segments are the ones the shared name
/// parser accepts, so classes named `enum` or after a predefined constant (`NAN`) qualify too.
fn names_static_property(tokens: &[SpannedToken], pos: usize) -> bool {
    let mut cursor = pos;
    match tokens.get(cursor).map(|(token, _)| token) {
        Some(Token::Self_ | Token::Parent | Token::Static) => cursor += 1,
        _ => {
            // `$x instanceof namespace\Cfg::$cls` reads a static property of a class named
            // relative to the current namespace (#825).
            if crate::syntax::parser::relative_name_starts_at(tokens, cursor) {
                cursor += 2;
            }
            while tokens.get(cursor).is_some_and(|(token, metadata)| {
                matches!(token, Token::Backslash)
                    || crate::syntax::parser::stmt::name_part_from_token(token, metadata).is_some()
            }) {
                cursor += 1;
            }
            if cursor == pos {
                return false;
            }
        }
    }
    matches!(tokens.get(cursor).map(|(token, _)| token), Some(Token::DoubleColon))
        && matches!(tokens.get(cursor + 1).map(|(token, _)| token), Some(Token::Variable(_)))
}

/// Looks up binary operator binding power for Pratt parsing.
///
/// Returns `None` for tokens that are not binary operators. For recognized tokens,
/// returns `(BinOp, left_bp, right_bp)` where the left binding power is used
/// when parsing the left operand and the right binding power when parsing the
/// right operand. The asymmetric pair encodes associativity: left-associative
/// operators have `l_bp < r_bp` so the right operand is parsed with a tighter
/// bp threshold, while right-associative operators (e.g., `**`) have
/// `l_bp > r_bp` so the left side binds tighter.
///
/// Precedence order (lowest to highest): `or` (1) < `xor` (3) < `and` (5)
/// < `??` (9) < `||` (11) < `&&` (13) < `|` (15) < `^` (17) < `&` (19)
/// < `==`/`!=`/`<>`/`===`/`!==`/`<=>` (21) < `<`/`>`/`<=`/`>=` (23)
/// < `<<`/`>>` (25) < `.` (27) < `+`/`-` (29) < `*`/`/`/`%` (31)
/// < `**` (37 right-assoc)
fn infix_bp(token: &Token) -> Option<(BinOp, u8, u8)> {
    match token {
        Token::Or => Some((BinOp::Or, 1, 2)),
        Token::Xor => Some((BinOp::Xor, 3, 4)),
        Token::And => Some((BinOp::And, 5, 6)),
        Token::QuestionQuestion => Some((BinOp::NullCoalesce, 9, 8)),
        Token::OrOr => Some((BinOp::Or, 11, 12)),
        Token::AndAnd => Some((BinOp::And, 13, 14)),
        Token::Pipe => Some((BinOp::BitOr, 15, 16)),
        Token::Caret => Some((BinOp::BitXor, 17, 18)),
        Token::Ampersand => Some((BinOp::BitAnd, 19, 20)),
        Token::EqualEqual => Some((BinOp::Eq, 21, 22)),
        Token::NotEqual => Some((BinOp::NotEq, 21, 22)),
        Token::LessGreater => Some((BinOp::NotEq, 21, 22)),
        Token::EqualEqualEqual => Some((BinOp::StrictEq, 21, 22)),
        Token::NotEqualEqual => Some((BinOp::StrictNotEq, 21, 22)),
        Token::Less => Some((BinOp::Lt, 23, 24)),
        Token::Greater => Some((BinOp::Gt, 23, 24)),
        Token::LessEqual => Some((BinOp::LtEq, 23, 24)),
        Token::GreaterEqual => Some((BinOp::GtEq, 23, 24)),
        // Preserve the interpreter's established ordering for eval fragment comparisons.
        Token::Spaceship if crate::syntax::parser::runtime_fragment() => Some((BinOp::Spaceship, 23, 24)),
        Token::Spaceship => Some((BinOp::Spaceship, 21, 22)),
        Token::LessLess => Some((BinOp::ShiftLeft, 25, 26)),
        Token::GreaterGreater => Some((BinOp::ShiftRight, 25, 26)),
        Token::Dot => Some((BinOp::Concat, 27, 28)),
        Token::Plus => Some((BinOp::Add, 29, 30)),
        Token::Minus => Some((BinOp::Sub, 29, 30)),
        Token::Star => Some((BinOp::Mul, 31, 32)),
        Token::Slash => Some((BinOp::Div, 31, 32)),
        Token::Percent => Some((BinOp::Mod, 31, 32)),
        Token::StarStar => Some((BinOp::Pow, 37, 36)),
        _ => None,
    }
}
