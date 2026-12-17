//! Purpose:
//! Parses PHP `declare` directives and their statement, braced, or alternative-syntax bodies.
//! Validates PHP's literal-value and `strict_types` placement/form restrictions.
//!
//! Called from:
//! - `crate::syntax::parser::stmt::parse_stmt()` when the current token is `declare`.
//!
//! Key details:
//! - `strict_types` is recorded on the parser's per-file source profile
//!   (`crate::syntax::source::declare_strict_types`), which stamps every statement parsed afterwards.
//!   PHP requires the directive to be a file's first statement, so "afterwards" is exactly
//!   "the rest of this file"; the type checker reads the stamp back per statement to pick
//!   between PHP's strict and coercive parameter binding.
//! - `ticks` sets the value `crate::syntax::parser::ticks` inserts tick calls with: the
//!   statement form for the rest of the file, the block form for its body only.
//! - `encoding` is compile-time syntax only.
//! - Bodies lower through `Synthetic` so they execute in the enclosing scope.

use crate::syntax::parser::validation_only;
use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::parser::expr::parse_expr;
use crate::syntax::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::syntax::span::Span;

use super::{
    expect_semicolon, expect_token, parse_block, parse_stmt, recover_to_statement_boundary,
};

/// Parses `declare(directive=literal, ...)` and lowers its effective body to `Synthetic`.
pub(super) fn parse_declare(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    let declare_pos = *pos;
    *pos += 1;

    expect_token(tokens, pos, &Token::LParen, "Expected '(' after 'declare'")?;
    let mut directives = Vec::new();
    let (strict_types, ticks) = parse_directives(tokens, pos, span, &mut directives)?;
    expect_token(
        tokens,
        pos,
        &Token::RParen,
        "Expected ')' after declare directives",
    )?;
    let runtime = crate::syntax::parser::runtime_fragment();

    // A doc comment is not a statement: `/** License */ declare(strict_types=1);` is how many
    // libraries open a file, and php accepts it. The lexer keeps doc comments as tokens so a
    // declaration can carry one; the parser's top-level driver skips those when it grants the
    // placement allowance (`declare_context::parse_top_level_stmt`).
    if strict_types.is_some() && !crate::syntax::parser::declare_context::allows_strict_types(declare_pos) {
        return Err(CompileError::new(
            span,
            "strict_types declaration must be the very first statement in the script",
        ));
    }

    if matches!(
        tokens.get(*pos).map(|(token, _)| token),
        Some(Token::Semicolon)
    ) {
        *pos += 1;
        // Applied only once the directive has passed every placement and form check, so a
        // rejected `declare` never leaves the rest of the file typed under it.
        if let Some(enabled) = strict_types {
            let already_strict = !crate::syntax::parser::runtime_fragment()
                && crate::syntax::source::current_strict_types();
            crate::syntax::source::declare_strict_types(enabled || already_strict);
        }
        if let Some(ticks) = ticks {
            crate::syntax::parser::ticks::set(ticks);
        }
        return Ok(Stmt::new(StmtKind::Synthetic(runtime_markers(directives, false, span)), span));
    }

    if strict_types.is_some() {
        let message = "strict_types declaration must not use block mode";
        return Err(if runtime { CompileError::runtime_unsupported(span, message) } else { CompileError::new(span, message) });
    }

    // The block form applies its directive to the body only.
    let _ticks = crate::syntax::parser::ticks::scope(
        ticks.unwrap_or_else(crate::syntax::parser::ticks::current),
    );
    let body = match tokens.get(*pos).map(|(token, _)| token) {
        Some(Token::LBrace) => parse_block(tokens, pos)?,
        Some(Token::Colon) => parse_alternative_body(tokens, pos)?,
        Some(Token::Eof) | None => {
            return Err(CompileError::new(
                span,
                "Expected a statement after declare(...)",
            ));
        }
        // The namespace parser rejects any nested declaration with its own message, so a
        // namespace body is classified before it is parsed; `namespace\f();` is a statement.
        Some(Token::Namespace) if !crate::syntax::parser::relative_name_starts_at(tokens, *pos) => {
            return Err(CompileError::new(tokens[*pos].1.span,
                "A declaration cannot be the single-statement body of declare"));
        }
        _ => {
            let stmt = parse_stmt(tokens, pos)?;
            // Under `declare(ticks=N)` the body comes back followed by its tick.
            let parsed = crate::syntax::parser::ticks::untick(&stmt);
            let declaration = matches!(parsed.kind, StmtKind::FunctionDecl { .. }
                | StmtKind::ClassDecl { .. } | StmtKind::TraitDecl { .. }
                | StmtKind::InterfaceDecl { .. } | StmtKind::EnumDecl { .. }
                | StmtKind::ConstDecl { .. } | StmtKind::UseDecl { .. })
                || matches!(&parsed.kind, StmtKind::Synthetic(body)
                    if !body.is_empty() && body.iter().all(|stmt| matches!(stmt.kind, StmtKind::ConstDecl { .. })));
            if declaration {
                return Err(CompileError::new(stmt.span,
                    "A declaration cannot be the single-statement body of declare"));
            }
            vec![stmt]
        },
    };

    drop(_ticks);
    let mut group = runtime_markers(directives, true, span);
    group.extend(body);
    Ok(Stmt::new(StmtKind::Synthetic(group), span))
}

/// Name of the marker call a runtime fragment's `declare` lowers through.
///
/// One marker per directive, in source order, lead the declare's `Synthetic` group: `(directive,
/// value, has_body)`. Magician's lowering turns the group into `EvalStmt::DeclareStrictTypes`,
/// `DeclareTicks` or `DeclareDirective` statements, nesting them around the body when there is
/// one; a compiled program never sees them.
pub const RUNTIME_DECLARE_MARKER: &str = "__elephc_eval_declare";

