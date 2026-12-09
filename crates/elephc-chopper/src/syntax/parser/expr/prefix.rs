//! Purpose:
//! Parses prefix and primary PHP expressions before Pratt suffix handling takes over.
//! Covers literals, variables, names, arrays, magic constants, unary operators, and grouped expressions.
//!
//! Called from:
//! - `crate::syntax::parser::expr::pratt::parse_expr_bp()`.
//!
//! Key details:
//! - `__LINE__` is lowered at parse time while other magic constants remain AST nodes for later context passes.

use crate::syntax::parser::validation_only;
use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::names::Name;
use crate::syntax::parser::ast::{
    ArrayEntry, BinOp, Expr, ExprKind, MagicConstant, RuntimeExpr, StaticReceiver,
};
use crate::syntax::span::Span;

use super::calls::{
    dynamic_first_class_callable, parse_first_class_callable_parens, parse_scoped_static_call, peek_cast,
};
use super::prefix_complex::{
    parse_arrow_closure, parse_attributed_closure, parse_closure, parse_function_call_or_callable,
    parse_match_expr, parse_named_expr, parse_new_object,
};
use super::pratt::parse_expr_bp;
use super::{parse_args, parse_expr};

/// Parses a prefix (unary or primary) PHP expression and returns the resulting AST node.
/// Dispatched from `parse_expr_bp` for the leftmost expression in a binding-power loop.
/// Advances `pos` past all tokens consumed by the prefix; the caller continues with the
/// remaining token stream. Returns an error on unexpected end of input or unrecognized tokens.
pub(super) fn parse_prefix(
    tokens: &[SpannedToken],
    pos: &mut usize,
) -> Result<Expr, CompileError> {
    if *pos >= tokens.len() {
        let span = tokens
            .last()
            .map(|(_, metadata)| metadata.span)
            .unwrap_or(Span::dummy());
        return Err(CompileError::new(span, "Unexpected end of input"));
    }

    let span = tokens[*pos].1.span;

    // Predefined tokens remain name segments before namespace or class access.
    if crate::syntax::parser::stmt::token_as_import_name(&tokens[*pos].0, &tokens[*pos].1).is_some()
        && matches!(tokens.get(*pos + 1), Some((Token::Backslash | Token::DoubleColon, _)))
    {
        return parse_named_expr(tokens, pos, span);
    }

    // `\PHP_EOL`, `\PHP_INT_MAX`, `\M_PI`, `\true`...: the lexer turns these predefined
    // constants into dedicated tokens, so the name parser never sees an identifier after the `\`
    // (#1307). The fully qualified spelling names the same global constant, so it parses as the
    // bare token. The few that stay constant references keep their fully qualified kind, so a
    // namespace-local constant of the same name can never shadow them.
    if tokens[*pos].0 == Token::Backslash {
        if let Some((next, metadata)) = tokens.get(*pos + 1) {
            let literal_constant = matches!(next, Token::True | Token::False | Token::Null);
            let continues_name = matches!(
                tokens.get(*pos + 2),
                Some((Token::Backslash | Token::DoubleColon | Token::LParen, _))
            );
            if literal_constant
                || (crate::syntax::parser::stmt::token_as_import_name(next, metadata).is_some()
                    && !continues_name)
            {
                *pos += 1;
                let mut expr = parse_prefix(tokens, pos)?;
                if let ExprKind::ConstRef(name) = &expr.kind {
                    if name.kind == crate::syntax::names::NameKind::Unqualified {
                        expr.kind = ExprKind::ConstRef(Name::from_parts(
                            crate::syntax::names::NameKind::FullyQualified,
                            name.parts.clone(),
                        ));
                    }
                }
                // The expression starts at the `\`, so diagnostics point at the whole name.
                expr.span = Span::with_end_from(span, expr.span);
                return Ok(expr);
            }
        }
    }

    // `readonly()` is a legal function call even though the lexer classifies the spelling as
    // the readonly modifier. Only the call shape is a name; a bare `readonly` stays a keyword.
    if tokens[*pos].0 == Token::ReadOnly
        && matches!(tokens.get(*pos + 1), Some((Token::LParen, _)))
    {
        crate::syntax::parser::tokenizer_feedback::record(&tokens[*pos].1, "readonly");
        let name = Name::from_parts(
            crate::syntax::names::NameKind::Unqualified,
            vec!["readonly".to_string()],
        );
        *pos += 2; // consume `readonly` and `(`
        return parse_function_call_or_callable(tokens, pos, span, name);
    }

    match &tokens[*pos].0 {
        Token::Plus if crate::syntax::parser::runtime_fragment() => parse_unary(tokens, pos, span, |inner| {
            ExprKind::Runtime(Box::new(RuntimeExpr::UnaryPlus(*inner)))
        }, 35),
        Token::Plus => parse_unary(tokens, pos, span, unary_plus, 35),
        Token::Minus => parse_unary(tokens, pos, span, ExprKind::Negate, 35),
        Token::Bang => parse_unary(tokens, pos, span, ExprKind::Not, 35),
        Token::Tilde => parse_unary(tokens, pos, span, ExprKind::BitNot, 35),
        Token::At => parse_unary(tokens, pos, span, ExprKind::ErrorSuppress, 35),
        Token::Print => {
            let binding_power = if crate::syntax::parser::runtime_fragment() { 0 } else { 7 };
            parse_unary(tokens, pos, span, ExprKind::Print, binding_power)
        }
        Token::Throw => parse_unary(tokens, pos, span, ExprKind::Throw, 0),
        Token::Clone => parse_clone(tokens, pos, span),
        Token::True => parse_simple(tokens, pos, span, ExprKind::BoolLiteral(true)),
        Token::False => parse_simple(tokens, pos, span, ExprKind::BoolLiteral(false)),
        Token::Null => parse_simple(tokens, pos, span, ExprKind::Null),
        Token::Inf => parse_simple(tokens, pos, span, ExprKind::FloatLiteral(f64::INFINITY)),
        Token::Nan => parse_simple(tokens, pos, span, ExprKind::FloatLiteral(f64::NAN)),
        Token::PhpIntMax => parse_simple(tokens, pos, span, ExprKind::IntLiteral(i64::MAX)),
        Token::PhpIntMin => parse_simple(tokens, pos, span, ExprKind::IntLiteral(i64::MIN)),
        Token::PhpFloatMax => parse_simple(tokens, pos, span, ExprKind::FloatLiteral(f64::MAX)),
        Token::MPi => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(std::f64::consts::PI),
        ),
        Token::ME => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(std::f64::consts::E),
        ),
        Token::MSqrt2 => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(std::f64::consts::SQRT_2),
        ),
        Token::MPi2 => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(std::f64::consts::FRAC_PI_2),
        ),
        Token::MPi4 => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(std::f64::consts::FRAC_PI_4),
        ),
        Token::MLog2e => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(std::f64::consts::LOG2_E),
        ),
        Token::MLog10e => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(std::f64::consts::LOG10_E),
        ),
        Token::PhpFloatMin => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(f64::MIN_POSITIVE),
        ),
        Token::PhpFloatEpsilon => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::FloatLiteral(f64::EPSILON),
        ),
        Token::Stdin => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::ConstRef(Name::unqualified("STDIN")),
        ),
        Token::Stdout => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::ConstRef(Name::unqualified("STDOUT")),
        ),
        Token::Stderr => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::ConstRef(Name::unqualified("STDERR")),
        ),
        Token::PhpEol => parse_simple(tokens, pos, span, ExprKind::StringLiteral("\n".to_string())),
        Token::PhpOs => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::ConstRef(Name::unqualified("PHP_OS")),
        ),
        Token::DirectorySeparator => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::StringLiteral("/".to_string()),
        ),
        Token::DunderLine => {
            let kind = if crate::syntax::parser::runtime_fragment() {
                ExprKind::MagicConstant(MagicConstant::Line)
            } else {
                ExprKind::IntLiteral(i64::from(span.line))
            };
            parse_simple(tokens, pos, span, kind)
        }
        Token::DunderDir => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::MagicConstant(MagicConstant::Dir),
        ),
        Token::DunderFile => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::MagicConstant(MagicConstant::File),
        ),
        Token::DunderFunction => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::MagicConstant(MagicConstant::Function),
        ),
        Token::DunderClass => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::MagicConstant(MagicConstant::Class),
        ),
        Token::DunderMethod => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::MagicConstant(MagicConstant::Method),
        ),
        Token::DunderNamespace => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::MagicConstant(MagicConstant::Namespace),
        ),
        Token::DunderTrait => parse_simple(
            tokens,
            pos,
            span,
            ExprKind::MagicConstant(MagicConstant::Trait),
        ),
        Token::PlusPlus => parse_prefix_inc_dec(tokens, pos, span, true),
        Token::MinusMinus => parse_prefix_inc_dec(tokens, pos, span, false),
        Token::StringLiteral(value) => {
            let value = value.clone();
            *pos += 1;
            Ok(Expr::new(ExprKind::StringLiteral(value), span))
        }
        Token::IntLiteral(value) => {
            let value = *value;
            *pos += 1;
            Ok(Expr::new(ExprKind::IntLiteral(value), span))
        }
        Token::FloatLiteral(value) => {
            let value = *value;
            *pos += 1;
            Ok(Expr::new(ExprKind::FloatLiteral(value), span))
        }
        Token::Variable(name) => parse_variable(tokens, pos, span, name.clone()),
        Token::LParen => parse_group_or_cast(tokens, pos, span),
        Token::LBracket => parse_array_literal(tokens, pos, span),
        Token::Match => parse_match_expr(tokens, pos, span),
        Token::Function => parse_closure(tokens, pos, span, false),
        Token::Fn => parse_arrow_closure(tokens, pos, span, false),
        Token::AttrOpen => parse_attributed_closure(tokens, pos, span),
        Token::Identifier(_) | Token::Enum | Token::Backslash => {
            parse_named_expr(tokens, pos, span)
        }
        // `namespace\helper()`, `namespace\LIMIT`, `namespace\Box::make()`: a relative name
        // (#825), resolved against the current namespace by the name parser.
        Token::Namespace if crate::syntax::parser::relative_name_starts_at(tokens, *pos) => {
            if let Some(expr) = parse_relative_constant_token(tokens, pos, span)? {
                return Ok(expr);
            }
            parse_named_expr(tokens, pos, span)
        }
        Token::Self_ => {
            *pos += 1;
            parse_scoped_static_call(tokens, pos, span, StaticReceiver::Self_, "self")
        }
        Token::Static => {
            // `static function() {}` and `static fn() => ...` — closures that
            // do not capture $this. Routed here before parse_scoped_static_call.
            match tokens.get(*pos + 1).map(|(t, _)| t) {
                Some(Token::Function) => {
                    *pos += 1; // consume `static`, leave `function` for parse_closure
                    parse_closure(tokens, pos, span, true)
                }
                Some(Token::Fn) => {
                    *pos += 1; // consume `static`, leave `fn` for parse_arrow_closure
                    parse_arrow_closure(tokens, pos, span, true)
                }
                _ => {
                    *pos += 1;
                    parse_scoped_static_call(tokens, pos, span, StaticReceiver::Static, "static")
                }
            }
        }
        Token::Parent => {
            *pos += 1;
            parse_scoped_static_call(tokens, pos, span, StaticReceiver::Parent, "parent")
        }
        Token::New => parse_new_object(tokens, pos, span),
        Token::Include | Token::IncludeOnce | Token::Require | Token::RequireOnce
            if crate::syntax::parser::runtime_fragment() =>
        {
            Ok(crate::syntax::parser::stmt::try_parse_value_include(tokens, pos)?
                .expect("matched include keyword"))
        }
        Token::Include | Token::IncludeOnce | Token::Require | Token::RequireOnce if validation_only() => {
            // `include`/`require` are expressions in PHP's grammar; the compiler lowers
            // them only as statements.
            *pos += 1;
            let _ = parse_expr(tokens, pos)?;
            Ok(Expr::new(ExprKind::Null, span))
        }
        Token::Include | Token::IncludeOnce | Token::Require | Token::RequireOnce => {
            Ok(crate::syntax::parser::stmt::try_parse_value_include(tokens, pos)?
                .expect("include keyword guarantees a value-include expression"))
        }
        // `$this(...)` invokes the current object exactly like `($this)(...)`: through
        // `__invoke` only. A plain `__invoke` method call would fall back to `__call`, which PHP
        // never does for an object invocation.
        Token::This if matches!(tokens.get(*pos + 1), Some((Token::LParen, _))) => {
            let this = Expr::new(ExprKind::This, span);
            *pos += 2;
            if parse_first_class_callable_parens(tokens, pos)? {
                let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                return Ok(dynamic_first_class_callable(this, span));
            }
            let args = parse_args(tokens, pos, span)?;
            let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
            Ok(Expr::new(
                ExprKind::ExprCall {
                    callee: Box::new(this),
                    args,
                },
                span,
            ))
        }
        Token::This => parse_simple(tokens, pos, span, ExprKind::This),
        Token::Yield => parse_yield(tokens, pos, span),
        Token::Dollar => {
            let name = crate::syntax::parser::variable_variables::parse_name_operand(tokens, pos, span)?;
            Ok(crate::syntax::parser::variable_variables::read(name, span))
        }
        other => Err(CompileError::new(
            span,
            &format!("Unexpected token: {}", other.variant_name()),
        )),
    }
}

