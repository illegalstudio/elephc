//! Purpose:
//! Parses complex prefix expressions that need multi-token bodies or nested parser coordination.
//! Handles match expressions, closures, arrow functions, named expressions, and object construction.
//!
//! Called from:
//! - `crate::syntax::parser::expr::prefix::parse_prefix()`.
//!
//! Key details:
//! - Closure bodies and parameter defaults must preserve their own spans and PHP evaluation context.

use crate::fast_hash::FastSet as HashSet;
use crate::syntax::parser::validation_only;

use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::names::Name;
use crate::syntax::parser::ast::{
    CallableTarget, Expr, ExprKind, RuntimeClassReceiver, StaticReceiver, Stmt, StmtKind, TypeExpr,
};
use crate::syntax::parser::stmt::parse_type_arguments_only;
use crate::syntax::parser::stmt::params::parameter_variable_name;
use crate::syntax::parser::stmt::{
    looks_like_typed_param, parameter_error_span, parse_anonymous_class, parse_name,
    parse_type_expr,
};
use crate::syntax::parser::stmt::expect_token;
use crate::syntax::span::Span;

use super::calls::parse_first_class_callable_parens;
use super::pratt::{parse_object_member, ObjectMember};
use super::{list_keyword, parse_args, parse_args_in, parse_expr, ArgumentSyntax};

/// Consumes a variable class-name chain for `new` (`$class[0]`, `$factory->make()`, `$c::$n`).
///
/// Starting at the class-name variable, only postfix suffixes are consumed. Stopping before an
/// assignment operator is what makes `new $a[0] = 1` a construction-shaped result that the
/// outer `=` check rejects.
fn parse_new_dynamic_chain(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Vec<Expr>, CompileError> {
    *pos += 1; // the class-name variable
    loop {
        let Some((token, metadata)) = tokens.get(*pos) else {
            return Ok(Vec::new());
        };
        match token {
            Token::LBracket => {
                *pos += 1;
                super::parse_expr(tokens, pos)?;
                expect_token(tokens, pos, &Token::RBracket, "Expected ']' after new class name")?;
            }
            // The constructor call ends the class-name chain: a following `->p` is a write on
            // the constructed object (`new $classes[0]()->p = 1` is valid PHP).
            Token::LParen => {
                *pos += 1;
                return parse_args(tokens, pos, span);
            }
            Token::Arrow | Token::QuestionArrow => {
                *pos += 1;
                match tokens.get(*pos) {
                    Some((Token::Variable(_), _)) => *pos += 1,
                    Some((Token::LBrace, _)) => {
                        *pos += 1;
                        super::parse_expr(tokens, pos)?;
                        expect_token(tokens, pos, &Token::RBrace, "Expected '}'")?;
                    }
                    Some((keyword, keyword_metadata))
                        if crate::syntax::parser::keyword_name::bareword_name_from_token(
                            keyword,
                            keyword_metadata,
                        )
                        .is_some() =>
                    {
                        *pos += 1;
                    }
                    _ => {
                        return Err(CompileError::new(
                            span,
                            "Expected property name after '->' in new class expression",
                        ))
                    }
                }
            }
            Token::DoubleColon => {
                *pos += 1;
                // `new $class::$property` is the only form PHP accepts: a class-constant name
                // (`new $a[0]::B()`) is a ParseError, `unexpected identifier "B", expecting
                // variable or "$"`.
                match tokens.get(*pos) {
                    Some((Token::Variable(_), _)) => *pos += 1,
                    _ => {
                        return Err(CompileError::new(
                            tokens.get(*pos).map_or(span, |(_, metadata)| metadata.span),
                            "Expected static property after '::' in new class expression",
                        ))
                    }
                }
            }
            _ => {
                let _ = metadata;
                return Ok(Vec::new());
            }
        }
    }
}

/// Consumes a dynamic `new` class-name suffix chain (`::$name`, indexes, constructor args).
///
/// TOKEN_PARSE only needs the grammar, and the consumed shape must stay a construction rather
/// than a writable property, so `new A::$name = 1` is rejected at the `=`.
fn parse_new_class_suffixes(
    tokens: &[SpannedToken],
    pos: &mut usize,
    skip: usize,
    span: Span,
) -> Result<Vec<Expr>, CompileError> {
    *pos += skip;
    loop {
        match tokens.get(*pos).map(|(token, _)| token) {
            Some(Token::LBracket) => {
                *pos += 1;
                super::parse_expr(tokens, pos)?;
                expect_token(tokens, pos, &Token::RBracket, "Expected ']' after new class name")?;
            }
            // The constructor call ends the class-name chain; later suffixes belong to the
            // constructed object.
            Some(Token::LParen) => {
                *pos += 1;
                return parse_args(tokens, pos, span);
            }
            _ => return Ok(Vec::new()),
        }
    }
}

/// Consumes a single leading `&` token if present, returning whether one was seen.
///
/// Used to detect the by-reference-return marker in `fn &()` / `function &()`.
pub fn consume_optional_ampersand(tokens: &[SpannedToken], pos: &mut usize) -> bool {
    if matches!(tokens.get(*pos).map(|(t, _)| t), Some(Token::Ampersand)) {
        *pos += 1;
        true
    } else {
        false
    }
}

/// Parses a PHP `match` expression: `match ($subject) { pattern => result, default => fallback }`.
/// Consumes the `match` keyword, parenthesized subject expression, and the braced arm list.
/// Handles comma-separated patterns within a single arm, and an optional `default =>` fallback arm.
pub(super) fn parse_match_expr(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    *pos += 1;
    if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
        return Err(CompileError::new(span, "Expected '(' after 'match'"));
    }
    *pos += 1;
    let subject = parse_expr(tokens, pos)?;
    if *pos >= tokens.len() || tokens[*pos].0 != Token::RParen {
        return Err(CompileError::new(span, "Expected ')' after match subject"));
    }
    *pos += 1;
    if *pos >= tokens.len() || tokens[*pos].0 != Token::LBrace {
        return Err(CompileError::new(span, "Expected '{' after match subject"));
    }
    *pos += 1;
    let mut arms = Vec::new();
    let mut default = None;
    while *pos < tokens.len() && tokens[*pos].0 != Token::RBrace {
        // A docblock is whitespace here. The lexer keeps one that follows `{` because a
        // declaration could start there, so the first arm of `match (...) { /** ... */ 1 => ...`
        // arrives with it in front.
        if matches!(tokens[*pos].0, Token::DocComment(_)) {
            *pos += 1;
            continue;
        }
        if tokens[*pos].0 == Token::Default {
            *pos += 1;
            // PHP allows the same trailing comma after `default` as after a condition list.
            if tokens.get(*pos).map(|(token, _)| token) == Some(&Token::Comma) {
                *pos += 1;
            }
            if *pos >= tokens.len() || tokens[*pos].0 != Token::DoubleArrow {
                return Err(CompileError::new(span, "Expected '=>' after 'default'"));
            }
            *pos += 1;
            let result = parse_expr(tokens, pos)?;
            default = Some(Box::new(result));
            if *pos < tokens.len() && tokens[*pos].0 == Token::Comma {
                *pos += 1;
            }
        } else {
            let mut patterns = Vec::new();
            loop {
                patterns.push(parse_expr(tokens, pos)?);
                if *pos < tokens.len() && tokens[*pos].0 == Token::Comma {
                    *pos += 1;
                    // A trailing comma closes the condition list: `'a', 'b', => …`.
                    if *pos < tokens.len() && tokens[*pos].0 == Token::DoubleArrow {
                        break;
                    }
                } else {
                    break;
                }
            }
            if *pos >= tokens.len() || tokens[*pos].0 != Token::DoubleArrow {
                return Err(CompileError::new(span, "Expected '=>' in match arm"));
            }
            *pos += 1;
            let result = parse_expr(tokens, pos)?;
            arms.push((patterns, result));
            if *pos < tokens.len() && tokens[*pos].0 == Token::Comma {
                *pos += 1;
            }
        }
    }
    if *pos >= tokens.len() || tokens[*pos].0 != Token::RBrace {
        return Err(CompileError::new(span, "Expected '}' to close match"));
    }
    *pos += 1;
    Ok(Expr::new(
        ExprKind::Match {
            subject: Box::new(subject),
            arms,
            default,
        },
        span,
    ))
}

