//! Purpose:
//! Parses php's variable variables (`$$name`, `${expr}`) into constructs the compiler already
//! supports, so a class file that uses one compiles instead of being handed to the interpreter.
//!
//! Called from:
//! - `crate::syntax::parser::expr::prefix` for a read, and `crate::syntax::parser::stmt` for `$$name = expr;`.
//!
//! Key details:
//! - A READ `$$name` becomes `get_defined_vars()[$name] ?? null`: the value of the local whose
//!   name `$name` holds, or null when there is none. php also warns `Undefined variable $x` for an
//!   unknown name; this spelling stays silent, which is the one difference.
//! - A WRITE `$$name = expr;` becomes `extract([$name => expr])`, php's own by-name local write.
//!   `extract()` already raises the eval barrier, which widens every local of the function, and
//!   that is exactly what a write that may reach any local requires.
//! - Only these two shapes are modelled. A compound assignment, a by-reference binding or an
//!   element write through a variable variable still reports a syntax error, so nothing is
//!   silently mis-lowered. Carbon's `Date::set()`, `Localization::translateTimeString()` and
//!   `CarbonInterval::__construct()` use exactly the two supported shapes.

use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::names::Name;
use crate::syntax::parser::ast::{Expr, ExprKind, RuntimeExpr, Stmt, StmtKind};
use crate::syntax::span::Span;

/// Parses the name operand after a bare `$`: `$$name` names the value of `$name`, `${expr}`
/// names the value of `expr`, and `$$$name` names the value of `$$name`.
///
/// `pos` points at the `Dollar` token on entry and just past the operand on return.
pub(crate) fn parse_name_operand(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Expr, CompileError> {
    *pos += 1;
    match tokens.get(*pos).map(|(token, _)| token) {
        Some(Token::Variable(name)) => {
            let operand = Expr::new(ExprKind::Variable(name.clone()), tokens[*pos].1.span);
            *pos += 1;
            Ok(operand)
        }
        Some(Token::LBrace) => {
            *pos += 1;
            let operand = crate::syntax::parser::expr::parse_expr(tokens, pos)?;
            crate::syntax::parser::stmt::expect_token(tokens, pos, &Token::RBrace, "Expected '}' after a variable-variable name")?;
            Ok(operand)
        }
        Some(Token::Dollar) => {
            let inner = parse_name_operand(tokens, pos, span)?;
            Ok(read(inner, span))
        }
        _ => Err(CompileError::new(span, "Expected a variable name after '$'")),
    }
}

/// Builds the read of the local named by `name`: `get_defined_vars()[$name] ?? null`.
///
/// A runtime fragment keeps the variable variable itself instead: the interpreter reads, writes
/// and unsets the named local directly, with php's own undefined-variable warning.
pub(crate) fn read(name: Expr, span: Span) -> Expr {
    if crate::syntax::parser::runtime_fragment() {
        return Expr::new(ExprKind::Runtime(Box::new(RuntimeExpr::VariableVariable(name))), span);
    }
    let defined = Expr::new(
        ExprKind::FunctionCall { name: Name::unqualified("get_defined_vars"), args: Vec::new() },
        span,
    );
    Expr::new(
        ExprKind::NullCoalesce {
            value: Box::new(Expr::new(
                ExprKind::ArrayAccess { array: Box::new(defined), index: Box::new(name) },
                span,
            )),
            default: Box::new(Expr::new(ExprKind::Null, span)),
        },
        span,
    )
}

/// Parses a statement that starts with a bare `$`: `$$name = expr;` becomes
/// `extract([$name => expr]);`.
pub(crate) fn parse_assignment_statement(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    let name = parse_name_operand(tokens, pos, span)?;
    if crate::syntax::parser::runtime_fragment() {
        return parse_runtime_write(tokens, pos, span, name);
    }
    if !matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::Assign)) {
        return Err(CompileError::new(
            span,
            "Variable variables (`$$name`) are only supported in a plain `$$name = value;` write or a read",
        ));
    }
    *pos += 1;
    let value = crate::syntax::parser::expr::parse_expr(tokens, pos)?;
    crate::syntax::parser::stmt::expect_semicolon(tokens, pos)?;
    let extract = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("extract"),
            args: vec![Expr::new(ExprKind::ArrayLiteralAssoc(vec![(name, value)]), span)],
        },
        span,
    );
    Ok(Stmt::new(StmtKind::ExprStmt(extract), span))
}

/// Parses `$$name op= value;` in a runtime fragment into a write the interpreter applies to the
/// named local, covering plain, compound and `??=` assignment.
fn parse_runtime_write(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    name: Expr,
) -> Result<Stmt, CompileError> {
    use crate::syntax::parser::ast::{BinOp, RuntimeWrite};
    let operation = match tokens.get(*pos).map(|(token, _)| token) {
        Some(Token::Assign) => None,
        Some(Token::PlusAssign) => Some(BinOp::Add),
        Some(Token::MinusAssign) => Some(BinOp::Sub),
        Some(Token::StarAssign) => Some(BinOp::Mul),
        Some(Token::StarStarAssign) => Some(BinOp::Pow),
        Some(Token::SlashAssign) => Some(BinOp::Div),
        Some(Token::PercentAssign) => Some(BinOp::Mod),
        Some(Token::DotAssign) => Some(BinOp::Concat),
        Some(Token::AmpAssign) => Some(BinOp::BitAnd),
        Some(Token::PipeAssign) => Some(BinOp::BitOr),
        Some(Token::CaretAssign) => Some(BinOp::BitXor),
        Some(Token::LessLessAssign) => Some(BinOp::ShiftLeft),
        Some(Token::GreaterGreaterAssign) => Some(BinOp::ShiftRight),
        Some(Token::QuestionQuestionAssign) => {
            *pos += 1;
            let value = crate::syntax::parser::expr::parse_expr(tokens, pos)?;
            crate::syntax::parser::stmt::expect_semicolon(tokens, pos)?;
            return Ok(write_statement(name, RuntimeWrite::NullCoalesce(value), span));
        }
        _ => {
            return Err(CompileError::new(span, "Expected an assignment after a variable variable"));
        }
    };
    *pos += 1;
    let value = crate::syntax::parser::expr::parse_expr(tokens, pos)?;
    crate::syntax::parser::stmt::expect_semicolon(tokens, pos)?;
    Ok(write_statement(name, RuntimeWrite::Assign { op: operation, value }, span))
}

/// Wraps a write to the variable named by `name` as an expression statement.
fn write_statement(name: Expr, operation: crate::syntax::parser::ast::RuntimeWrite, span: Span) -> Stmt {
    let target = Expr::new(ExprKind::Runtime(Box::new(RuntimeExpr::VariableVariable(name))), span);
    let write = Expr::new(ExprKind::Runtime(Box::new(RuntimeExpr::Write { target, operation })), span);
    Stmt::new(StmtKind::ExprStmt(write), span)
}
