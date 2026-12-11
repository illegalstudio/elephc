//! Purpose:
//! Tracks PHP's `declare(ticks=N)` directive while one physical file is parsed and inserts an
//! `__elephc_tick(N);` call after every statement php-src would follow with a `TICKS` opcode.
//!
//! Called from:
//! - `crate::syntax::parser::stmt::parse_stmt()` after each statement is parsed.
//! - `crate::syntax::parser::stmt::declare` when a `ticks` directive is parsed.
//! - `crate::syntax::parser::parse_checked_tokens()`, which starts every file and eval fragment
//!   with ticks off.
//! - `crate::syntax::parser::control`, which drops the tick after each piece of a `for` clause:
//!   the pieces are expressions in PHP, parsed through the statement parser.
//! - The function, closure, method and property hook parsers, which mark the start of each body
//!   with `body_start()`.
//!
//! Key details:
//! - The value is per file, like php-src's `FC(declarables)`: the statement form applies to
//!   the rest of the file (also past the end of the function it is written in), the block
//!   form to its body only. An included file or an eval fragment starts with ticks off.
//! - The rules mirror `zend_compile_stmt()` in PHP 8.5: a tick follows every statement except
//!   labels, empty statements, standalone `{}` blocks and the function and class
//!   declarations of the file or namespace scope, which php-src compiles without
//!   `zend_compile_stmt()`. `echo a, b;`, `global`, `static` and `unset` lists are statement
//!   lists in php-src, so each item ticks.
//! - `zend_emit_tick()` emits nothing when the previous opcode already is a tick. A compound
//!   statement whose generated code ends with its last body's tick (an `if` whose last branch
//!   ends with one, a `try` without `finally` whose last `catch` does, a `switch` on a
//!   variable or literal whose last case does) therefore gets no tick of its own, which is
//!   why php-src runs no tick for `if (false) { echo 1; }`. Loops and `try`/`finally` end with
//!   a jump, so they always tick.
//! - For the same reason a `declare(ticks=N);` that opens a function, method, closure or hook
//!   body ticks even when ticks were already on: the body has no opcode yet. Statements that
//!   emit none (`;`, labels, `{}`) leave the next one opening the body, and so does entering a
//!   standalone block or a `declare` block.
//! - A jump (`return`, `throw`, `break`, `continue`, `goto`) is followed by a dead tick in
//!   php-src. None is inserted here, but the jump still counts as ending with a tick.
//! - `use` and `namespace` statements emit no code; php-src ticks after one only when the
//!   previous opcode is not a tick, which inside ticking code means after a loop. They never
//!   tick here.

use std::cell::Cell;

use crate::syntax::lexer::Token;
use crate::syntax::names::{Name, NameKind};
use crate::syntax::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::syntax::span::Span;

/// Name of the internal builtin a tick calls.
pub const TICK_FUNCTION: &str = "__elephc_tick";

thread_local! {
    /// The `ticks` value in effect at the current parse position, as php-src's `zend_long`
    /// `FC(declarables).ticks`; 0 when ticks are off.
    static CURRENT_TICKS: Cell<i64> = const { Cell::new(0) };
    /// Whether the statement about to be parsed opens a function, method, closure or hook body:
    /// php-src has emitted no opcode of the body yet, so its op_array is empty or ends with a
    /// `RECV`, `BIND_STATIC` or `GENERATOR_CREATE`, never with a tick.
    static AT_BODY_START: Cell<bool> = const { Cell::new(false) };
}

/// Returns the `ticks` value in effect at the current parse position.
pub fn current() -> i64 {
    CURRENT_TICKS.with(Cell::get)
}

/// Sets the `ticks` value for the statements parsed from here on.
pub fn set(ticks: i64) {
    CURRENT_TICKS.with(|cell| cell.set(ticks));
}

/// Restores the enclosing parse's `ticks` value when dropped.
pub struct TicksScope(i64);

impl Drop for TicksScope {
    /// Puts back the value that was in effect before the scope started.
    fn drop(&mut self) {
        set(self.0);
    }
}

/// Marks the next statement as opening a body until it drops, then restores the mark the
/// enclosing body had.
pub struct BodyStart(bool);

