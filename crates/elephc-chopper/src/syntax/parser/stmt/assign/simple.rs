//! Purpose:
//! Parses statements that begin with a PHP variable token.
//! Routes variable syntax to compound assignment, postfix assignment, or expression-statement parsing.
//!
//! Called from:
//! - `crate::syntax::parser::stmt::parse_stmt()`.
//!
//! Key details:
//! - Variable-leading statements are ambiguous, so dispatch order protects assignment-specific syntax first.

use crate::syntax::parser::validation_only;
use super::{compound, postfix};
use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::syntax::parser::expr::{parse_assignment_value_expr, parse_expr};
use crate::syntax::span::Span;

use super::super::expect_semicolon;

/// Parses statements that begin with a PHP variable token (`$name`).
///
/// Dispatches to postfix assignment, post-increment/decrement, property access with
/// compound assignment, closure calls, or regular/compound assignment based on the
/// token that follows the variable.
///
/// # Arguments
/// - `tokens` — the token stream
/// - `pos` — current position (mutated by parsing)
/// - `span` — source span of the statement
///
/// # Returns
/// `Stmt` with `StmtKind::PostIncrement`, `PostDecrement`, `PropertyAssign`,
/// `ExprStmt`, or compound/regular assignment variants.
///
/// # Panics
/// Unreachable if the first token is not `Token::Variable`.
#[allow(unreachable_code)]
pub(in crate::syntax::parser::stmt) fn parse_variable_stmt(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    let name = match &tokens[*pos].0 {
        Token::Variable(n) => n.clone(),
        _ => unreachable!(),
    };

    // Validation only needs the grammar: parse the whole variable-led expression and
    // discard its shape, so ternary branches that contain assignments and effectful
    // targets are accepted exactly as PHP's parser accepts them.
    if validation_only() {
        let expr = parse_expr(tokens, pos)?;
        expect_semicolon(tokens, pos)?;
        return Ok(Stmt::new(StmtKind::ExprStmt(expr), span));
    }
    // Variable-led statements bypass the expression parser's whole-array `$GLOBALS` refusal.
    // Apply the same rule here while leaving the supported literal-key assignment route intact.
    if name == "GLOBALS" && !crate::syntax::parser::runtime_fragment() {
        let next = tokens.get(*pos + 1).map(|(token, _)| token);
        if let Some(message) = crate::syntax::globals_array::unsupported_use_message(
            matches!(next, Some(Token::LBracket)),
            matches!(next, Some(Token::Assign)),
        ) {
            return Err(CompileError::new(span, message));
        }
    }

    // `$class::$property[...] = v`: the receiver is a run-time class, but the target is a static
    // property exactly as with a named class, so it takes the scoped (static) statement forms
    // rather than the instance-element ones the `[` would otherwise select.
    if matches!(tokens.get(*pos + 1).map(|(token, _)| token), Some(Token::DoubleColon)) {
        if let Some(stmt) = postfix::try_parse_scoped_property_assignment(tokens, pos, span)? {
            return Ok(stmt);
        }
    }
    if let Some(stmt) = postfix::try_parse_postfix_assignment(tokens, pos, span)? {
        return Ok(stmt);
    }
    if let Some(stmt) = postfix::try_parse_postfix_incdec(tokens, pos, span)? {
        return Ok(stmt);
    }

    // Post-increment/decrement
    if *pos + 1 < tokens.len() {
        match &tokens[*pos + 1].0 {
            Token::PlusPlus => {
                *pos += 2;
                expect_semicolon(tokens, pos)?;
                let expr = Expr::new(ExprKind::PostIncrement(name), span);
                return Ok(Stmt::new(StmtKind::ExprStmt(expr), span));
            }
            Token::MinusMinus => {
                *pos += 2;
                expect_semicolon(tokens, pos)?;
                let expr = Expr::new(ExprKind::PostDecrement(name), span);
                return Ok(Stmt::new(StmtKind::ExprStmt(expr), span));
            }
            _ => {}
        }
    }

    if *pos + 1 < tokens.len()
        && matches!(
            tokens[*pos + 1].0,
            Token::Arrow | Token::QuestionArrow | Token::LBracket | Token::DoubleColon
        )
    {
        let expr = parse_expr(tokens, pos)?;
        if let Some(op) = tokens
            .get(*pos)
            .and_then(|(token, _)| compound::assignment_operator(token))
        {
            *pos += 1;
            let rhs = parse_assignment_value_expr(tokens, pos)?;
            expect_semicolon(tokens, pos)?;
            if let ExprKind::PropertyAccess { object, property } = expr.kind {
                let target = Expr::new(
                    ExprKind::PropertyAccess {
                        object: object.clone(),
                        property: property.clone(),
                    },
                    span,
                );
                let value = compound::assignment_value(target, op, rhs, span);
                return Ok(Stmt::new(
                    StmtKind::PropertyAssign {
                        object,
                        property,
                        value,
                    },
                    span,
                ));
            }
            return Err(CompileError::new(span, "Invalid assignment target"));
        }
        expect_semicolon(tokens, pos)?;
        return Ok(Stmt::new(StmtKind::ExprStmt(expr), span));
    }

    // Closure call: $fn(args);
    if *pos + 1 < tokens.len() && tokens[*pos + 1].0 == Token::LParen {
        let expr = parse_expr(tokens, pos)?;
        expect_semicolon(tokens, pos)?;
        return Ok(Stmt::new(StmtKind::ExprStmt(expr), span));
    }

    // Any other variable-led statement is an expression PHP evaluates for its effects:
    // `$ok || throw new E()`, `$flag ? a() : b()`, `$x instanceof C`.
    let followed_by_assignment = tokens
        .get(*pos + 1)
        .is_some_and(|(token, _)| compound::assignment_operator(token).is_some());
    if !followed_by_assignment && *pos + 1 < tokens.len() {
        let start = *pos;
        let expr = parse_expr(tokens, pos)?;
        // `$x "hi";` is a missing `=`, not an expression; the assignment path says so.
        let bare_variable = matches!(expr.kind, ExprKind::Variable(_)) && *pos == start + 1;
        let at_semicolon = matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::Semicolon));
        if !bare_variable || at_semicolon {
            expect_semicolon(tokens, pos)?;
            return Ok(Stmt::new(StmtKind::ExprStmt(expr), span));
        }
        *pos = start;
    }

    // Regular or compound assignment
    compound::parse_assign(tokens, pos, span)
}