/// Parses a relative name whose only segment is a literal or predefined constant the lexer gives
/// its own token: `namespace\PHP_EOL`, `namespace\NAN`, `namespace\true` (#825).
///
/// The name parser reads identifiers only, so these failed with "Expected identifier". In the
/// global namespace the name is exactly the fully qualified `\PHP_EOL`, so it parses through
/// that form and names the global constant. Inside a namespace it names the constant of that
/// namespace (`Demo\NAN`, which a namespaced `const NAN` declares), never the global one, as in
/// PHP. Returns `None`, consuming nothing, for any other relative name, and when `\`, `::` or
/// `(` follows the token: there it is a name segment (`namespace\NAN::class` is the class
/// `Demo\NAN`), as in the fully qualified `\NAN::class` path above.
fn parse_relative_constant_token(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Option<Expr>, CompileError> {
    let Some((token, metadata)) = tokens.get(*pos + 2) else {
        return Ok(None);
    };
    let constant_token = matches!(token, Token::True | Token::False | Token::Null)
        || crate::syntax::parser::stmt::token_as_import_name(token, metadata).is_some();
    let continues_name = matches!(
        tokens.get(*pos + 3),
        Some((Token::Backslash | Token::DoubleColon | Token::LParen, _))
    );
    if !constant_token || continues_name {
        return Ok(None);
    }
    let mut parts = crate::syntax::parser::current_namespace_parts();
    if parts.is_empty() {
        *pos += 1; // `namespace`; the `\` arm above reads the rest as the global constant
        let mut expr = parse_prefix(tokens, pos)?;
        expr.span = Span::with_end_from(span, expr.span);
        return Ok(Some(expr));
    }
    let spelling = token
        .word_spelling(metadata)
        .expect("literal and predefined constant tokens have a word spelling");
    parts.push(spelling.to_string());
    let end = metadata.span;
    *pos += 3;
    Ok(Some(Expr::new(
        ExprKind::ConstRef(Name::from_parts(crate::syntax::names::NameKind::FullyQualified, parts)),
        Span::with_end_from(span, end),
    )))
}

/// Parses `yield` and `yield from` expressions. Consumes the `yield` token and optionally
/// parses a following expression or key => value pair. Returns a `Yield` or `YieldFrom` node
/// using the given span. On end of input or a terminating token, returns bare `Yield { key: None, value: None }`.
fn parse_yield(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    *pos += 1;

    if *pos >= tokens.len() {
        return Ok(Expr::new(
            ExprKind::Yield {
                key: None,
                value: None,
            },
            span,
        ));
    }

    if let Token::Identifier(name) = &tokens[*pos].0 {
        if name.eq_ignore_ascii_case("from") {
            *pos += 1;
            let inner = parse_expr_bp(tokens, pos, 0)?;
            return Ok(Expr::new(ExprKind::YieldFrom(Box::new(inner)), span));
        }
    }

    match &tokens[*pos].0 {
        Token::Semicolon
        | Token::RParen
        | Token::RBracket
        | Token::RBrace
        | Token::Comma
        | Token::Eof => {
            return Ok(Expr::new(
                ExprKind::Yield {
                    key: None,
                    value: None,
                },
                span,
            ));
        }
        _ => {}
    }

    let first = parse_expr_bp(tokens, pos, 0)?;
    if *pos < tokens.len() && tokens[*pos].0 == Token::DoubleArrow {
        *pos += 1;
        let value = parse_expr_bp(tokens, pos, 0)?;
        return Ok(Expr::new(
            ExprKind::Yield {
                key: Some(Box::new(first)),
                value: Some(Box::new(value)),
            },
            span,
        ));
    }
    Ok(Expr::new(
        ExprKind::Yield {
            key: None,
            value: Some(Box::new(first)),
        },
        span,
    ))
}

/// Advances `pos` by one and wraps the given `ExprKind` and `Span` in a new `Expr`.
fn parse_simple(
    _tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    kind: ExprKind,
) -> Result<Expr, CompileError> {
    *pos += 1;
    Ok(Expr::new(kind, span))
}

/// Parses a unary operator expression. Consumes the operator token, advances `pos`,
/// then recursively parses the inner expression with the given binding power `bp` to
/// enforce precedence. The `ctor` function constructs the target `ExprKind` variant
/// (e.g., `Negate`, `Not`, `BitNot`). Returns the wrapped unary expression.
fn parse_unary(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    ctor: fn(Box<Expr>) -> ExprKind,
    bp: u8,
) -> Result<Expr, CompileError> {
    *pos += 1;
    let inner = parse_expr_bp(tokens, pos, bp)?;
    Ok(Expr::new(ctor(Box::new(inner)), span))
}

/// Builds unary plus `+expr` as `expr * 1`, which is exactly what PHP compiles it to
/// (`zend_compile_unary_pm` emits `ZEND_MUL expr, 1`): numeric strings convert to int or
/// float, `null`/`bool` to int, and an operand `*` rejects is rejected the same way.
fn unary_plus(inner: Box<Expr>) -> ExprKind {
    let span = inner.span;
    ExprKind::BinaryOp {
        left: inner,
        op: BinOp::Mul,
        right: Box::new(Expr::new(ExprKind::IntLiteral(1), span)),
    }
}

/// Parses a `clone` expression. PHP 8.5 makes `clone` a regular function, so a `(` right
/// after the keyword starts an ordinary call on the function named `clone` (`clone($o)`,
/// `clone($o, [...])`) or its first-class callable form (`clone(...)`), sharing the general
/// argument parser. Any other operand keeps the historical unary construct, its binding
/// power, and its `ExprKind::Clone` AST shape.
fn parse_clone(tokens: &[SpannedToken], pos: &mut usize, span: Span) -> Result<Expr, CompileError> {
    if matches!(
        tokens.get(*pos + 1).map(|(token, _)| token),
        Some(Token::LParen)
    ) {
        *pos += 2;
        return parse_function_call_or_callable(tokens, pos, span, Name::unqualified("clone"));
    }
    parse_unary(tokens, pos, span, ExprKind::Clone, 35)
}

/// Parses a prefix `++` or `--` increment/decrement operator.
///
/// A BARE variable takes the dedicated `PreIncrement`/`PreDecrement` node, which names the local
/// directly and is what every checker and optimizer pass understands. Anything else — a property,
/// an array element, a static property, and their nesting — is parsed as an l-value and desugared,
/// because those nodes carry a `String` and have nowhere to put a place.
///
/// The variable has to be checked for a FOLLOWING place suffix, not just for being a variable.
/// `++$o->n` starts with `Token::Variable("o")`, and taking the fast path on that alone consumed
/// the name and left `->n` behind, so the increment landed on the object and the checker rejected
/// it with `Cannot increment/decrement $o of type Object("C")` (issue #682). The same happened to
/// `++$b[0]` and `++$m["k"]`. `++$this->n` escaped it only because `$this` is its own token.
#[allow(unreachable_code)]
fn parse_prefix_inc_dec(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    increment: bool,
) -> Result<Expr, CompileError> {
    *pos += 1;
    if validation_only() {
        let operand_start = *pos;
        // `T_INC variable` takes a variable, not a general expression: parse at a binding power
        // above every infix operator so `**`, `??` and `?:` stay outside the operand, while
        // array/property/static suffixes and call parentheses are still consumed. An assignment
        // INSIDE a suffix (`++$a[$i = 0]`) is parsed by the suffix's own expression parser and is
        // valid PHP; an assignment that extends the operand itself (`++$a = 1`) is parsed here
        // only because the target is assignable, and then fails the shape check.
        let operand = super::pratt::parse_prefix_update_operand(tokens, pos)?;
        if super::pratt::parenthesized_expression_covers(tokens, operand_start, *pos)
            || !super::pratt::is_increment_target(&operand)
        {
            // The diagnostic position is the illegal operand; the validation layer reports
            // PHP's own `unexpected integer`/`unexpected token` wording from it.
            return Err(CompileError::new(operand.span, "Invalid increment/decrement target"));
        }
        return Ok(Expr::new(ExprKind::Null, span));
    }
    if *pos < tokens.len() {
        if let Token::Variable(name) = &tokens[*pos].0 {
            if !place_suffix_follows(tokens, *pos + 1) {
                let name = name.clone();
                *pos += 1;
                return Ok(Expr::new(
                    if increment {
                        ExprKind::PreIncrement(name)
                    } else {
                        ExprKind::PreDecrement(name)
                    },
                    span,
                ));
            }
        }
    }
    // Not a bare variable: it may still be an l-value the increment node cannot name,
    // such as `++$this->n` or `++$a[0]`. Parsing it as a unary operand and desugaring is
    // purely additive — every input that reaches here failed to parse before, so the
    // original error stands for anything the desugaring declines (a call, for instance,
    // which cannot be read twice).
    let rewind = *pos;
    let operand = super::pratt::parse_prefix_increment_operand(tokens, pos);
    if let Err(error) = &operand {
        if !increment && error.message == "Cannot use [] for reading" {
            return Err(CompileError::new(span,
                "Pre-decrement on an append dimension is not supported"));
        }
    }
    if let Ok((target, append_kind)) = operand {
        if crate::syntax::parser::runtime_fragment() && super::pratt::is_runtime_write_target(&target) {
            return Ok(super::runtime_members::property_update(
                target, crate::syntax::parser::ast::RuntimeWrite::IncDec { increment, prefix: true }, span,
            ));
        }
        if matches!(append_kind, super::pratt::PrefixIncrementTarget::Append) {
            if !increment {
                return Err(CompileError::new(span,
                    "Pre-decrement on an append dimension is not supported"));
            }
            return Ok(target);
        }
        if matches!(append_kind, super::pratt::PrefixIncrementTarget::AppendProperty) {
            if let Some(error) = super::append_writes::lower_null_property_write(&target, None, span) {
                return Ok(error);
            }
        }
        if let Some(desugared) =
            super::assignment_targets::desugar_lvalue_incdec(target, increment, true, span)
        {
            return Ok(desugared);
        }
    }
    *pos = rewind;
    Err(CompileError::new(
        span,
        if increment {
            "Expected variable after '++'"
        } else {
            "Expected variable after '--'"
        },
    ))
}

/// Reports whether the token at `index` continues a variable into a larger l-value.
///
/// `->`, `?->`, `::` and `[` are the four ways a place extends past its base variable. Seeing one
/// means the prefix increment's real target is that larger place, not the variable itself.
fn place_suffix_follows(tokens: &[SpannedToken], index: usize) -> bool {
    matches!(
        tokens.get(index).map(|token| &token.0),
        Some(Token::Arrow | Token::QuestionArrow | Token::DoubleColon | Token::LBracket)
    )
}

/// The operand standing for `$GLOBALS` in `array_key_exists('<name>', $GLOBALS)` (psysh's
/// `Shell::isIncluded()` asks for `_composer_autoload_path`): `isset($GLOBALS['<name>']) ?
/// ['<name>' => true] : []`, whose key answers the call. `pos` is just past `$GLOBALS`.
///
/// php also answers true for a global holding null, which this reads as absent.
fn globals_key_exists_operand(tokens: &[SpannedToken], pos: usize, span: Span) -> Option<Expr> {
    let token = |offset: usize| tokens.get(pos.checked_sub(offset)?).map(|(token, _)| token);
    if !matches!(tokens.get(pos).map(|(token, _)| token), Some(Token::RParen))
        || !matches!(token(2), Some(Token::Comma))
        || !matches!(token(4), Some(Token::LParen))
        || !matches!(token(5), Some(Token::Identifier(callee)) if callee.trim_start_matches('\\').eq_ignore_ascii_case("array_key_exists"))
    {
        return None;
    }
    let Some(Token::StringLiteral(key)) = token(3) else {
        return None;
    };
    if !crate::syntax::globals_array::is_php_variable_name(key) {
        return None;
    }
    let isset = Expr::new(
        ExprKind::FunctionCall {
            name: crate::syntax::names::Name::unqualified("isset"),
            args: vec![Expr::new(ExprKind::Variable(crate::syntax::globals_array::alias_name(key)), span)],
        },
        span,
    );
    let present = Expr::new(
        ExprKind::ArrayLiteralAssoc(vec![(
            Expr::new(ExprKind::StringLiteral(key.clone()), span),
            Expr::new(ExprKind::BoolLiteral(true), span),
        )]),
        span,
    );
    Some(Expr::new(
        ExprKind::Ternary {
            condition: Box::new(isset),
            then_expr: Box::new(present),
            else_expr: Box::new(Expr::new(ExprKind::ArrayLiteral(Vec::new()), span)),
        },
        span,
    ))
}

/// Parses a variable expression starting with a `Variable` token. Consumes the variable name,
/// then checks for a following `++`, `--` (postfix form), or `(` (closure-call syntax like `$var(...)`).
/// Returns a variable, increment/decrement, invocation, or first-class callable conversion.
/// Advances `pos` past any consumed postfix tokens.
fn parse_variable(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    name: String,
) -> Result<Expr, CompileError> {
    *pos += 1;
    // `$GLOBALS` is supported only as a literal-key element access. The Pratt postfix `[` arm
    // rewrites that shape to an internal alias before later passes see it; every whole-array use
    // is refused loudly instead of reading an unrelated local named `GLOBALS`.
    // The interpreter resolves `$GLOBALS[...]` against the real global scope itself, so a runtime
    // fragment keeps the plain variable.
    if name == "GLOBALS" && !crate::syntax::parser::runtime_fragment() {
        if let Some(probe) = globals_key_exists_operand(tokens, *pos, span) {
            return Ok(probe);
        }
        let next = tokens.get(*pos).map(|(token, _)| token);
        if !matches!(next, Some(Token::LBracket)) && !crate::syntax::globals_array::is_write_token(next) {
            // A read of the whole array: the build without the interpreter's globals, as an array.
            return Ok(crate::syntax::globals_array::snapshot_call(span));
        }
        if let Some(message) = crate::syntax::globals_array::unsupported_use_message(
            matches!(next, Some(Token::LBracket)),
            matches!(next, Some(Token::Assign)),
        ) {
            return Err(CompileError::new(span, message));
        }
    }
    if *pos < tokens.len() {
        match &tokens[*pos].0 {
            Token::PlusPlus => {
                *pos += 1;
                return Ok(Expr::new(ExprKind::PostIncrement(name), span));
            }
            Token::MinusMinus => {
                *pos += 1;
                return Ok(Expr::new(ExprKind::PostDecrement(name), span));
            }
            Token::LParen => {
                *pos += 1;
                if parse_first_class_callable_parens(tokens, pos)? {
                    let callee = Expr::new(ExprKind::Variable(name), span);
                    let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                    return Ok(dynamic_first_class_callable(callee, span));
                }
                let args = parse_args(tokens, pos, span)?;
                let span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, span);
                return Ok(Expr::new(ExprKind::ClosureCall { var: name, args }, span));
            }
            _ => {}
        }
    }
    Ok(Expr::new(ExprKind::Variable(name), span))
}