/// Builds the marker statements for a runtime fragment, and nothing for a compiled file.
fn runtime_markers(directives: Vec<(String, Expr)>, has_body: bool, span: Span) -> Vec<Stmt> {
    if !crate::syntax::parser::runtime_fragment() {
        return Vec::new();
    }
    directives
        .into_iter()
        .map(|(name, value)| {
            let args = vec![
                Expr::new(ExprKind::StringLiteral(name), span),
                value,
                Expr::new(ExprKind::BoolLiteral(has_body), span),
            ];
            let call = Expr::new(
                ExprKind::FunctionCall {
                    name: crate::syntax::names::Name::unqualified(RUNTIME_DECLARE_MARKER),
                    args,
                },
                span,
            );
            Stmt::new(StmtKind::ExprStmt(call), span)
        })
        .collect()
}

/// Parses one or more directive/literal pairs.
///
/// Returns `Some(true)` for `strict_types=1`, `Some(false)` for `strict_types=0`, and `None`
/// when the list holds no `strict_types` directive at all. The caller needs the three-way answer
/// because only a present directive is subject to PHP's placement and block-form restrictions.
/// The second value is the last `ticks` directive's value, converted as php-src converts it.
fn parse_directives(
    tokens: &[SpannedToken],
    pos: &mut usize,
    declare_span: Span,
    directives: &mut Vec<(String, Expr)>,
) -> Result<(Option<bool>, Option<i64>), CompileError> {
    let mut strict_types = None;
    let mut ticks = None;

    loop {
        let (name, name_span) = match tokens.get(*pos) {
            Some((Token::Identifier(name), metadata)) => (name.clone(), metadata.span),
            _ => {
                return Err(CompileError::new(
                    declare_span,
                    "Expected a directive name in 'declare(...)'",
                ));
            }
        };
        *pos += 1;

        expect_token(
            tokens,
            pos,
            &Token::Assign,
            "Expected '=' after declare directive name",
        )?;
        let literal = tokens.get(*pos).map(|(token, metadata)| (token.clone(), metadata.span));
        let integer_value = if validation_only() {
            let _ = parse_expr(tokens, pos)?;
            None
        } else {
            parse_literal_value(tokens, pos, &name, name_span)?
        };
        if !crate::syntax::parser::runtime_fragment()
            && name.eq_ignore_ascii_case("ticks")
            && !validation_only()
        {
            ticks = literal
                .as_ref()
                .map(|(token, _)| crate::syntax::parser::ticks::value_from_literal(token));
        }
        if crate::syntax::parser::runtime_fragment() {
            let value = match literal {
                Some((Token::IntLiteral(value), span)) => Some(Expr::new(ExprKind::IntLiteral(value), span)),
                Some((Token::StringLiteral(value), span)) => Some(Expr::new(ExprKind::StringLiteral(value), span)),
                _ => None,
            };
            let Some(value) = value else {
                return Err(CompileError::new(declare_span, "Expected a literal declare value in eval"));
            };
            directives.push((name.clone(), value));
        }

        if !matches!(
            tokens.get(*pos).map(|(token, _)| token),
            Some(Token::Comma | Token::RParen)
        ) {
            return Err(CompileError::new(
                name_span,
                &format!("declare({}) value must be a literal", name),
            ));
        }

        if name.eq_ignore_ascii_case("strict_types") {
            match integer_value {
                Some(0) => strict_types = Some(false),
                Some(1) => strict_types = Some(true),
                _ => {
                    if !validation_only() {
                        return Err(CompileError::new(
                            name_span,
                            "strict_types declaration must have 0 or 1 as its value",
                        ));
                    }
                }
            }
        }

        if !matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::Comma)) {
            break;
        }
        *pos += 1;
    }

    Ok((strict_types, ticks))
}

/// Consumes a PHP declare literal and returns its integer value when it is an integer.
fn parse_literal_value(
    tokens: &[SpannedToken],
    pos: &mut usize,
    directive: &str,
    directive_span: Span,
) -> Result<Option<i64>, CompileError> {
    match tokens.get(*pos).map(|(token, _)| token) {
        Some(Token::IntLiteral(value)) => {
            let value = *value;
            *pos += 1;
            Ok(Some(value))
        }
        Some(Token::FloatLiteral(_) | Token::StringLiteral(_)) => {
            *pos += 1;
            Ok(None)
        }
        _ => Err(CompileError::new(
            directive_span,
            &format!("declare({}) value must be a literal", directive),
        )),
    }
}

/// Parses `: ... enddeclare;`, collecting nested statement errors before closing the block.
fn parse_alternative_body(
    tokens: &[SpannedToken],
    pos: &mut usize,
) -> Result<Vec<Stmt>, CompileError> {
    *pos += 1;
    let mut body = Vec::new();
    let mut errors = Vec::new();

    while *pos < tokens.len() && !matches!(tokens[*pos].0, Token::EndDeclare | Token::Eof) {
        match parse_stmt(tokens, pos) {
            Ok(stmt) => body.push(stmt),
            Err(error) => {
                errors.extend(error.flatten());
                recover_to_statement_boundary(tokens, pos);
            }
        }
    }

    expect_token(
        tokens,
        pos,
        &Token::EndDeclare,
        "Expected 'enddeclare' after declare block",
    )?;
    expect_semicolon(tokens, pos)?;

    if errors.is_empty() {
        Ok(body)
    } else {
        Err(CompileError::from_many(errors))
    }
}