impl Drop for BodyStart {
    /// Puts back the enclosing body's mark.
    fn drop(&mut self) {
        AT_BODY_START.with(|cell| cell.set(self.0));
    }
}

/// Starts parsing a function, method, closure or hook body: its first statement follows no tick.
pub fn body_start() -> BodyStart {
    BodyStart(AT_BODY_START.with(|cell| cell.replace(true)))
}

/// Returns whether the statement starting here opens its body, clearing the mark so the
/// statements nested in it are not taken to open it too.
pub fn take_body_start() -> bool {
    AT_BODY_START.with(|cell| cell.replace(false))
}

/// Marks the first statement inside a standalone block or a `declare`, which emit no opcode of
/// their own, as opening the body when the block or the `declare` does.
pub fn reopen_body_start() {
    AT_BODY_START.with(|cell| cell.set(true));
}

/// Starts a parse scope with the given `ticks` value, restoring the previous one on drop.
pub fn scope(ticks: i64) -> TicksScope {
    TicksScope(CURRENT_TICKS.with(|cell| cell.replace(ticks)))
}

/// Converts a `declare(ticks=...)` literal as php-src's `zval_get_long()` does. Any nonzero
/// value turns ticks on; `tick_statement()` narrows it to the opcode's 32-bit operand.
pub fn value_from_literal(token: &Token) -> i64 {
    match token {
        Token::IntLiteral(value) => *value,
        Token::FloatLiteral(value) if value.is_finite() => *value as i64,
        Token::StringLiteral(text) => leading_integer(text),
        _ => 0,
    }
}

/// Returns the integer a numeric-prefix string converts to (`"2abc"` is 2, `"x"` is 0).
///
/// An integer spelling keeps its exact value, as php-src's `is_numeric_string()` returns it
/// as a long. A float spelling such as `"2.5"` or `"1e3"`, or an integer too wide for a long,
/// converts through its float value, saturating like `zend_dval_to_lval_cap()`.
fn leading_integer(text: &str) -> i64 {
    let trimmed = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let prefix = &trimmed[..float_prefix_len(trimmed)];
    if !prefix.contains(['.', 'e', 'E']) {
        if let Ok(value) = prefix.parse::<i64>() {
            return value;
        }
    }
    prefix.parse::<f64>().ok().filter(|value| value.is_finite()).map_or(0, |value| value as i64)
}

/// Returns the length of the longest prefix that spells a decimal float.
fn float_prefix_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut index = 0;
    if matches!(bytes.first(), Some(b'-' | b'+')) {
        index += 1;
    }
    let digits_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
    }
    if index == digits_start {
        return 0;
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        let mut exponent = index + 1;
        if matches!(bytes.get(exponent), Some(b'-' | b'+')) {
            exponent += 1;
        }
        if bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
            while bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
                exponent += 1;
            }
            index = exponent;
        }
    }
    index
}

/// Builds the `__elephc_tick(N);` statement that follows a ticking statement.
///
/// `N` is the `TICKS` opcode's 32-bit operand, the value narrowed as php-src's
/// `zend_emit_tick()` stores it: a value that narrows to 0 still ticks, after every
/// statement, because `++count >= 0` always holds.
fn tick_statement(ticks: i64, span: Span) -> Stmt {
    let call = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from_parts(NameKind::FullyQualified, vec![TICK_FUNCTION.to_string()]),
            args: vec![Expr::new(ExprKind::IntLiteral(i64::from(ticks as u32)), span)],
        },
        span,
    );
    Stmt::new(StmtKind::ExprStmt(call), span)
}

/// Returns `stmt` without the tick `insert()` placed after it, for checks on the statement
/// that was parsed, such as the declaration that cannot be the body of `declare(...)`.
pub fn untick(stmt: &Stmt) -> &Stmt {
    match &stmt.kind {
        StmtKind::Synthetic(body) if body.len() == 2 && is_tick(&body[1]) => &body[0],
        _ => stmt,
    }
}

/// Returns `stmt` without the tick `insert()` placed after it, taking ownership: a `for`
/// clause piece is an expression in PHP, so it keeps the ticks of the closures it contains
/// but none of its own.
pub fn into_unticked(stmt: Stmt) -> Stmt {
    match stmt.kind {
        StmtKind::Synthetic(body) if body.len() == 2 && is_tick(&body[1]) => {
            body.into_iter().next().expect("the ticked statement")
        }
        kind => Stmt { kind, ..stmt },
    }
}