/// Parses a grouped expression `(...)` or a type cast `(type) expr`. If `peek_cast` detects
/// a cast, consumes the cast syntax and returns a `Cast` node with the target type and inner
/// expression parsed at binding power 35 (the unary-operator level). This makes a cast bind
/// tighter than `* / % + - .` and the comparison/logical operators — so `(int)$x + 3` parses
/// as `((int)$x) + 3`, matching PHP — while `**` (left bp 37) still binds tighter than the cast.
/// Otherwise parses as a grouped expression: consumes `(` and `)`, then checks for an immediate
/// invocation (`inner(args)`) or first-class callable capture (`inner(...)`).
fn parse_group_or_cast(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    if let Some(cast_ty) = peek_cast(tokens, *pos) {
        *pos += 3;

        let binding_power = 35;
        let inner = parse_expr_bp(tokens, pos, binding_power)?;
        return Ok(Expr::new(
            ExprKind::Cast {
                target: cast_ty,
                expr: Box::new(inner),
            },
            span,
        ));
    }

    *pos += 1;
    let inner = parse_expr(tokens, pos)?;
    if *pos >= tokens.len() || tokens[*pos].0 != Token::RParen {
        return Err(CompileError::new(span, "Expected closing ')'"));
    }
    *pos += 1;
    if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
        let call_span = tokens[*pos].1.span;
        *pos += 1;
        if parse_first_class_callable_parens(tokens, pos)? {
            let call_span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, call_span);
            return Ok(dynamic_first_class_callable(inner, call_span));
        }
        let args = parse_args(tokens, pos, call_span)?;
        let call_span = crate::syntax::parser::expr::span_through_prev_token(tokens, *pos, call_span);
        return Ok(Expr::new(
            ExprKind::ExprCall {
                callee: Box::new(inner),
                args,
            },
            call_span,
        ));
    }
    Ok(inner)
}