/// Parses a PHP 8.0 attributed closure or arrow function: `#[Attr] function() { … }` or `#[Attr] fn() => …`.
/// Consumes attribute lists (discarded for now), then dispatches to `parse_closure` or `parse_arrow_closure`.
/// Supports static and non-static variants, and the `static` keyword between attributes and the callable.
pub(super) fn parse_attributed_closure(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    // PHP 8.0 allows `#[Foo] function() {…}`, `#[Foo] fn() => …`, and the
    // static variants. Attributes parse for shape only and are discarded.
    let groups = crate::syntax::parser::parse_attribute_lists(tokens, pos)?;
    let span = tokens
        .get(*pos)
        .map(|(_, metadata)| metadata.span)
        .unwrap_or(span);
    if crate::syntax::parser::runtime_fragment() {
        crate::syntax::parser::record_closure_attributes(span, groups);
    }
    match tokens.get(*pos).map(|(t, _)| t) {
        Some(Token::Function) => parse_closure(tokens, pos, span, false),
        Some(Token::Fn) => parse_arrow_closure(tokens, pos, span, false),
        Some(Token::Static) => match tokens.get(*pos + 1).map(|(t, _)| t) {
            Some(Token::Function) => {
                *pos += 1;
                parse_closure(tokens, pos, span, true)
            }
            Some(Token::Fn) => {
                *pos += 1;
                parse_arrow_closure(tokens, pos, span, true)
            }
            _ => Err(CompileError::new(
                span,
                "Expected closure or arrow function after attribute group",
            )),
        },
        _ => Err(CompileError::new(
            span,
            "Expected closure or arrow function after attribute group",
        )),
    }
}

/// Parses a PHP `function(...) use ($capture) { ... }` closure.
/// Consumes the `function` keyword and parameter list, an optional `use ($vars)` capture clause,
/// an optional `: ReturnType` annotation, and the block body. Sets `is_arrow: false`.
pub(super) fn parse_closure(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    is_static: bool,
) -> Result<Expr, CompileError> {
    // `function &(...) use(...) {...}` returns a reference (alias) to the body lvalue.
    let mut after_fn = *pos + 1;
    let by_ref_return = consume_optional_ampersand(tokens, &mut after_fn);
    if after_fn >= tokens.len() || tokens[after_fn].0 != Token::LParen {
        return Err(CompileError::new(span, "Unexpected token: Function"));
    }
    *pos = after_fn + 1;
    let (params, param_attributes, variadic, variadic_by_ref, variadic_type) =
        parse_closure_params(tokens, pos, span)?;
    let mut captures = Vec::new();
    let mut capture_refs = Vec::new();
    if *pos < tokens.len() && tokens[*pos].0 == Token::Use {
        *pos += 1;
        if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
            return Err(CompileError::new(span, "Expected '(' after 'use'"));
        }
        *pos += 1;
        while *pos < tokens.len() && tokens[*pos].0 != Token::RParen {
            if !captures.is_empty() {
                if tokens[*pos].0 != Token::Comma {
                    return Err(CompileError::new(
                        tokens[*pos].1.span,
                        "Expected ',' between captured variables",
                    ));
                }
                *pos += 1;
                // A trailing comma closes the list: `use ($a, $b,)` (PHP 8.0+).
                if tokens.get(*pos).map(|(token, _)| token) == Some(&Token::RParen) {
                    break;
                }
            }
            let is_ref = if tokens.get(*pos).map(|(token, _)| token) == Some(&Token::Ampersand) {
                *pos += 1;
                true
            } else {
                false
            };
            match tokens.get(*pos).map(|(token, _)| token) {
                Some(Token::Variable(name)) => {
                    if is_ref {
                        capture_refs.push(name.clone());
                    }
                    captures.push(name.clone());
                    *pos += 1;
                }
                _ => {
                    return Err(CompileError::new(
                        span,
                        "Expected variable in use() capture list",
                    ))
                }
            }
        }
        // PHP's grammar requires at least one capture: `use ()` is a syntax error.
        if captures.is_empty() {
            return Err(CompileError::new(
                span,
                "Expected variable in use() capture list",
            ));
        }
        if *pos >= tokens.len() || tokens[*pos].0 != Token::RParen {
            return Err(CompileError::new(
                span,
                "Expected ')' after use() capture list",
            ));
        }
        *pos += 1;
    }
    let return_type = parse_optional_closure_return_type(tokens, pos, span)?;
    let body = {
        let _body = crate::syntax::parser::ticks::body_start();
        crate::syntax::parser::stmt::parse_executable_block(tokens, pos)?
    };
    let span = closure_extent_span(tokens, *pos, span);
    Ok(Expr::new(
        ExprKind::Closure {
            params,
            param_attributes,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
            is_arrow: false,
            is_static,
            by_ref_return,
            captures,
            capture_refs,
        },
        span,
    ))
}

/// Widens a closure literal's span to end at the last token its body consumed.
///
/// php names a closure `{closure:SCOPE:LINE}` and answers `ReflectionFunction::getEndLine()`
/// with the line of its closing `}` (or, for an arrow function, of its body's last token); the
/// point span the literal kept answered the start line for both.
fn closure_extent_span(tokens: &[SpannedToken], pos: usize, span: Span) -> Span {
    let Some(last) = pos.checked_sub(1).and_then(|index| tokens.get(index)) else {
        return span;
    };
    if last.1.span.end_line < span.line {
        return span;
    }
    Span::with_end_from(span, last.1.span)
}

/// Parses a PHP arrow function: `fn(...) => expr`.
/// Consumes the `fn` keyword and parameter list, optional `: ReturnType`, then the `=>` and body expression.
/// Wraps the body expression in a `Return` statement and stores implicit by-value captures.
pub(super) fn parse_arrow_closure(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    is_static: bool,
) -> Result<Expr, CompileError> {
    *pos += 1;
    // PHP `fn &() => …` returns a reference (alias) to the body lvalue.
    let by_ref_return = consume_optional_ampersand(tokens, pos);
    if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
        return Err(CompileError::new(span, "Expected '(' after 'fn'"));
    }
    *pos += 1;
    let (params, param_attributes, variadic, variadic_by_ref, variadic_type) =
        parse_closure_params(tokens, pos, span)?;
    let return_type = parse_optional_closure_return_type(tokens, pos, span)?;
    if *pos >= tokens.len() || tokens[*pos].0 != Token::DoubleArrow {
        return Err(CompileError::new(
            span,
            "Expected '=>' after arrow function parameters",
        ));
    }
    *pos += 1;
    let body_expr = parse_expr(tokens, pos)?;
    let captures = infer_arrow_captures(&body_expr, &params, variadic.as_ref());
    let body = vec![Stmt::new(StmtKind::Return(Some(body_expr)), span)];
    let span = closure_extent_span(tokens, *pos, span);
    Ok(Expr::new(
        ExprKind::Closure {
            params,
            param_attributes,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
            is_arrow: true,
            is_static,
            by_ref_return,
            captures,
            capture_refs: vec![],
        },
        span,
    ))
}

/// Builds the Closure `$receiver->$name(...)` / `$receiver::$name(...)` stands for.
///
/// PHP's first-class callable syntax on a RUNTIME method name has no static target to bind, so it
/// becomes what it means: a closure forwarding every argument to that method,
/// `fn(...$args) => call_user_func_array([$receiver, $name], $args)`, capturing the receiver and
/// the name by value as an arrow function does. Symfony's DeepClone polyfill rebuilds named
/// closures exactly this way (`$obj->$name(...)`, `$obj::$name(...)`).
pub(super) fn dynamic_member_closure(receiver: Expr, member: Expr, span: Span) -> Expr {
    let args = "__elephc_fcc_args".to_string();
    let body_expr = Expr::new(
        ExprKind::FunctionCall {
            name: crate::syntax::names::Name::unqualified("call_user_func_array"),
            args: vec![
                Expr::new(ExprKind::ArrayLiteral(vec![receiver, member]), span),
                Expr::new(ExprKind::Variable(args.clone()), span),
            ],
        },
        span,
    );
    let captures = infer_arrow_captures(&body_expr, &[], Some(&args));
    Expr::new(
        ExprKind::Closure {
            params: Vec::new(),
            param_attributes: vec![Vec::new()],
            variadic: Some(args),
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            body: vec![Stmt::new(StmtKind::Return(Some(body_expr)), span)],
            is_arrow: true,
            is_static: false,
            by_ref_return: false,
            captures,
            capture_refs: vec![],
        },
        span,
    )
}

/// Infers PHP arrow-function implicit captures from free variable reads in the body expression.
fn infer_arrow_captures(
    body_expr: &Expr,
    params: &[(String, Option<crate::syntax::parser::ast::TypeExpr>, Option<Expr>, bool)],
    variadic: Option<&String>,
) -> Vec<String> {
    let mut bound = HashSet::default();
    for (name, _, _, _) in params {
        bound.insert(name.clone());
    }
    if let Some(name) = variadic {
        bound.insert(name.clone());
    }

    let mut captures = Vec::new();
    let mut seen = HashSet::default();
    collect_arrow_expr_captures(body_expr, &mut bound, &mut seen, &mut captures);
    // Superglobals (and `$GLOBALS`) are visible in every scope, so an arrow function reads them
    // directly instead of capturing a by-value copy of the enclosing scope's binding. Capturing
    // `$_SERVER` made the closure re-store the global from its copy on entry, and the
    // immediately invoked form returned a garbage string.
    captures.retain(|name| {
        !crate::syntax::globals_array::is_alias(name)
            && !crate::syntax::superglobals::is_superglobal(name)
            && name != "GLOBALS"
    });
    captures
}