/// Returns whether `stmt` is an inserted tick.
fn is_tick(stmt: &Stmt) -> bool {
    matches!(&stmt.kind, StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { name, .. }, .. })
        if name.kind == NameKind::FullyQualified && name.parts.len() == 1 && name.parts[0] == TICK_FUNCTION)
}

/// Returns whether the code php-src generates for `stmt` ends with a `TICKS` opcode, or `None`
/// when the statement generates no code and leaves the previous answer standing.
fn ends_with_tick(stmt: &Stmt) -> Option<bool> {
    match &stmt.kind {
        _ if is_tick(stmt) => Some(true),
        StmtKind::Return(_)
        | StmtKind::Throw(_)
        | StmtKind::Break(_)
        | StmtKind::Continue(_)
        | StmtKind::Goto(_) => Some(true),
        StmtKind::GotoLabel(_)
        | StmtKind::UseDecl { .. }
        | StmtKind::NamespaceDecl { .. } => None,
        StmtKind::Synthetic(body) => body_end(body, None),
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            let last = else_body
                .as_ref()
                .or_else(|| elseif_clauses.last().map(|(_, body)| body))
                .unwrap_or(then_body);
            body_end(last, Some(false))
        }
        StmtKind::Try { catches, finally_body: None, .. } => catches
            .last()
            .map_or(Some(false), |catch| body_end(&catch.body, Some(false))),
        StmtKind::Switch { subject, cases, default } => {
            // A switch on anything but a variable or a literal frees its subject at the end.
            let freed = !matches!(
                subject.kind,
                ExprKind::Variable(_)
                    | ExprKind::IntLiteral(_)
                    | ExprKind::FloatLiteral(_)
                    | ExprKind::StringLiteral(_)
                    | ExprKind::BoolLiteral(_)
                    | ExprKind::Null
            );
            if freed {
                return Some(false);
            }
            // The bodies follow each other in the generated code; the AST keeps `default` apart,
            // so it is taken as the last body, where it is almost always written.
            let mut state = Some(false);
            for body in cases.iter().map(|(_, body)| body).chain(default.iter()) {
                state = body_end(body, state);
            }
            state
        }
        _ => Some(false),
    }
}

/// Folds `ends_with_tick()` over a statement list that starts after code ending as `initial`.
fn body_end(body: &[Stmt], initial: Option<bool>) -> Option<bool> {
    body.iter().fold(initial, |state, stmt| ends_with_tick(stmt).or(state))
}

/// Returns whether `stmt` is a `unset(...)` call statement with more than one argument.
fn multi_unset(stmt: &Stmt) -> bool {
    matches!(&stmt.kind, StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { name, args }, .. })
        if args.len() > 1 && name.last_segment().is_some_and(|last| last.eq_ignore_ascii_case("unset")))
}

/// Splits a statement that php-src compiles as a statement list into its items.
fn list_items(stmt: Stmt) -> Vec<Stmt> {
    let span = stmt.span;
    match stmt.kind {
        StmtKind::Synthetic(items) => items,
        StmtKind::Global { vars } if vars.len() > 1 => vars
            .into_iter()
            .map(|var| Stmt::new(StmtKind::Global { vars: vec![var] }, span))
            .collect(),
        StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { name, args }, span: call_span, .. }) => args
            .into_iter()
            .map(|arg| {
                let call = Expr::new(ExprKind::FunctionCall { name: name.clone(), args: vec![arg] }, call_span);
                Stmt::new(StmtKind::ExprStmt(call), span)
            })
            .collect(),
        kind => vec![Stmt { kind, ..stmt }],
    }
}

/// Inserts the ticks php-src emits after `stmt`, a statement that started with `first` and was
/// parsed with `ticks_before` in effect. `file_level` says whether the statement belongs to the
/// file or a braced namespace scope, and `body_start` whether it opens a function body
/// (`take_body_start()`).
pub fn insert(stmt: Stmt, first: &Token, ticks_before: i64, file_level: bool, body_start: bool) -> Stmt {
    let stmt = insert_ticks(stmt, first, ticks_before, file_level, body_start);
    // A statement that emits no opcode, such as `;`, a label, `{}` or a `declare` that adds no
    // tick, leaves the next one opening the body.
    if body_start {
        AT_BODY_START.with(|cell| cell.set(ends_with_tick(&stmt).is_none()));
    }
    stmt
}