/// Parses a `[...]` array literal.
///
/// Distinguishes indexed (`[a, b]`) and associative (`[key => value]`) forms while
/// preserving leading positional elements that appear before the first keyed entry.
/// Supports spread elements via `...`; spreads in keyed literals are parsed for
/// source-order progress but remain limited by the associative-array representation.
fn parse_array_literal(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    let literal = parse_array_literal_with_terminator(tokens, pos, span, &Token::RBracket, "']'")?;
    Ok(vivify_literal_reference_roots(literal))
}

/// `[&$items[0]]` on a null or undefined `$items`: php creates the array and the element, so the
/// literal runs the same `$items = $items ?? [];` a reference statement does first.
fn vivify_literal_reference_roots(literal: Expr) -> Expr {
    let span = literal.span;
    let values: Vec<&Expr> = match &literal.kind {
        ExprKind::ArrayLiteral(elems) => elems.iter().collect(),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter().map(|(_, value)| value).collect(),
        _ => return literal,
    };
    let mut prelude = Vec::new();
    for value in values {
        if let ExprKind::ArrayReference(inner) = &value.kind {
            if let Some(vivify) =
                crate::syntax::parser::stmt::vivify_reference_root(inner, span)
            {
                prelude.push(vivify);
            }
        }
    }
    if prelude.is_empty() {
        return literal;
    }
    let holder = crate::syntax::names::generated_local_name(&format!(
        "__elephc_ref_literal_{}_{}", span.line, span.col
    ));
    Expr::new(
        ExprKind::Assignment {
            target: Box::new(Expr::new(ExprKind::Variable(holder), span)),
            value: Box::new(literal),
            result_target: None,
            prelude,
            conditional_value_temp: None,
        },
        span,
    )
}