/// Records `name` as an arrow capture unless it is bound locally or already recorded.
///
/// A compiler-generated temporary is recognised through [`crate::syntax::names::is_generated_local_name`],
/// the one shared predicate, rather than through an `__elephc` spelling. The prefix is forgeable
/// from source: `$__elephc_tag` is a perfectly legal PHP variable, and filtering on the prefix
/// silently dropped it from an arrow function's capture list, so the body read an unset variable.
pub(super) fn push_arrow_capture(
    name: &str,
    bound: &HashSet<String>,
    seen: &mut HashSet<String>,
    captures: &mut Vec<String>,
) {
    if bound.contains(name) || crate::syntax::names::is_generated_local_name(name) {
        return;
    }
    if seen.insert(name.to_string()) {
        captures.push(name.to_string());
    }
}

/// Recursively collects variables that an arrow function body reads from its enclosing scope.
pub(super) fn collect_arrow_expr_captures(
    expr: &Expr,
    bound: &mut HashSet<String>,
    seen: &mut HashSet<String>,
    captures: &mut Vec<String>,
) {
    match &expr.kind {
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() { collect_arrow_expr_captures(value, bound, seen, captures); }
        },
        ExprKind::Reference(inner) => collect_arrow_expr_captures(inner, bound, seen, captures),
        ExprKind::Variable(name)
        | ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => push_arrow_capture(name, bound, seen, captures),
        ExprKind::IncludeValue { path, .. } => {
            collect_arrow_expr_captures(path, bound, seen, captures);
        }
        ExprKind::BinaryOp { left, op, right } => {
            collect_arrow_expr_captures(left, bound, seen, captures);
            if matches!(op, crate::syntax::parser::ast::BinOp::And | crate::syntax::parser::ast::BinOp::Or) {
                // The right operand of a short-circuit operator may not run, so an assignment
                // there binds nothing for what follows.
                let mut right_bound = bound.clone();
                collect_arrow_expr_captures(right, &mut right_bound, seen, captures);
            } else {
                collect_arrow_expr_captures(right, bound, seen, captures);
            }
        }
        ExprKind::InstanceOf { value, target } => {
            collect_arrow_expr_captures(value, bound, seen, captures);
            if let crate::syntax::parser::ast::InstanceOfTarget::Expr(target_expr) = target {
                collect_arrow_expr_captures(target_expr, bound, seen, captures);
            }
        }
        ExprKind::Negate(inner)
        | ExprKind::ArrayReference(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::YieldFrom(inner) => collect_arrow_expr_captures(inner, bound, seen, captures),
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            collect_arrow_expr_captures(value, bound, seen, captures);
            let mut default_bound = bound.clone();
            collect_arrow_expr_captures(default, &mut default_bound, seen, captures);
        }
        ExprKind::Pipe { value, callable } => {
            collect_arrow_expr_captures(value, bound, seen, captures);
            collect_arrow_expr_captures(callable, bound, seen, captures);
        }
        ExprKind::Assignment { target, value, prelude, result_target, .. } => {
            for statement in prelude {
                super::arrow_preludes::collect(statement, bound, seen, captures);
            }
            if let ExprKind::Variable(name) = &target.kind {
                collect_arrow_expr_captures(value, bound, seen, captures);
                bound.insert(name.clone());
            } else {
                collect_arrow_expr_captures(target, bound, seen, captures);
                collect_arrow_expr_captures(value, bound, seen, captures);
            }
            if let Some(result) = result_target {
                collect_arrow_expr_captures(result, bound, seen, captures);
            }
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::StaticMethodCall { args, .. } => {
            for arg in args {
                collect_arrow_expr_captures(arg, bound, seen, captures);
            }
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            collect_arrow_expr_captures(class_name, bound, seen, captures);
            for arg in args {
                collect_arrow_expr_captures(arg, bound, seen, captures);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            collect_arrow_expr_captures(name_expr, bound, seen, captures);
            for arg in args {
                collect_arrow_expr_captures(arg, bound, seen, captures);
            }
        }
        ExprKind::ClosureCall { var, args } => {
            push_arrow_capture(var, bound, seen, captures);
            for arg in args {
                collect_arrow_expr_captures(arg, bound, seen, captures);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            collect_arrow_expr_captures(callee, bound, seen, captures);
            for arg in args {
                collect_arrow_expr_captures(arg, bound, seen, captures);
            }
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_arrow_expr_captures(item, bound, seen, captures);
            }
        }
        ExprKind::ArrayLiteralAssoc(items) => {
            for (key, value) in items {
                collect_arrow_expr_captures(key, bound, seen, captures);
                collect_arrow_expr_captures(value, bound, seen, captures);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries.iter() {
                for expr in entry.exprs() {
                    collect_arrow_expr_captures(expr, bound, seen, captures);
                }
            }
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_arrow_expr_captures(subject, bound, seen, captures);
            let branch_entry = bound.clone();
            let mut branch_exit: Option<HashSet<String>> = None;
            for (patterns, result) in arms {
                let mut arm_bound = branch_entry.clone();
                for pattern in patterns {
                    collect_arrow_expr_captures(pattern, &mut arm_bound, seen, captures);
                }
                collect_arrow_expr_captures(result, &mut arm_bound, seen, captures);
                intersect_arrow_bound(&mut branch_exit, arm_bound);
            }
            if let Some(default) = default {
                let mut default_bound = branch_entry.clone();
                collect_arrow_expr_captures(default, &mut default_bound, seen, captures);
                intersect_arrow_bound(&mut branch_exit, default_bound);
            }
            if let Some(branch_exit) = branch_exit {
                *bound = branch_exit;
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_arrow_expr_captures(array, bound, seen, captures);
            collect_arrow_expr_captures(index, bound, seen, captures);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_arrow_expr_captures(condition, bound, seen, captures);
            let mut then_bound = bound.clone();
            let mut else_bound = bound.clone();
            collect_arrow_expr_captures(then_expr, &mut then_bound, seen, captures);
            collect_arrow_expr_captures(else_expr, &mut else_bound, seen, captures);
            then_bound.retain(|name| else_bound.contains(name));
            *bound = then_bound;
        }
        ExprKind::Closure { captures: nested, .. } => {
            for name in nested {
                push_arrow_capture(name, bound, seen, captures);
            }
        }
        ExprKind::NamedArg { value, .. } => {
            collect_arrow_expr_captures(value, bound, seen, captures);
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => {
            collect_arrow_expr_captures(object, bound, seen, captures);
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_arrow_expr_captures(object, bound, seen, captures);
            collect_arrow_expr_captures(property, bound, seen, captures);
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            collect_arrow_expr_captures(object, bound, seen, captures);
            for arg in args {
                collect_arrow_expr_captures(arg, bound, seen, captures);
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            collect_arrow_expr_captures(object, bound, seen, captures);
            collect_arrow_expr_captures(method, bound, seen, captures);
            for arg in args {
                collect_arrow_expr_captures(arg, bound, seen, captures);
            }
        }
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => {
            collect_arrow_expr_captures(object, bound, seen, captures);
        }
        ExprKind::BufferNew { len, .. } => {
            collect_arrow_expr_captures(len, bound, seen, captures);
        }
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_arrow_expr_captures(key, bound, seen, captures);
            }
            if let Some(value) = value {
                collect_arrow_expr_captures(value, bound, seen, captures);
            }
        }
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_)
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::This
        | ExprKind::MagicConstant(_) => {}
        ExprKind::DynamicStaticPropertyAccess { property, .. } => {
            collect_arrow_expr_captures(property, bound, seen, captures);
        }
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => {
            collect_arrow_expr_captures(receiver, bound, seen, captures);
        }
    }
}

/// Intersects one arrow-function branch exit with the exits collected so far.
fn intersect_arrow_bound(
    branch_exit: &mut Option<HashSet<String>>,
    current: HashSet<String>,
) {
    if let Some(existing) = branch_exit {
        existing.retain(|name| current.contains(name));
    } else {
        *branch_exit = Some(current);
    }
}

/// Parses the optional `: ReturnType` clause after a closure's parameter list.
/// Returns `Some(TypeExpr)` if a colon is present, otherwise `None`.
fn parse_optional_closure_return_type(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Option<crate::syntax::parser::ast::TypeExpr>, CompileError> {
    if *pos < tokens.len() && tokens[*pos].0 == Token::Colon {
        *pos += 1;
        Ok(Some(parse_type_expr(tokens, pos, span)?))
    } else {
        Ok(None)
    }
}

/// Parses the comma-separated parameter list inside a closure's `(` `)`.
/// Consumes typed parameters, by-reference `&`, variadic `...`, default values, and PHP 8.0 parameter attributes.
/// Returns the parameter list and an optional variadic parameter name.
fn parse_closure_params(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<
    (
        Vec<(String, Option<crate::syntax::parser::ast::TypeExpr>, Option<Expr>, bool)>,
        Vec<Vec<crate::syntax::parser::ast::AttributeGroup>>,
        Option<String>,
        bool,
        Option<crate::syntax::parser::ast::TypeExpr>,
    ),
    CompileError,
> {
    let mut params = Vec::new();
    let mut param_attributes = Vec::new();
    let retain_attributes = crate::syntax::parser::runtime_fragment();
    let mut param_lines = Vec::new();
    let mut variadic = None;
    let mut variadic_by_ref = false;
    let mut variadic_type = None;
    while *pos < tokens.len() && tokens[*pos].0 != Token::RParen {
        if !params.is_empty() || variadic.is_some() {
            if tokens[*pos].0 != Token::Comma {
                return Err(CompileError::runtime_unsupported(
                    tokens[*pos].1.span,
                    "Expected ',' between parameters",
                ));
            }
            *pos += 1;
            // Allow a trailing comma before the closing paren (PHP 8.0+).
            if *pos < tokens.len() && tokens[*pos].0 == Token::RParen {
                break;
            }
        }
        // PHP 8.0 closure-parameter attributes (`fn(#[X] $a) => …`).
        let attributes = crate::syntax::parser::parse_attribute_lists(tokens, pos)?;
        param_lines.push(tokens.get(*pos).map_or(span.line, |(_, token)| token.span.line));
        if retain_attributes {
            param_attributes.push(attributes);
        }
        // Promotion modifiers are grammar-valid on closure parameters too; PHP rejects them
        // while compiling the declaration.
        if validation_only() {
            crate::syntax::parser::stmt::params::skip_promoted_parameter_modifiers(tokens, pos);
        }
        // PHP accepts a parameter after the variadic through TOKEN_PARSE and rejects it while
        // compiling the declaration.
        if !validation_only() && variadic.is_some() {
            return Err(CompileError::runtime_unsupported(
                span,
                "Variadic parameter must be the last parameter",
            ));
        }
        let type_ann = if looks_like_typed_param(tokens, *pos) {
            Some(parse_type_expr(tokens, pos, span)?)
        } else {
            None
        };
        let is_ref = if *pos < tokens.len() && tokens[*pos].0 == Token::Ampersand {
            *pos += 1;
            true
        } else {
            false
        };
        if *pos < tokens.len() && tokens[*pos].0 == Token::Ellipsis {
            // A typed variadic (`int ...$xs`) is accepted on closures/arrow functions too; the
            // declared element type is preserved so call validation can check collected args.
            *pos += 1;
            let Some(name) = tokens.get(*pos).and_then(|(token, _)| parameter_variable_name(token)) else {
                return Err(CompileError::expected_variable(span, "Expected variable after '...'"));
            };
            variadic = Some(name.to_owned());
            variadic_by_ref = is_ref;
            variadic_type = type_ann;
            *pos += 1;
            continue;
        }
        let Some(name) = tokens.get(*pos).and_then(|(token, _)| parameter_variable_name(token)) else {
            let error_span = parameter_error_span(tokens, *pos, span);
            return Err(CompileError::new(error_span, "Expected parameter variable"));
        };
        *pos += 1;
        let default = if *pos < tokens.len() && tokens[*pos].0 == Token::Assign {
            *pos += 1;
            Some(parse_expr(tokens, pos)?)
        } else {
            None
        };
        params.push((name.to_owned(), type_ann, default, is_ref));
    }
    if *pos >= tokens.len() || tokens[*pos].0 != Token::RParen {
        return Err(CompileError::new(span, "Expected ')' after parameters"));
    }
    *pos += 1;
    crate::syntax::parser::stmt::params::record_param_lines(span, param_lines);
    Ok((params, param_attributes, variadic, variadic_by_ref, variadic_type))
}

/// Parses the tail of a function-style call once the name and its opening `(` have been
/// consumed: `...)` yields the first-class callable for `name`, anything else goes through
/// the shared argument parser and becomes a `FunctionCall`. Shared by plain named calls and
/// the PHP 8.5 `clone(...)` function form.
pub(super) fn parse_function_call_or_callable(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    name: Name,
) -> Result<Expr, CompileError> {
    if parse_first_class_callable_parens(tokens, pos)? {
        if validation_only() && language_construct(&name).is_some() {
            return Err(CompileError::new(
                span,
                "Language constructs cannot be used as first-class callables",
            ));
        }
        Ok(Expr::new(
            ExprKind::FirstClassCallable(CallableTarget::Function(name)),
            span,
        ))
    } else {
        let construct = if validation_only() { language_construct(&name) } else { None };
        if construct == Some("unset") {
            // The statement dispatcher handles the standalone unset construct.
            return Err(CompileError::new(span, "syntax error, unexpected token \"unset\""));
        }
        let syntax = if construct.is_some() { ArgumentSyntax::Expression } else { ArgumentSyntax::Call };
        let args_start = *pos;
        let mut args = parse_args_in(tokens, pos, span, syntax)?;
        if let Some(construct) = construct {
            validate_language_construct(construct, &args, tokens, *pos, span)?;
        }
        if is_assert_call(&name) && !validation_only() {
            add_assert_message(&mut args, &tokens[args_start..*pos], span)?;
        }
        let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
        Ok(Expr::new(ExprKind::FunctionCall { name, args }, span))
    }
}

/// Returns whether a call is PHP's `assert()`, in any case, as `zend_compile_call()` decides.
///
/// `\\assert` is, and so is an unqualified call that a `use function` import gives the name
/// `assert` (`use function assert as check;`). Without an import, an unqualified `assert` is,
/// in every namespace: php-src compiles it specially even where it resolves at run time, since
/// no function of that name can be declared. An import that gives the alias `assert` to
/// another function wins over it, and a qualified `Ns\\assert` is an ordinary call.
fn is_assert_call(name: &Name) -> bool {
    use crate::syntax::names::NameKind;
    let [part] = name.parts.as_slice() else {
        return false;
    };
    match name.kind {
        NameKind::Qualified => false,
        NameKind::FullyQualified => part.eq_ignore_ascii_case("assert"),
        NameKind::Unqualified => match crate::syntax::parser::imported_function(part) {
            Some(imported) => imported == "assert",
            None => part.eq_ignore_ascii_case("assert"),
        },
    }
}

/// Returns whether the call `name(args)` is an `assert()` whose last argument is the description
/// [`add_assert_message`] generated: a string, named `description` or positional, carrying a
/// synthetic span. The lexer never hands one out, so no written argument has it; a source span
/// would not do, since the tokens of an interpolated `{...}` part share one.
pub(crate) fn has_generated_assert_message(name: &Name, args: &[Expr]) -> bool {
    match args {
        [_, description] => {
            !description.span.is_from_source()
                && description.span.identifies_a_node()
                && is_assert_call(name)
                && match &description.kind {
                    ExprKind::StringLiteral(_) => true,
                    ExprKind::NamedArg { name, value } => {
                        name == "description" && matches!(value.kind, ExprKind::StringLiteral(_))
                    }
                    _ => false,
                }
        }
        _ => false,
    }
}

/// Gives a one-argument `assert()` call php-src's generated description, `assert(<argument>)`.
///
/// Like `zend_compile_assert()`, the description is the argument printed back from the AST,
/// added positionally, or as `description:` when the argument was named. A lone spread cannot
/// take a positional argument after it, so it is php-src's compile error. `tokens` are the
/// argument tokens, which keep the written spelling of the constants the lexer folded. The
/// description takes a synthetic span, which marks it as generated (see
/// [`has_generated_assert_message`]): php-src compiles an outer `assert()` before the ones in
/// its argument, so the outer description prints them without theirs.
fn add_assert_message(args: &mut Vec<Expr>, tokens: &[SpannedToken], span: Span) -> Result<(), CompileError> {
    if args.len() != 1 {
        return Ok(());
    }
    let message = crate::syntax::parser::ast::assert_message(&args[0], tokens);
    let message_span = Span::synthetic();
    let description = match &args[0].kind {
        ExprKind::Spread(_) => {
            return Err(CompileError::new(span, "Cannot use positional argument after argument unpacking"));
        }
        ExprKind::NamedArg { .. } => Expr::new(
            ExprKind::NamedArg {
                name: "description".to_string(),
                value: Box::new(Expr::new(ExprKind::StringLiteral(message), message_span)),
            },
            message_span,
        ),
        _ => Expr::new(ExprKind::StringLiteral(message), message_span),
    };
    args.push(description);
    Ok(())
}

/// Parses the statement-only `unset(...)` construct after its opening parenthesis.
///
/// The ordinary expression path rejects `unset`, so the statement dispatcher builds the same
/// `FunctionCall` node here after applying the construct's argument rules.
pub(crate) fn parse_statement_unset_call(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    let args = parse_args_in(tokens, pos, span, ArgumentSyntax::Unset)?;
    if !crate::syntax::parser::runtime_fragment() {
        validate_language_construct("unset", &args, tokens, *pos, span)?;
    }
    let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
    Ok(Expr::new(
        ExprKind::FunctionCall {
            name: crate::syntax::names::Name::unqualified("unset"),
            args,
        },
        span,
    ))
}

/// Returns the lowercase name of an unqualified PHP language construct called as a function.
fn language_construct(name: &Name) -> Option<&'static str> {
    if name.kind != crate::syntax::names::NameKind::Unqualified || name.parts.len() != 1 {
        return None;
    }
    match name.parts[0].to_ascii_lowercase().as_str() {
        "empty" => Some("empty"),
        "isset" => Some("isset"),
        "unset" => Some("unset"),
        "eval" => Some("eval"),
        _ => None,
    }
}

/// Applies the grammar of one language construct instead of the ordinary function-call rules.
///
/// `empty`/`eval` take exactly one expression, `isset`/`unset` take one or more, and none of
/// them accepts named arguments, spreads or (except `isset`/`unset`) a trailing comma. `unset`
/// additionally requires each argument to be a writable variable-shaped target.
fn validate_language_construct(
    construct: &str,
    args: &[Expr],
    tokens: &[SpannedToken],
    pos: usize,
    span: Span,
) -> Result<(), CompileError> {
    if args.is_empty() {
        // Zend points the diagnostic at the closing parenthesis for every construct.
        let close = tokens
            .get(pos.saturating_sub(1))
            .map_or(span, |(_, metadata)| metadata.span);
        return Err(CompileError::new(
            close,
            "Language constructs require at least one argument",
        ));
    }
    let named_or_spread = args.iter().any(|arg| {
        matches!(&arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))
    });
    let trailing_comma = pos >= 2
        && matches!(tokens.get(pos - 2).map(|(token, _)| token), Some(Token::Comma));
    match construct {
        "empty" | "eval" => {
            if args.len() != 1 || named_or_spread || trailing_comma {
                return Err(CompileError::new(
                    span,
                    "Language constructs require exactly one argument",
                ));
            }
        }
        "isset" | "unset" => {
            if named_or_spread {
                return Err(CompileError::new(
                    span,
                    "Language constructs require at least one argument",
                ));
            }
            if construct == "unset" && !args.iter().all(super::pratt::is_increment_target) {
                return Err(CompileError::new(span, "Cannot unset this expression"));
            }
        }
        _ => {}
    }
    Ok(())
}

/// Returns true for the construct-like names whose `<T>` is part of their own grammar.
///
/// `buffer_new<int>(8)` and `ptr_cast<Foo>($p)` take a type argument the way `new` takes a class
/// name: it belongs to the construct and produces a dedicated AST node, not an instantiation of
/// a template. They are matched unqualified because that is how they are declared — neither is
/// namespaced, and a userland `App\buffer_new` is an ordinary function.
fn has_dedicated_type_argument_grammar(name: &Name) -> bool {
    name.parts.len() == 1
        && matches!(name.parts[0].as_str(), "buffer_new" | "ptr_cast")
}

/// Parses a named expression that could be a constant reference, function call, buffer_new<T>, ptr_cast<T>, or static/class method access.
/// Disambiguates based on the token that follows the name: `(` for calls, `<T>` for buffer_new/ptr_cast, `::` for static access.
/// On `new` after a name, delegates to `parse_new_object`; otherwise returns a `ConstRef` if no suffix matches.
pub(super) fn parse_named_expr(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    if validation_only()
        && list_keyword(tokens, *pos).is_some()
        && !matches!(tokens.get(*pos + 1), Some((Token::LParen, _)))
    {
        return Err(CompileError::new(
            tokens.get(*pos + 1).map_or(span, |(_, metadata)| metadata.span),
            "list must be followed by '('",
        ));
    }
    let name = parse_name(tokens, pos, span, "Expected name")?;
    // `Box<int>::of(1)` — static access through a generic class. The type arguments are read
    // here rather than where `::` is handled, because `Name<...>` has to be told apart from a
    // comparison chain FIRST: `::` cannot follow a comparison, so the `::` after a balanced
    // argument list is what makes this unambiguous. Without the lookahead the expression parser
    // reads `Box < int > ::` as two comparisons and fails on a stray `::` several tokens later.
    let mut static_type_args: Vec<TypeExpr> = Vec::new();
    // `identity<int>(41)` — a call that WRITES its type arguments instead of leaving them to
    // inference. Disambiguated exactly like the `::` form above: a balanced argument list
    // followed by `(`. The comparison reading of the same tokens is `(identity < int) > (41)`,
    // which php-src rejects outright — `<` is non-associative in PHP 8 — so nothing a PHP
    // program could have meant is claimed here.
    //
    // The arguments go into the NAME, because the instantiated name is this compiler's encoding
    // for an instantiation everywhere else too (`Box<int>` is a real class). The checker splits
    // it back with `generics::instantiated_type`, so the two spellings cannot drift.
    let mut name = name;
    if let Some(after_args) = crate::syntax::parser::stmt::type_arguments_end(tokens, *pos) {
        match tokens.get(after_args).map(|(token, _)| token) {
            Some(&Token::DoubleColon) => {
                let (_, args) =
                    crate::syntax::parser::stmt::parse_inherited_name_at(tokens, pos, span, &name)?;
                static_type_args = args;
            }
            // `buffer_new<int>(8)` and `ptr_cast<Foo>($p)` are the same token shape with their
            // own grammar and their own AST nodes, parsed a few lines below. Their type argument
            // is part of the CONSTRUCT, not an instantiation of a template, so this branch must
            // leave them alone.
            Some(&Token::LParen) if !has_dedicated_type_argument_grammar(&name) => {
                let (_, args) =
                    crate::syntax::parser::stmt::parse_inherited_name_at(tokens, pos, span, &name)?;
                if !args.is_empty() {
                    if crate::syntax::parser::runtime_fragment() {
                        return super::runtime_members::parse_generic_call(tokens, pos, span, name, args);
                    }
                    name = name.with_written_type_arguments(&args);
                }
            }
            _ => {}
        }
    }
    let name = name;
    // PHP's legacy `array(...)` construct is an array literal, not a call:
    // its elements may use `key => value` pairs that call arguments reject. Only the
    // unqualified spelling is the keyword; `\array(...)` is an ordinary qualified call.
    if name.kind == crate::syntax::names::NameKind::Unqualified
        && name.parts.len() == 1
        && name.parts[0].eq_ignore_ascii_case("array")
        && *pos < tokens.len()
        && tokens[*pos].0 == Token::LParen
    {
        return super::prefix::parse_legacy_array_literal(tokens, pos, span);
    }
    // `exit` and `die` are language constructs whose parentheses are optional: a bare `exit;`
    // is `exit()`. Read as a name it became a reference to the undefined constant `exit`, which
    // throws instead of ending the script -- and, since no branch ending in it was terminal,
    // `if ($u === false) { exit; }` stopped narrowing `$u` for the statements after it.
    if !validation_only()
        && name.parts.len() == 1
        && (name.parts[0].eq_ignore_ascii_case("exit") || name.parts[0].eq_ignore_ascii_case("die"))
        && !(*pos < tokens.len() && tokens[*pos].0 == Token::LParen)
    {
        return Ok(Expr::new(
            ExprKind::FunctionCall {
                name,
                args: Vec::new(),
            },
            span,
        ));
    }
    if validation_only()
        && name.kind == crate::syntax::names::NameKind::Unqualified
        && name.parts.len() == 1
        && name.parts[0].eq_ignore_ascii_case("array")
    {
        // Unqualified `array` is a reserved array-literal keyword, never a constant or function
        // name; anything other than `array(` is a parse error. Qualified names such as
        // `\array` and `namespace\array` keep their ordinary constant/call meaning.
        return Err(CompileError::new(
            tokens.get(*pos).map_or(span, |(_, metadata)| metadata.span),
            "array must be followed by '('",
        ));
    }
    // `buffer_new<T>` is elephc-only syntax: PHP reads the angle brackets as comparisons, so
    // TOKEN_PARSE leaves the expression to its own rules. `buffer_new<>` lexes as the single
    // `<>` token (PHP's `!=` alias).
    if !validation_only() && name.parts.len() == 1
        && name.parts[0] == "buffer_new"
        && *pos < tokens.len()
        && tokens[*pos].0 == Token::LessGreater
    {
        return Err(CompileError::new(
            span,
            "Expected buffer element type after 'buffer_new<'",
        ));
    }
    if !validation_only() && name.parts.len() == 1
        && name.parts[0] == "buffer_new"
        && *pos < tokens.len()
        && tokens[*pos].0 == Token::Less
    {
        let mut args = parse_type_arguments_only(tokens, pos, span)?;
        if args.len() != 1 {
            return Err(CompileError::new(span, "Expected one buffer element type"));
        }
        let element_type = args.remove(0);
        if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
            return Err(CompileError::new(span, "Expected '(' after buffer_new<T>"));
        }
        *pos += 1;
        let len = parse_expr(tokens, pos)?;
        if *pos >= tokens.len() || tokens[*pos].0 != Token::RParen {
            return Err(CompileError::new(
                span,
                "Expected ')' after buffer_new length",
            ));
        }
        *pos += 1;
        return Ok(Expr::new(
            ExprKind::BufferNew {
                element_type,
                len: Box::new(len),
            },
            span,
        ));
    }
    // `ptr_cast<>` lexes as the single `<>` token (PHP's `!=` alias), so the empty
    // type list is recognized here to keep reporting the missing type name.
    if !validation_only() && name.parts.len() == 1
        && name.parts[0] == "ptr_cast"
        && *pos < tokens.len()
        && tokens[*pos].0 == Token::LessGreater
    {
        return Err(CompileError::new(
            span,
            "Expected type name after 'ptr_cast<'",
        ));
    }
    // `ptr_cast<T>(...)` is elephc-only syntax: PHP reads the angle brackets as comparisons
    // and rejects the chain, so TOKEN_PARSE must leave the expression to its own rules.
    if !validation_only() && name.parts.len() == 1
        && name.parts[0] == "ptr_cast"
        && *pos < tokens.len()
        && tokens[*pos].0 == Token::Less
    {
        *pos += 1;
        let target_name = parse_name(tokens, pos, span, "Expected type name after 'ptr_cast<'")?;
        // Keep the leading `\` of a fully qualified target: the name resolver applies the current
        // namespace to every other spelling, so `ptr_cast<\Pair>` must stay distinguishable.
        let target_type = if target_name.is_fully_qualified() {
            format!("\\{}", target_name.as_canonical())
        } else {
            target_name.as_canonical()
        };
        if *pos >= tokens.len() || tokens[*pos].0 != Token::Greater {
            return Err(CompileError::new(span, "Expected '>' after ptr_cast<T"));
        }
        *pos += 1;
        if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
            return Err(CompileError::new(span, "Expected '(' after ptr_cast<T>"));
        }
        *pos += 1;
        let expr = parse_expr(tokens, pos)?;
        if *pos >= tokens.len() || tokens[*pos].0 != Token::RParen {
            return Err(CompileError::new(
                span,
                "Expected ')' after ptr_cast argument",
            ));
        }
        *pos += 1;
        return Ok(Expr::new(
            ExprKind::PtrCast {
                target_type,
                expr: Box::new(expr),
            },
            span,
        ));
    }
    if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
        *pos += 1;
        parse_function_call_or_callable(tokens, pos, span, name)
    } else if *pos < tokens.len() && tokens[*pos].0 == Token::DoubleColon {
        crate::syntax::parser::runtime_templates::record_reference(&name, span);
        *pos += 1;
        // Built once so every form below — method call, property, constant, `::class` — agrees
        // about whether this receiver is generic.
        let receiver = static_receiver(name, static_type_args);
        if crate::syntax::parser::runtime_fragment() && super::runtime_members::has_computed_name(tokens, *pos) {
            return super::runtime_members::parse_static_member(tokens, pos, span, RuntimeClassReceiver::Named(receiver));
        }
        if matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::Dollar)) {
            let property = super::calls::parse_dynamic_static_property_name(tokens, pos, span)?;
            return Ok(Expr::new(
                ExprKind::DynamicStaticPropertyAccess {
                    receiver: receiver.clone(),
                    property: Box::new(property),
                },
                span,
            ));
        }
        if let Some(expr) = super::calls::parse_braced_static_member(tokens, pos, span, &receiver)? {
            return Ok(expr);
        }
        let member = match tokens.get(*pos).map(|(token, _)| token) {
            Some(Token::Variable(property)) => {
                let property = property.clone();
                *pos += 1;
                if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
                    // `C::$method(args)` is a dynamic static method call. Desugar to
                    // `call_user_func([C::class, $method], ...args)` so it reuses the runtime
                    // dynamic-dispatch path, exactly like the variable-receiver form `$c::$m()`.
                    *pos += 1; // consume '('
                    let dynamic_args = parse_args(tokens, pos, span)?;
                    let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                    let receiver = Expr::new(
                        ExprKind::ClassConstant {
                            receiver: receiver.clone(),
                        },
                        span,
                    );
                    let method_expr = Expr::new(ExprKind::Variable(property), span);
                    if crate::syntax::parser::expr::pratt::has_named_args(&dynamic_args) {
                        let target =
                            Expr::new(ExprKind::ArrayLiteral(vec![receiver, method_expr]), span);
                        return Ok(crate::syntax::parser::expr::pratt::named_args_dynamic_call(
                            target,
                            &dynamic_args,
                            span,
                        ));
                    }
                    let mut call_args =
                        vec![Expr::new(ExprKind::ArrayLiteral(vec![receiver, method_expr]), span)];
                    call_args.extend(dynamic_args);
                    return Ok(Expr::new(
                        ExprKind::FunctionCall {
                            name: crate::syntax::names::Name::unqualified("call_user_func"),
                            args: call_args,
                        },
                        span,
                    ));
                }
                return Ok(Expr::new(
                    ExprKind::StaticPropertyAccess {
                        receiver: receiver.clone(),
                        property,
                    },
                    span,
                ));
            }
            Some(Token::Class) => {
                crate::syntax::parser::tokenizer_feedback::record(&tokens[*pos].1, "class");
                *pos += 1;
                if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
                    // `A::class(...)` calls a static method literally named `class`; the
                    // class-name fetch is only the parenthesis-free `A::class`.
                    *pos += 1;
                    let args = parse_args(tokens, pos, span)?;
                    let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                    return Ok(Expr::new(
                        ExprKind::StaticMethodCall {
                            receiver: receiver.clone(),
                            method: "class".to_string(),
                            args,
                        },
                        span,
                    ));
                }
                return Ok(Expr::new(
                    ExprKind::ClassConstant {
                        receiver: receiver.clone(),
                    },
                    span,
                ));
            }
            // PHP 8 allows semi-reserved keywords as static method / class-constant names
            // (e.g. `Foo::self()`, `Foo::print`); `class` and `$var` are handled above.
            Some(t)
                if crate::syntax::parser::keyword_name::bareword_name_from_token(t, &tokens[*pos].1)
                    .is_some() =>
            {
                let member =
                    crate::syntax::parser::keyword_name::bareword_name_from_token(t, &tokens[*pos].1)
                        .unwrap();
                *pos += 1;
                member
            }
            _ => return Err(CompileError::new(span, "Expected member name after '::'")),
        };
        if crate::syntax::parser::runtime_fragment() {
            if let Some(call) = super::runtime_members::try_parse_static_generic_method(tokens, pos, span, &receiver, &member)? {
                return Ok(call);
            }
        }
        if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
            *pos += 1;
            if parse_first_class_callable_parens(tokens, pos)? {
                Ok(Expr::new(
                    ExprKind::FirstClassCallable(CallableTarget::StaticMethod {
                        receiver: receiver.clone(),
                        method: member,
                    }),
                    span,
                ))
            } else {
                let args = parse_args(tokens, pos, span)?;
                let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                Ok(Expr::new(
                    ExprKind::StaticMethodCall {
                        receiver: receiver.clone(),
                        method: member,
                        args,
                    },
                    span,
                ))
            }
        } else {
            // `Foo::BAR` (no parens) is either an enum case access or a
            // user-declared class constant. Disambiguation is done by the
            // type checker, which falls back from enum lookup to class const.
            Ok(Expr::new(
                ExprKind::ScopedConstantAccess {
                    receiver: receiver.clone(),
                    name: member,
                },
                span,
            ))
        }
    } else if name.parts.len() == 1
        && (name.parts[0].eq_ignore_ascii_case("exit") || name.parts[0].eq_ignore_ascii_case("die"))
        && matches!(
            tokens.get(*pos).map(|(token, _)| token),
            Some(
                Token::Semicolon
                    | Token::RParen
                    | Token::RBracket
                    | Token::RBrace
                    | Token::Comma
                    | Token::InlineHtml(_)
                    | Token::Eof
            )
        )
    {
        // `exit`/`die` are language constructs and may be written without parentheses when
        // they take no argument (`exit;`, `exit ?>`). Lower the bare form to the call the
        // checker already handles; an argument still requires parentheses, as in PHP.
        Ok(Expr::new(
            ExprKind::FunctionCall { name, args: Vec::new() },
            span,
        ))
    } else {
        Ok(Expr::new(ExprKind::ConstRef(name), span))
    }
}