/// Returns `stmt` followed by the ticks php-src emits after it, as described on `insert()`.
fn insert_ticks(stmt: Stmt, first: &Token, ticks_before: i64, file_level: bool, body_start: bool) -> Stmt {
    let ticks = current();
    if ticks == 0 || crate::syntax::parser::validation_only() {
        return stmt;
    }
    let span = stmt.span;
    match first {
        Token::Semicolon | Token::OpenTag | Token::LBrace | Token::Use => return stmt,
        Token::InlineHtml(text) if text.is_empty() => return stmt,
        Token::Namespace if matches!(stmt.kind, StmtKind::NamespaceDecl { .. } | StmtKind::NamespaceBlock { .. }) => {
            return stmt;
        }
        // `declare(ticks=N);` itself ticks when it turns ticks on, or when it opens a function
        // body (`zend_emit_tick()` finds no tick before it); elsewhere in ticking code the
        // previous statement already ended with a tick.
        Token::Declare if matches!(&stmt.kind, StmtKind::Synthetic(body) if body.is_empty()) => {
            return if ticks_before == 0 || body_start {
                Stmt::new(StmtKind::Synthetic(vec![tick_statement(ticks, span)]), span)
            } else {
                stmt
            };
        }
        _ => {}
    }
    match &stmt.kind {
        StmtKind::GotoLabel(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::NamespaceBlock { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::IncludeOnceGuard { .. } => return stmt,
        StmtKind::FunctionDecl { .. }
        | StmtKind::ClassDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
            if file_level =>
        {
            return stmt;
        }
        _ => {}
    }
    if ends_with_tick(&stmt) != Some(false) {
        return stmt;
    }
    let per_item = match first {
        Token::Echo | Token::Global => true,
        Token::Static => matches!(&stmt.kind, StmtKind::Synthetic(items)
            if items.iter().all(|item| matches!(item.kind, StmtKind::StaticVar { .. }))),
        Token::Identifier(_) => multi_unset(&stmt),
        _ => false,
    };
    let items = if per_item { list_items(stmt) } else { vec![stmt] };
    let mut body = Vec::with_capacity(items.len() * 2);
    for item in items {
        let item_span = item.span;
        body.push(item);
        body.push(tick_statement(ticks, item_span));
    }
    Stmt::new(StmtKind::Synthetic(body), span)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the literal conversion follows `zval_get_long()`.
    #[test]
    fn ticks_values_convert_like_zval_get_long() {
        assert_eq!(value_from_literal(&Token::IntLiteral(3)), 3);
        assert_eq!(value_from_literal(&Token::FloatLiteral(2.9)), 2);
        assert_eq!(value_from_literal(&Token::StringLiteral("2".into())), 2);
        assert_eq!(value_from_literal(&Token::StringLiteral(" 4abc".into())), 4);
        assert_eq!(value_from_literal(&Token::StringLiteral("2.5".into())), 2);
        assert_eq!(value_from_literal(&Token::StringLiteral("1e1".into())), 10);
        assert_eq!(value_from_literal(&Token::StringLiteral("x".into())), 0);
        // An integer spelling stays exact; one too wide for a long saturates.
        assert_eq!(
            value_from_literal(&Token::StringLiteral("9007199254740993".into())),
            9_007_199_254_740_993
        );
        assert_eq!(value_from_literal(&Token::StringLiteral("99999999999999999999".into())), i64::MAX);
        assert_eq!(value_from_literal(&Token::IntLiteral(4_294_967_296)), 4_294_967_296);
    }

    /// Verifies the tick operand is the value narrowed to 32 bits, as `zend_emit_tick()` stores it.
    #[test]
    fn tick_operand_narrows_to_32_bits() {
        let operand = |ticks| match tick_statement(ticks, Span::dummy()).kind {
            StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { args, .. }, .. }) => match args[0].kind {
                ExprKind::IntLiteral(value) => value,
                _ => panic!("tick operand is not an int literal"),
            },
            _ => panic!("tick is not a call statement"),
        };
        assert_eq!(operand(3), 3);
        assert_eq!(operand(4_294_967_296), 0);
        assert_eq!(operand(4_294_967_298), 2);
        assert_eq!(operand(-1), 4_294_967_295);
    }

    /// Returns the `N` of each tick directly inside `stmt`'s `Synthetic` wrapper.
    fn tick_values(stmt: &Stmt) -> Vec<i64> {
        let StmtKind::Synthetic(items) = &stmt.kind else {
            return Vec::new();
        };
        items
            .iter()
            .filter(|item| is_tick(item))
            .filter_map(|item| match &item.kind {
                StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { args, .. }, .. }) => {
                    match args.first().map(|arg| &arg.kind) {
                        Some(ExprKind::IntLiteral(value)) => Some(*value),
                        _ => None,
                    }
                }
                _ => None,
            })
            .collect()
    }

    /// Parses `source` and returns its top-level statements.
    fn parse(source: &str) -> Vec<Stmt> {
        crate::syntax::parser::parse_test_source(source).expect("the fixture parses")
    }

    /// Verifies the statement form: the directive itself ticks, every later statement ticks
    /// once per list item, file-level functions do not, and an `if` ending with its branch's
    /// tick gets none of its own.
    #[test]
    fn ticks_follow_each_statement_after_the_directive() {
        let program = parse(
            "<?php $a = 0; declare(ticks=2); $a = 1; echo 1, 2; function f() { return 1; } \
             if (true) { $a = 2; } while (false) {}",
        );
        assert_eq!(program.len(), 7);
        assert!(tick_values(&program[0]).is_empty());
        assert_eq!(tick_values(&program[1]), vec![2]);
        assert_eq!(tick_values(&program[2]), vec![2]);
        assert_eq!(tick_values(&program[3]), vec![2, 2]);
        let StmtKind::FunctionDecl { body, .. } = &program[4].kind else {
            panic!("a file-level function stays a declaration: {:?}", program[4].kind);
        };
        assert!(tick_values(&body[0]).is_empty(), "a return already ends with a tick");
        let StmtKind::If { then_body, .. } = &program[5].kind else {
            panic!("the if gets no tick of its own: {:?}", program[5].kind);
        };
        assert_eq!(tick_values(&then_body[0]), vec![2]);
        assert_eq!(tick_values(&program[6]), vec![2], "a loop always ticks");
    }

    /// Verifies the block form restoring the outer value, `ticks=0`, and `for` clauses, which
    /// never tick.
    #[test]
    fn ticks_follow_the_block_form_and_skip_for_clauses() {
        let program = parse(
            "<?php declare(ticks=3) { $a = 1; } $b = 1; declare(ticks=1); \
             declare(ticks=0) { $c = 1; } for ($i = 0; $i < 1; $i++) { $d = 1; }",
        );
        let StmtKind::Synthetic(block) = &program[0].kind else {
            panic!("the block form is a statement list: {:?}", program[0].kind);
        };
        assert_eq!(tick_values(&block[0]), vec![3]);
        assert!(tick_values(&program[1]).is_empty(), "the block form ends at its body");
        let StmtKind::Synthetic(off) = &program[3].kind else {
            panic!("the block form is a statement list: {:?}", program[3].kind);
        };
        assert!(tick_values(&off[0]).is_empty(), "ticks=0 turns ticks off");
        assert_eq!(tick_values(&program[3]), vec![1], "the block itself ticks outside");
        let StmtKind::Synthetic(items) = &program[4].kind else {
            panic!("the loop is followed by its tick: {:?}", program[4].kind);
        };
        let StmtKind::For { init, update, .. } = &items[0].kind else {
            panic!("the loop comes first: {:?}", items[0].kind);
        };
        assert!(init.as_deref().is_some_and(|stmt| tick_values(stmt).is_empty()));
        assert!(update.as_deref().is_some_and(|stmt| tick_values(stmt).is_empty()));
    }

    /// Verifies that a new parse, such as an included file or an eval fragment, starts with
    /// ticks off and leaves the caller's value in place.
    #[test]
    fn ticks_start_off_in_every_parse() {
        let _outer = scope(5);
        let program = parse("<?php $a = 1;");
        assert!(tick_values(&program[0]).is_empty());
        assert_eq!(current(), 5);
    }
}