/// Parses the legacy `array(...)` literal form after its opening parenthesis.
pub(super) fn parse_legacy_array_literal(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    parse_array_literal_with_terminator(tokens, pos, span, &Token::RParen, "')'")
}

/// Parses an array literal body up to `closing`, starting at the opening token.
fn parse_array_literal_with_terminator(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    closing: &Token,
    closing_desc: &str,
) -> Result<Expr, CompileError> {
    *pos += 1;
    let mut elems = Vec::new();
    let mut assoc_elems = Vec::new();
    // Non-empty when an explicit key must stay ordered with a spread or with a bare entry whose
    // implicit key depends on the selected PHP profile (negative integer keys before PHP 8.3).
    let mut mixed_elems: Vec<ArrayEntry> = Vec::new();
    let keep_implicit_keys = crate::syntax::parser::runtime_fragment();
    let mut is_assoc = false;
    let mut first = true;
    let mut next_auto_key = 0i64;
    let mut auto_key_initialized = false;
    let mut auto_key_overflowed = false;
    // A class-constant or variable key can evaluate to an integer larger than any literal
    // seen, so a following bare element cannot take a compile-time key.
    let mut auto_key_unknown = false;
    while *pos < tokens.len() && tokens[*pos].0 != *closing {
        if !first {
            if tokens[*pos].0 != Token::Comma {
                return Err(CompileError::new(
                    tokens[*pos].1.span,
                    "Expected ',' between array elements",
                ));
            }
            *pos += 1;
            if *pos < tokens.len() && tokens[*pos].0 == *closing {
                break;
            }
        }
        if *pos < tokens.len() && tokens[*pos].0 == Token::Comma {
            // `[1,,2]` and `[,]` are grammar-valid; PHP rejects them only while compiling.
            if !validation_only() {
                return Err(CompileError::new(
                    tokens[*pos].1.span,
                    "Cannot use empty array elements in arrays",
                ));
            }
            if validation_only() {
                *pos += 1;
                first = true;
                if *pos < tokens.len() && tokens[*pos].0 == *closing {
                    break;
                }
                continue;
            }
        }
        if *pos < tokens.len() && tokens[*pos].0 == Token::Ellipsis {
            let spread_span = tokens[*pos].1.span;
            *pos += 1;
            let inner = parse_expr(tokens, pos)?;
            let spread = Expr::new(ExprKind::Spread(Box::new(inner)), spread_span);
            if keep_implicit_keys {
                mixed_elems.push(ArrayEntry::Spread(spread));
            } else if is_assoc {
                // The literal already has explicit keys, so it becomes an entry list. The pairs
                // collected so far have to move across with it: leaving them behind is what made
                // `["c" => 8, ...$v]` come out as just the spread. Dropping the spread instead
                // is what made `[...$v, "c" => 8]` come out as just the key (issue #1049).
                migrate_assoc_pairs_to_mixed(&mut assoc_elems, &mut mixed_elems);
                mixed_elems.push(ArrayEntry::Spread(spread));
            } else {
                elems.push(spread);
            }
            first = false;
            continue;
        }
        if keep_implicit_keys {
            mixed_elems.push(parse_runtime_array_entry(tokens, pos)?);
            first = false;
            continue;
        }
        let reference_span = take_reference_marker(tokens, pos);
        let expr = parse_expr(tokens, pos)?;
        let expr = wrap_reference_element(reference_span, expr)?;
        if *pos < tokens.len() && tokens[*pos].0 == Token::DoubleArrow {
            if matches!(expr.kind, ExprKind::Reference(_) | ExprKind::ArrayReference(_)) {
                return Err(CompileError::new(
                    expr.span,
                    "An array key cannot be passed by reference",
                ));
            }
            if !is_assoc {
                promote_indexed_array_items_to_assoc(&mut elems, &mut assoc_elems, &mut mixed_elems);
            }
            is_assoc = true;
            *pos += 1;
            let reference_span = take_reference_marker(tokens, pos);
            let value = parse_expr(tokens, pos)?;
            let value = wrap_reference_element(reference_span, value)?;
            auto_key_overflowed |= explicit_integer_array_key(&expr) == Some(i64::MAX);
            auto_key_unknown |= explicit_key_may_hide_auto_index(&expr);
            update_next_auto_key_from_explicit_key(
                &expr,
                &mut next_auto_key,
                &mut auto_key_initialized,
            );
            if mixed_elems.is_empty() {
                assoc_elems.push((expr, value));
            } else {
                mixed_elems.push(ArrayEntry::Keyed(expr, value));
            }
        } else if is_assoc || matches!(expr.kind, ExprKind::Reference(_)) {
            if matches!(expr.kind, ExprKind::Reference(_))
                && ((!is_assoc && elems.iter().any(|elem| matches!(elem.kind, ExprKind::Spread(_))))
                    || (is_assoc && !mixed_elems.is_empty()))
            {
                // A bare reference after a spread needs the runtime-selected next integer key
                // before its entry can be promoted; that shape is not materialized yet.
                return Err(CompileError::new(
                    expr.span,
                    "Reference array elements after a spread are not supported; give the element \
                     an explicit key",
                ));
            }
            if !is_assoc {
                promote_indexed_array_items_to_assoc(&mut elems, &mut assoc_elems, &mut mixed_elems);
                is_assoc = true;
            }
            if (auto_key_overflowed || auto_key_unknown || next_auto_key < 0)
                && mixed_elems.is_empty()
            {
                // Preserve implicit keys for profile-dependent negative cursors, overflow, and
                // keys only the runtime can evaluate. Runtime construction raises overflow
                // only if this value is evaluated.
                migrate_assoc_pairs_to_mixed(&mut assoc_elems, &mut mixed_elems);
            }
            if mixed_elems.is_empty() {
                let key = Expr::new(ExprKind::IntLiteral(next_auto_key), expr.span);
                assoc_elems.push((key, expr));
            } else {
                // A bare element after a spread cannot be given a key here: the spread decides
                // how many integer slots it consumed, and only the runtime knows that.
                mixed_elems.push(ArrayEntry::Value(expr));
            }
            auto_key_overflowed |= next_auto_key == i64::MAX;
            next_auto_key = next_auto_key.saturating_add(1);
            auto_key_initialized = true;
        } else {
            elems.push(expr);
            next_auto_key += 1;
            auto_key_initialized = true;
        }
        first = false;
    }
    if *pos >= tokens.len() || tokens[*pos].0 != *closing {
        return Err(CompileError::new(
            span,
            &format!("Expected {closing_desc}"),
        ));
    }
    *pos += 1;
    if !mixed_elems.is_empty() {
        Ok(Expr::new(ExprKind::ArrayLiteralMixed(mixed_elems), span))
    } else if is_assoc {
        Ok(Expr::new(ExprKind::ArrayLiteralAssoc(assoc_elems), span))
    } else {
        Ok(Expr::new(ExprKind::ArrayLiteral(elems), span))
    }
}