/// Parses a PHP `new` object construction: `new Class(...)`, `new self(...)`, `new static(...)`, or `new parent(...)`.
/// Consumes the `new` keyword, then handles late-static-binding receivers (`self`/`static`/`parent`) separately from class-name construction.
/// Returns `NewScopedObject` for the former and `NewObject` for the latter.
pub(super) fn parse_new_object(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    *pos += 1;

    // PHP 8.0 allows attributes directly before an anonymous class: `new #[A] class {}`.
    if validation_only() {
        let attributes_start = *pos;
        crate::syntax::parser::consume_attribute_lists(tokens, pos)?;
        // Attributes are only legal on the anonymous class form; `new #[A] Foo()` is a parse
        // error (`unexpected identifier "Foo", expecting "class"`).
        if *pos != attributes_start
            && !matches!(
                tokens.get(*pos).map(|(token, _)| token),
                Some(Token::Class | Token::ReadOnly)
            )
        {
            return Err(CompileError::new(
                tokens.get(*pos).map_or(span, |(_, metadata)| metadata.span),
                "Expected 'class' after new attributes",
            ));
        }
    }

    // `new class { ... }` / `new readonly class { ... }` — anonymous class. The body is hoisted
    // to a synthetic top-level class and this becomes `new <synthetic name>(args)`.
    let anonymous_readonly = matches!(tokens.get(*pos).map(|(t, _)| t), Some(Token::ReadOnly))
        && matches!(tokens.get(*pos + 1).map(|(t, _)| t), Some(Token::Class));
    if anonymous_readonly {
        *pos += 1; // consume `readonly`; `parse_anonymous_class` consumes `class`
    }
    if matches!(tokens.get(*pos).map(|(t, _)| t), Some(Token::Class)) {
        return parse_anonymous_class(tokens, pos, span, anonymous_readonly);
    }

    // `new self()`, `new static()`, `new parent()` — late-static-binding
    // factory pattern. Parsed as a NewScopedObject so codegen can apply LSB
    // for `static`.
    let scoped_receiver = match tokens.get(*pos).map(|(t, _)| t) {
        Some(Token::Self_) => Some(StaticReceiver::Self_),
        Some(Token::Static) => Some(StaticReceiver::Static),
        Some(Token::Parent) => Some(StaticReceiver::Parent),
        _ => None,
    };
    if let Some(receiver) = scoped_receiver {
        if validation_only() && matches!(tokens.get(*pos + 1).map(|(t, _)| t), Some(Token::DoubleColon))
            && matches!(tokens.get(*pos + 2).map(|(t, _)| t), Some(Token::Variable(_)))
        {
            // `new self::$name`: the class name is a static property. Only index and
            // constructor suffixes follow it, so a later `=` sees a construction, not a
            // writable property.
            let args = parse_new_class_suffixes(tokens, pos, 3, span)?;
            return Ok(Expr::new(
                ExprKind::NewDynamic {
                    name_expr: Box::new(Expr::new(ExprKind::Null, span)),
                    args,
                },
                span,
            ));
        }
        *pos += 1;
        if let Some(name_expr) = parse_new_static_property_reference(tokens, pos, &receiver)? {
            return finish_new_dynamic(tokens, pos, name_expr, span);
        }
        if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
            reject_parenthesis_free_new_postfix(tokens, *pos)?;
            return Ok(Expr::new(
                ExprKind::NewScopedObject { receiver, args: Vec::new() },
                span,
            ));
        }
        *pos += 1;
        let args = parse_args(tokens, pos, span)?;
        let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
        return Ok(Expr::new(
            ExprKind::NewScopedObject { receiver, args },
            span,
        ));
    }

    if validation_only() && matches!(tokens.get(*pos).map(|(t, _)| t), Some(Token::This))
        && matches!(
            tokens.get(*pos + 1).map(|(t, _)| t),
            Some(Token::Arrow | Token::QuestionArrow | Token::LBracket | Token::DoubleColon)
        )
    {
        // `new $this->_class(...)`: consume only the class-name chain, so a later `=` is
        // checked against a construction rather than a writable element.
        let args = parse_new_dynamic_chain(tokens, pos, span)?;
        return Ok(Expr::new(
            ExprKind::NewDynamic {
                name_expr: Box::new(Expr::new(ExprKind::Null, span)),
                args,
            },
            span,
        ));
    }

    // `new $variable(args)` — the class name is held in a variable; we'll
    // resolve it through the runtime class table at codegen time.
    if validation_only()
        && matches!(tokens.get(*pos), Some((Token::Variable(_), _)))
        && (matches!(
            tokens.get(*pos + 1).map(|(t, _)| t),
            Some(Token::Arrow | Token::QuestionArrow | Token::LBracket)
        ) || (matches!(tokens.get(*pos + 1).map(|(t, _)| t), Some(Token::DoubleColon))
            && matches!(tokens.get(*pos + 2).map(|(t, _)| t), Some(Token::Variable(_)))))
    {
        // `new $this->factory`, `new $classes[0]`, `new $class::$name` and their
        // constructor calls: consume only the class-name chain, never a following `=`.
        let args = parse_new_dynamic_chain(tokens, pos, span)?;
        return Ok(Expr::new(
            ExprKind::NewDynamic {
                name_expr: Box::new(Expr::new(ExprKind::Null, span)),
                args,
            },
            span,
        ));
    }

    // A dynamic class name may dereference a variable through array offsets or properties.
    // PHP's `new_variable` production starts from any `simple_variable`, and `$this` is one of
    // them: `new $this->options['matcher_class'](...)` is how Symfony's routing component picks
    // its matcher class. `$this` lexes as its own token rather than `Token::Variable`, so a base
    // matched only against `Token::Variable` sends every `new $this->…` down the class-name path
    // and rejects the whole file.
    if let Some(base) = new_variable_base(tokens, *pos) {
        *pos += 1;
        let name_expr = parse_new_variable_chain(tokens, pos, base)?;
        if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
            reject_dynamic_new_class_reference(tokens, *pos)?;
            return Ok(Expr::new(
                ExprKind::NewDynamic {
                    name_expr: Box::new(name_expr),
                    args: Vec::new(),
                },
                span,
            ));
        }
        *pos += 1;
        let args = parse_args(tokens, pos, span)?;
        let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
        return Ok(Expr::new(
            ExprKind::NewDynamic {
                name_expr: Box::new(name_expr),
                args,
            },
            span,
        ));
    }

    // `new (expression)(args)` — PHP 8.0's parenthesized class-name reference. The parentheses
    // are unambiguous here: no other `new` form starts with one, and what they hold is an ordinary
    // expression evaluated to a class name or object. Twig's
    // `BinaryOperatorExpressionParser::parse` is `new ($this->nodeClass)($left, $right, …)`.
    if matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::LParen)) {
        *pos += 1;
        let name_expr = parse_expr(tokens, pos)?;
        if *pos >= tokens.len() || tokens[*pos].0 != Token::RParen {
            return Err(CompileError::new(span, "Expected ')' after new class expression"));
        }
        *pos += 1;
        if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
            reject_dynamic_new_class_reference(tokens, *pos)?;
            return Ok(Expr::new(
                ExprKind::NewDynamic {
                    name_expr: Box::new(name_expr),
                    args: Vec::new(),
                },
                span,
            ));
        }
        *pos += 1;
        let args = parse_args(tokens, pos, span)?;
        let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
        return Ok(Expr::new(
            ExprKind::NewDynamic {
                name_expr: Box::new(name_expr),
                args,
            },
            span,
        ));
    }

    if (validation_only() || crate::syntax::parser::runtime_fragment())
        && matches!(tokens.get(*pos).map(|(t, _)| t), Some(Token::LParen))
    {
        // `new (expr)` / `new (expr)(args)` — the group is the class-name expression and only
        // constructor parentheses may follow it.
        *pos += 1;
        let class_expr = parse_expr(tokens, pos)?;
        expect_token(
            tokens,
            pos,
            &Token::RParen,
            "Expected ')' after new class expression",
        )?;
        let args = if matches!(tokens.get(*pos).map(|(t, _)| t), Some(Token::LParen)) {
            *pos += 1;
            parse_args(tokens, pos, span)?
        } else if matches!(
            tokens.get(*pos).map(|(t, _)| t),
            Some(Token::Arrow | Token::QuestionArrow | Token::LBracket | Token::DoubleColon)
        ) {
            return Err(CompileError::new(
                tokens[*pos].1.span,
                "Unexpected postfix after a parenthesized new class expression",
            ));
        } else {
            Vec::new()
        };
        let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
        return Ok(Expr::new(
            ExprKind::NewDynamic {
                name_expr: Box::new(class_expr),
                args,
            },
            span,
        ));
    }
    let name_start = *pos;
    let class_name = parse_name(tokens, pos, span, "Expected class name after 'new'")?;
    crate::syntax::parser::runtime_templates::record_reference(&class_name, tokens[name_start].1.span);
    let (class_name, type_args) = if crate::syntax::parser::runtime_fragment()
        && crate::syntax::parser::stmt::type_arguments_end(tokens, *pos).is_none()
    {
        (class_name, Vec::new())
    } else {
        crate::syntax::parser::stmt::parse_inherited_name_at(tokens, pos, span, &class_name)?
    };
    if validation_only() && matches!(tokens.get(*pos).map(|(t, _)| t), Some(Token::DoubleColon))
        && matches!(tokens.get(*pos + 1).map(|(t, _)| t), Some(Token::Variable(_)))
    {
        // `new A::$name(...)` class-name chains; `new A::B(...)` is not PHP grammar.
        let args = parse_new_class_suffixes(tokens, pos, 2, span)?;
        return Ok(Expr::new(
            ExprKind::NewDynamic {
                name_expr: Box::new(Expr::new(ExprKind::Null, span)),
                args,
            },
            span,
        ));
    }
    if type_args.is_empty() {
        let named_receiver = StaticReceiver::Named(class_name.clone());
        if let Some(name_expr) =
            parse_new_static_property_reference(tokens, pos, &named_receiver)?
        {
            return finish_new_dynamic(tokens, pos, name_expr, span);
        }
    }
    if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
        reject_parenthesis_free_new_postfix(tokens, *pos)?;
        return Ok(Expr::new(
            new_object_kind(class_name, type_args, Vec::new()),
            span,
        ));
    }
    *pos += 1;
    let args = parse_args(tokens, pos, span)?;
    let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
    Ok(Expr::new(new_object_kind(class_name, type_args, args), span))
}

/// Builds a static receiver, generic or not.
///
/// Written once so `Box<int>::of()`, `Box<int>::COUNT` and `Box<int>::class` cannot disagree
/// about when a receiver carries type arguments.
fn static_receiver(name: Name, type_args: Vec<TypeExpr>) -> StaticReceiver {
    if type_args.is_empty() {
        return StaticReceiver::Named(name);
    }
    StaticReceiver::Generic(TypeExpr::GenericClass {
        name,
        args: type_args,
    })
}

/// Builds the construction node for `new Name(...)`, generic or not.
///
/// Written once so the parenthesis-free form and the ordinary form cannot disagree about when a
/// construction is generic.
fn new_object_kind(class_name: Name, type_args: Vec<TypeExpr>, args: Vec<Expr>) -> ExprKind {
    if type_args.is_empty() {
        return ExprKind::NewObject { class_name, args };
    }
    ExprKind::NewGeneric {
        class_type: TypeExpr::GenericClass {
            name: class_name,
            args: type_args,
        },
        args,
    }
}

/// Parses a static property used as a `new` class name: `new static::$builder(...)`.
///
/// PHP's `new_variable` production includes `class_name '::' simple_variable`, so the class a
/// `new` instantiates may be the VALUE of a static property, optionally dereferenced further
/// (`new self::$map['key'](...)`). Laravel's `Application::configure()` is
/// `new static::$applicationBuilder(new static($basePath))`. Without this form the parser saw
/// `new static` followed by `::` and refused the whole file. Returns `None`, consuming nothing,
/// when the tokens at `pos` are not `:: $name`, so `new static` / `new Foo(...)` are unchanged.
fn parse_new_static_property_reference(
    tokens: &[SpannedToken],
    pos: &mut usize,
    receiver: &StaticReceiver,
) -> Result<Option<Expr>, CompileError> {
    if !matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::DoubleColon)) {
        return Ok(None);
    }
    let Some((Token::Variable(property), metadata)) = tokens.get(*pos + 1) else {
        return Ok(None);
    };
    let property_span = metadata.span;
    let base = Expr::new(
        ExprKind::StaticPropertyAccess {
            receiver: receiver.clone(),
            property: property.clone(),
        },
        property_span,
    );
    *pos += 2;
    parse_new_variable_chain(tokens, pos, base).map(Some)
}