/// Parses a written runtime array entry without allocating a key or losing its reference mode.
fn parse_runtime_array_entry(tokens: &[SpannedToken], pos: &mut usize) -> Result<ArrayEntry, CompileError> {
    if matches!(tokens.get(*pos), Some((Token::Ampersand, _))) {
        *pos += 1;
        return parse_expr(tokens, pos).map(ArrayEntry::Reference);
    }
    let key_or_value = parse_expr(tokens, pos)?;
    if !matches!(tokens.get(*pos), Some((Token::DoubleArrow, _))) {
        return Ok(ArrayEntry::Value(key_or_value));
    }
    *pos += 1;
    if matches!(tokens.get(*pos), Some((Token::Ampersand, _))) {
        *pos += 1;
        return Ok(ArrayEntry::KeyReference(key_or_value, parse_expr(tokens, pos)?));
    }
    Ok(ArrayEntry::Keyed(key_or_value, parse_expr(tokens, pos)?))
}

/// Rejects a by-reference array-literal element (`[&$x]`, `[$k => &$x]`, `array(&$x)`) with a
/// diagnostic that names the construct instead of a bare "Unexpected token: Ampersand".
/// Consumes the `&` that marks a by-reference array-literal element, returning its span.
///
/// PHP stores `[&$x]` as an array entry that aliases the variable's storage. elephc builds such
/// a literal as a hash whose entry is promoted to a managed reference cell, so the marker has to
/// survive until lowering instead of being rejected at parse time.
fn take_reference_marker(tokens: &[SpannedToken], pos: &mut usize) -> Option<Span> {
    let (token, metadata) = tokens.get(*pos)?;
    if *token != Token::Ampersand {
        return None;
    }
    *pos += 1;
    Some(metadata.span)
}