/// Finishes a `new` whose class is named by an expression: optional constructor arguments, then
/// a `NewDynamic` node. Rejects a parenthesis-free form followed by a member access, as PHP does.
fn finish_new_dynamic(
    tokens: &[SpannedToken],
    pos: &mut usize,
    name_expr: Expr,
    span: Span,
) -> Result<Expr, CompileError> {
    if *pos >= tokens.len() || tokens[*pos].0 != Token::LParen {
        reject_dynamic_new_class_reference(tokens, *pos)?;
        return Ok(Expr::new(
            ExprKind::NewDynamic {
                name_expr: Box::new(name_expr),
                args: Vec::new(),
            },
            span,
        ));
    }
    *pos += 1;
    let args = parse_args(tokens, pos, span)?;
    let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
    Ok(Expr::new(
        ExprKind::NewDynamic {
            name_expr: Box::new(name_expr),
            args,
        },
        span,
    ))
}

/// Returns the `simple_variable` a dynamic `new` class name dereferences from, if the token at
/// `pos` starts one.
///
/// PHP's `new_variable` production bottoms out in `simple_variable`, which covers both a plain
/// `$name` and `$this`; the two differ only in how they lex.
fn new_variable_base(tokens: &[SpannedToken], pos: usize) -> Option<Expr> {
    match tokens.get(pos) {
        Some((Token::Variable(name), metadata)) => {
            Some(Expr::new(ExprKind::Variable(name.clone()), metadata.span))
        }
        Some((Token::This, metadata)) => Some(Expr::new(ExprKind::This, metadata.span)),
        _ => None,
    }
}

/// Parses array-offset and property dereferences used as a dynamic `new` class name.
fn parse_new_variable_chain(
    tokens: &[SpannedToken],
    pos: &mut usize,
    base: Expr,
) -> Result<Expr, CompileError> {
    let mut expression = base;
    loop {
        match tokens.get(*pos).map(|(token, _)| token) {
            Some(Token::LBracket) => {
                let bracket_span = tokens[*pos].1.span;
                *pos += 1;
                let index = parse_expr(tokens, pos)?;
                if *pos >= tokens.len() || tokens[*pos].0 != Token::RBracket {
                    return Err(CompileError::new(bracket_span, "Expected ']'"));
                }
                *pos += 1;
                expression = Expr::new(
                    ExprKind::ArrayAccess {
                        array: Box::new(expression),
                        index: Box::new(index),
                    },
                    bracket_span,
                );
            }
            Some(Token::Arrow) => {
                let arrow_span = tokens[*pos].1.span;
                *pos += 1;
                expression = match parse_object_member(tokens, pos, arrow_span, false)? {
                    ObjectMember::Named(property) => Expr::new(
                        ExprKind::PropertyAccess {
                            object: Box::new(expression),
                            property,
                        },
                        arrow_span,
                    ),
                    ObjectMember::Dynamic(property) => Expr::new(
                        ExprKind::DynamicPropertyAccess {
                            object: Box::new(expression),
                            property: Box::new(property),
                        },
                        arrow_span,
                    ),
                };
            }
            // `new $object::$class`: the static property of the object's class names the class.
            Some(Token::DoubleColon)
                if crate::syntax::parser::runtime_fragment()
                    && matches!(tokens.get(*pos + 1), Some((Token::Variable(_), _))) =>
            {
                let colon_span = tokens[*pos].1.span;
                let Some((Token::Variable(property), _)) = tokens.get(*pos + 1) else { unreachable!() };
                let property = property.clone();
                *pos += 2;
                expression = Expr::new(
                    ExprKind::Runtime(Box::new(crate::syntax::parser::ast::RuntimeExpr::StaticMember {
                        class: crate::syntax::parser::ast::RuntimeClassReceiver::Computed(expression),
                        member: crate::syntax::parser::ast::RuntimeClassMember::Property(property),
                    })),
                    colon_span,
                );
            }
            _ => break,
        }
    }
    Ok(expression)
}