/// Wraps a parsed element as a by-reference array element when the `&` marker preceded it.
///
/// A plain local variable becomes `ExprKind::Reference`: lowering makes the new hash entry a
/// managed reference cell and rebinds that local to it. A request superglobal, an element of a
/// local array (`[&$a[$k]]`) and a property of `$this` or a variable (`[&$o->p]`) become
/// `ExprKind::ArrayReference`, whose entry owns a share of the place's reference cell so the array
/// may outlive the declaring frame (web superglobals' storage does outlive it). `$this` can never
/// be rebound, so a reference to it is the value (psysh's AutoCompleter registers
/// `[&$this, 'callback']`). A deeper place (`&$a[$i][$j]`) is refused here rather than silently
/// stored by value.
fn wrap_reference_element(span: Option<Span>, expr: Expr) -> Result<Expr, CompileError> {
    let Some(marker) = span else {
        return Ok(expr);
    };
    if matches!(expr.kind, ExprKind::This) {
        return Ok(expr);
    }
    let reference_span = marker.merge(expr.span);
    match &expr.kind {
        ExprKind::Variable(name) if name == "GLOBALS" => Err(CompileError::new(
            expr.span,
            "$GLOBALS can only be modified using the $GLOBALS[$name] = $value syntax",
        )),
        ExprKind::Variable(name) if crate::syntax::superglobals::is_superglobal(name) => Ok(
            Expr::new(ExprKind::ArrayReference(Box::new(expr)), reference_span),
        ),
        // `$GLOBALS` read as a whole is the snapshot call: php refuses to reference it.
        ExprKind::FunctionCall { name, args }
            if args.is_empty()
                && name.last_segment() == Some(crate::syntax::globals_array::SNAPSHOT_FUNCTION) =>
        {
            Err(CompileError::new(
                expr.span,
                "$GLOBALS can only be modified using the $GLOBALS[$name] = $value syntax",
            ))
        }
        ExprKind::Variable(_) => Ok(Expr::new(
            ExprKind::Reference(Box::new(expr)),
            reference_span,
        )),
        ExprKind::ArrayAccess { array, .. }
            if matches!(
                &array.kind,
                ExprKind::Variable(name) if !crate::syntax::superglobals::is_superglobal(name)
            ) =>
        {
            Ok(Expr::new(ExprKind::ArrayReference(Box::new(expr)), reference_span))
        }
        ExprKind::PropertyAccess { object, .. }
            if matches!(&object.kind, ExprKind::This | ExprKind::Variable(_)) =>
        {
            Ok(Expr::new(ExprKind::ArrayReference(Box::new(expr)), reference_span))
        }
        _ => Err(CompileError::new(
            expr.span,
            "Reference elements in array literals currently require a variable, an element of a local array or a property",
        )),
    }
}

/// Converts positional items parsed before a keyed array entry into integer-keyed pairs.
/// Moves the already-collected `key => value` pairs into the ordered entry list.
///
/// Called the first time a spread appears in a literal that had already turned associative. The
/// entry list is the only one the node is built from once it is non-empty, so anything left in
/// `assoc_elems` at that point would be silently dropped.
fn migrate_assoc_pairs_to_mixed(
    assoc_elems: &mut Vec<(Expr, Expr)>,
    mixed_elems: &mut Vec<ArrayEntry>,
) {
    for (key, value) in std::mem::take(assoc_elems) {
        mixed_elems.push(ArrayEntry::Keyed(key, value));
    }
}

/// Re-files the items collected so far once the literal turns out to have explicit keys.
///
/// Without a spread among them the pairs go to `assoc_elems` with their automatic keys, which is
/// the common case and keeps the plain associative node. A spread cannot be given a key -- how
/// many integer slots it consumes is a runtime fact -- so its presence moves EVERY item to the
/// ordered entry list instead. Silently skipping it here is what dropped the elements of
/// `[...$v, "c" => 8]` (issue #1049).
fn promote_indexed_array_items_to_assoc(
    elems: &mut Vec<Expr>,
    assoc_elems: &mut Vec<(Expr, Expr)>,
    mixed_elems: &mut Vec<ArrayEntry>,
) {
    let taken = std::mem::take(elems);
    if !taken.iter().any(|elem| matches!(elem.kind, ExprKind::Spread(_))) {
        let mut auto_key = 0i64;
        for elem in taken {
            let key = Expr::new(ExprKind::IntLiteral(auto_key), elem.span);
            assoc_elems.push((key, elem));
            auto_key += 1;
        }
        return;
    }
    for elem in taken {
        if matches!(elem.kind, ExprKind::Spread(_)) {
            mixed_elems.push(ArrayEntry::Spread(elem));
        } else {
            mixed_elems.push(ArrayEntry::Value(elem));
        }
    }
}

/// Advances the automatic integer key cursor after a statically known integer key.
///
/// The first integer-like key seeds the cursor unconditionally so a leading
/// negative key continues from there (PHP 8.3 semantics); later keys only
/// raise it.
fn update_next_auto_key_from_explicit_key(
    key: &Expr,
    next_auto_key: &mut i64,
    auto_key_initialized: &mut bool,
) {
    if let Some(value) = explicit_integer_array_key(key) {
        let candidate = value.saturating_add(1);
        if !*auto_key_initialized || candidate > *next_auto_key {
            *next_auto_key = candidate;
        }
        *auto_key_initialized = true;
    }
}

/// Returns the integer key PHP assigns to an explicit array key literal,
/// covering the int-normalizing forms: bools, integral floats, canonical
/// numeric strings, and negated numeric literals.
fn explicit_integer_array_key(key: &Expr) -> Option<i64> {
    match &key.kind {
        ExprKind::IntLiteral(value) => Some(*value),
        ExprKind::BoolLiteral(value) => Some(i64::from(*value)),
        ExprKind::FloatLiteral(value) => integral_float_array_key(*value),
        ExprKind::StringLiteral(value) => php_integer_string_array_key(value),
        ExprKind::Negate(inner) => match &inner.kind {
            ExprKind::IntLiteral(value) => value.checked_neg(),
            ExprKind::FloatLiteral(value) => integral_float_array_key(-*value),
            _ => None,
        },
        _ => None,
    }
}

/// Returns whether an explicit key can hide the next automatic integer index.
///
/// A literal that `explicit_integer_array_key` understands already advanced the cursor. Any
/// other expression can still evaluate to an integer (a class constant, a `self::` constant,
/// a variable), so a following bare element must keep its key implicit for the runtime.
fn explicit_key_may_hide_auto_index(key: &Expr) -> bool {
    if explicit_integer_array_key(key).is_some() {
        return false;
    }
    !matches!(&key.kind, ExprKind::StringLiteral(_) | ExprKind::Null)
}

/// Returns the integer key for a float literal PHP casts without truncation.
fn integral_float_array_key(value: f64) -> Option<i64> {
    if !value.is_finite() || value.fract() != 0.0 {
        return None;
    }
    if value < i64::MIN as f64 || value >= i64::MAX as f64 {
        return None;
    }
    Some(value as i64)
}

/// Returns the integer key for a canonical PHP integer string ("0", no
/// leading zeros, no "-0"); other strings stay string keys.
fn php_integer_string_array_key(value: &str) -> Option<i64> {
    if value == "0" {
        return value.parse().ok();
    }
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty()
        || digits.starts_with('0')
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    value.parse().ok()
}