/// Rejects postfix access that would otherwise bind to `new Foo` without constructor parentheses.
fn reject_parenthesis_free_new_postfix(
    tokens: &[SpannedToken],
    pos: usize,
) -> Result<(), CompileError> {
    if let Some((token, token_span)) = tokens.get(pos) {
        if is_new_without_parens_postfix(token) {
            return Err(CompileError::new(
                token_span.span,
                "Parentheses are required before accessing a parenthesis-free new expression",
            ));
        }
    }
    Ok(())
}

/// Rejects unsupported dynamic class-name references before they become object postfix access.
fn reject_dynamic_new_class_reference(
    tokens: &[SpannedToken],
    pos: usize,
) -> Result<(), CompileError> {
    if let Some((token, token_span)) = tokens.get(pos) {
        if is_new_without_parens_postfix(token) {
            return Err(CompileError::new(
                token_span.span,
                "Dynamic class-name expressions after 'new' are not supported",
            ));
        }
    }
    Ok(())
}

/// Returns true for postfix tokens that cannot follow a parenthesis-free `new Foo` in PHP.
fn is_new_without_parens_postfix(token: &Token) -> bool {
    matches!(
        token,
        Token::Arrow | Token::QuestionArrow | Token::DoubleColon | Token::LBracket
    )
}
