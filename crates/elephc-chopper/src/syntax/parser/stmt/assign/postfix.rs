//! Purpose:
//! Detects and lowers postfix assignments for complex expression targets.
//! Replays parseable l-values and creates effect-preserving lowerings for property/static assignments.
//!
//! Called from:
//! - `crate::syntax::parser::stmt::simple::parse_expr_stmt()` and assignment statement dispatch.
//!
//! Key details:
//! - Complex target lowering must not duplicate side effects while preserving PHP source evaluation order.

use crate::syntax::parser::validation_only;
use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::parser::ast::{
    BinOp, Expr, ExprKind, InstanceOfTarget, Stmt, StmtKind, NESTED_APPEND_TEMP_PREFIX,
};
use crate::syntax::parser::expr::{parse_assignment_value_expr, parse_expr};
use crate::syntax::span::Span;

use super::super::expect_semicolon;
use super::compound::{assignment_operator, assignment_value, AssignmentOperator};

/// Parses a postfix assignment where the target involves property access, array access,
/// or other complex expressions. Detects `+=` append style via `[]` in the target.
/// Returns the lowered `StmtKind` directly for simple targets, or synthesizes a
/// temporary-variable sequence for effectful (compound operator) targets that cannot
/// be replayed safely.
/// Returns `Ok(None)` if the token range does not contain a postfix assignment pattern.
#[allow(unreachable_code)]
pub(in crate::syntax::parser::stmt) fn try_parse_postfix_assignment(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Option<Stmt>, CompileError> {
    let start = *pos;
    let Some((assign_pos, op)) = find_top_level_assignment(tokens, start) else {
        return Ok(None);
    };
    if assign_pos < start + 3 {
        return Ok(None);
    }
    if validation_only() {
        // Validate both sides as expressions, then discard the assignment shape. The
        // compiler-only lowerers below reject call-result and effectful targets that
        // PHP's parser accepts.
        let lhs = &tokens[start..assign_pos];
        let mut lhs_pos = 0usize;
        let _ = parse_expr(lhs, &mut lhs_pos)?;
        if lhs_pos != lhs.len() {
            return Err(CompileError::new(span, "Invalid assignment target"));
        }
        *pos = assign_pos + 1;
        let _ = parse_assignment_value_expr(tokens, pos)?;
        expect_semicolon(tokens, pos)?;
        let _ = op;
        return Ok(Some(Stmt::new(StmtKind::ExprStmt(Expr::new(ExprKind::Null, span)), span)));
    }

    let lhs = &tokens[start..assign_pos];
    let is_append = lhs.len() >= 3
        && lhs[lhs.len() - 2].0 == Token::LBracket
        && lhs[lhs.len() - 1].0 == Token::RBracket;
    if contains_empty_dimension(lhs)
        && (!is_append || op != AssignmentOperator::Assign
            || contains_empty_dimension(&lhs[..lhs.len() - 2]))
    {
        return parse_append_write_statement(tokens, pos, span).map(Some);
    }
    let contains_postfix = lhs
        .iter()
        .skip(1)
        .any(|(token, _)| matches!(token, Token::Arrow | Token::QuestionArrow | Token::LBracket));
    if !contains_postfix {
        return Ok(None);
    }

    let mut lhs_pos = 0;
    let lhs_expr_tokens = if is_append {
        &lhs[..lhs.len() - 2]
    } else {
        lhs
    };
    let lhs_expr = parse_expr(lhs_expr_tokens, &mut lhs_pos)?;
    if lhs_pos != lhs_expr_tokens.len() {
        return Err(CompileError::new(span, "Invalid assignment target"));
    }
    let lhs_expr = if is_append {
        match lhs_expr.kind {
            ExprKind::DynamicPropertyAccess { object, property } => match property.kind {
                ExprKind::StringLiteral(property) => Expr::new(ExprKind::PropertyAccess { object, property }, lhs_expr.span),
                _ => Expr::new(ExprKind::DynamicPropertyAccess { object, property }, lhs_expr.span),
            },
            _ => lhs_expr,
        }
    } else { lhs_expr };

    let computed_indexed_update = !is_append && matches!(lhs_expr.kind, ExprKind::ArrayAccess { .. })
        && matches!(op, AssignmentOperator::Compound(_))
        && computed_receiver_property_target(&lhs_expr);

    // Runtime-name writes need the expression lowerer's captured RHS and lazy ??= plan.
    // A handcrafted assignment without its result target evaluated the value twice.
    if !is_append && (matches!(lhs_expr.kind, ExprKind::DynamicPropertyAccess { .. })
        || (op != AssignmentOperator::Assign && (computed_storage_property_target(&lhs_expr)
            || (computed_receiver_property_target(&lhs_expr) && !computed_indexed_update)))) {
        let value = if matches!(lhs_expr.kind, ExprKind::DynamicPropertyAccess { .. }) {
            parse_expr(tokens, pos)?
        } else {
            let start = *pos;
            let expression = crate::syntax::parser::expr::parse_scoped_write_expr(tokens, pos)?;
            if matches!(expression.kind, ExprKind::Assignment { .. }) { expression } else {
                // Low-precedence logic can wrap the assignment; retain its ordinary expression scope.
                *pos = start;
                parse_expr(tokens, pos)?
            }
        };
        expect_semicolon(tokens, pos)?;
        return Ok(Some(Stmt::new(StmtKind::ExprStmt(value), span)));
    }

    *pos = assign_pos + 1;
    if op == AssignmentOperator::Assign
        && matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::Ampersand))
    {
        *pos += 1;
        let source = parse_assignment_value_expr(tokens, pos)?;
        expect_semicolon(tokens, pos)?;
        // An append needs a fresh element key before the source cell can be bound. The
        // reference path only rewrites an existing element, so reject the form instead of
        // silently rebinding the container itself to the source value.
        if is_append {
            return Err(CompileError::new(
                span,
                "Reference append (`$array[] = &$value`) is not supported",
            ));
        }
        return lower_postfix_reference_assignment(lhs_expr, source, span).map(Some);
    }
    let rhs = parse_assignment_value_expr(tokens, pos)?;
    if computed_indexed_update && matches!(tokens.get(*pos).map(|(token, _)| token),
        Some(Token::And | Token::Or | Token::Xor))
    {
        *pos = start;
        let expression = parse_expr(tokens, pos)?;
        expect_semicolon(tokens, pos)?;
        return Ok(Some(Stmt::new(StmtKind::ExprStmt(expression), span)));
    }
    expect_semicolon(tokens, pos)?;
    if computed_indexed_update {
        return lower_computed_property_element_update(lhs_expr, op, rhs, span).map(Some);
    }
    if op != AssignmentOperator::Assign && !can_replay_assignment_target(&lhs_expr) {
        return lower_effectful_postfix_assignment(lhs_expr, op, rhs, span).map(Some);
    }
    // A compound write reads its element at store time too, so a right-hand side that
    // reassigns a plain-variable index decides which element is READ as well as which is
    // written: `$c = [10, 20]; $k = 0; $c[$k] += ($k = 1);` leaves `[10, 21]` in PHP. The
    // desugar below embeds that read INSIDE the right-hand side, where it would still see
    // the old index, so the right-hand side is settled into a temporary first.
    //
    // `??=` is deliberately excluded although it is also "not `Assign`": its right-hand
    // side is LAZY, evaluated only when the key is absent. Hoisting it runs it every time
    // AND before the presence check, so `$a[$slot] ??= ($slot = 0)` would test the slot the
    // right-hand side just selected instead of the one written in the source.
    let mut hoisted = EffectfulTargetLowerer::new(span);
    let (lhs_expr, rhs) = if is_append
        && matches!(lhs_expr.kind, ExprKind::PropertyAccess { .. })
        && has_delayed_static_receiver(&lhs_expr)
    {
        // Computed dimensions run before the RHS, but pure property traversal waits until
        // afterwards. A child-property append must not retain the old static object chain.
        let target = hoisted.stabilize_array_base(lhs_expr);
        (target, hoisted.stabilize_unconditionally(rhs))
    } else if op == AssignmentOperator::Assign
        && !(is_append && matches!(lhs_expr.kind, ExprKind::ArrayAccess { .. }))
        && (computed_storage_property_target(&lhs_expr)
        || computed_receiver_property_target(&lhs_expr)) {
        // Settle computed roots, names and keys before the RHS, retaining writable traversal.
        hoisted.scoped = true;
        (hoisted.stabilize_array_base(lhs_expr), rhs)
    } else {
        let rhs = if matches!(op, AssignmentOperator::Compound(_))
            && compound_rhs_can_disturb_index(&lhs_expr, &rhs)
        {
            hoisted.stabilize_unconditionally(rhs)
        } else {
            rhs
        };
        (lhs_expr, rhs)
    };
    // A compound operation reads and writes one dimension. Capture a mutable index after
    // any eager RHS evaluation, before a diagnostic handler can change its source variable.
    let lhs_expr = if matches!(op, AssignmentOperator::Compound(_)) {
        hoisted.snapshot_update_dimension(lhs_expr)
    } else {
        lhs_expr
    };
    let lhs_span = lhs_expr.span;
    if is_append {
        let stmt = match lhs_expr.kind {
            ExprKind::Variable(array) => StmtKind::ArrayPush { array, value: rhs },
            ExprKind::PropertyAccess { object, property } => StmtKind::PropertyArrayPush {
                object,
                property,
                value: rhs,
            },
            ExprKind::ArrayAccess { array, index } => {
                return lower_nested_append_assignment(
                    Expr::new(ExprKind::ArrayAccess { array, index }, lhs_span),
                    rhs,
                    span,
                )
                .map(Some);
            }
            _ => return Err(CompileError::new(span, "Invalid assignment target")),
        };
        return Ok(Some(hoisted.finish_if_used(stmt, span)));
    }

    let value = assignment_value(lhs_expr.clone(), op, rhs, span);

    let stmt = match lhs_expr.kind {
        ExprKind::ArrayAccess { array, index } => match array.kind {
            ExprKind::Variable(array) => StmtKind::ArrayAssign {
                array,
                index: *index,
                value,
            },
            ExprKind::PropertyAccess { object, property } => StmtKind::PropertyArrayAssign {
                object,
                property,
                index: *index,
                value,
            },
            _ => StmtKind::NestedArrayAssign {
                target: Expr::new(ExprKind::ArrayAccess { array, index }, span),
                value,
            },
        },
        ExprKind::PropertyAccess { object, property } => StmtKind::PropertyAssign {
            object,
            property,
            value,
        },
        ExprKind::DynamicPropertyAccess { object, property } => StmtKind::ExprStmt(Expr::new(
            ExprKind::Assignment {
                target: Box::new(Expr::new(
                    ExprKind::DynamicPropertyAccess { object, property },
                    lhs_span,
                )),
                value: Box::new(value),
                result_target: None,
                prelude: Vec::new(),
                conditional_value_temp: None,
            },
            span,
        )),
        _ => return Err(CompileError::new(span, "Invalid assignment target")),
    };

    Ok(Some(hoisted.finish_if_used(stmt, span)))
}

/// True when `target` writes an element at a plain-VARIABLE index and `rhs` can reassign
/// that variable before the write lands.
///
/// A replay-safe right-hand side has no effects at all, so it can disturb nothing — which is
/// what keeps `$counts[$k]++` and `$sums[$k] += $n` on the existing path, emitting no temporary.
/// Every other right-hand side is settled first.
///
/// The gate used to also require the right-hand side to MENTION the index by name, which was
/// unsound: `$c[$k] += (function() use (&$k) { $k = 1; return 1; })();` answered `10,11` where
/// PHP answers `10,21`, because the mention sits in a closure the call expression does not scan.
/// Widening it costs a temporary on shapes like `$sums[$k] += f()` and costs no correctness:
/// PHP evaluates a compound assignment's right-hand side BEFORE reading the element, so settling
/// it early is what the language does anyway.
fn compound_rhs_can_disturb_index(target: &Expr, rhs: &Expr) -> bool {
    let ExprKind::ArrayAccess { index, .. } = &target.kind else {
        return false;
    };
    if !matches!(index.kind, ExprKind::Variable(_)) {
        return false;
    }
    !can_replay_assignment_target(rhs)
}

/// Lowers an append through a nested array target (`$a[0][] = $value`) into a
/// synthetic read/append/write-back sequence. The temporary append triggers the
/// existing copy-on-write split, and the final assignment stores the detached
/// nested array back into the original slot.
#[allow(unreachable_code)]
pub fn lower_nested_append_assignment(
    target: Expr,
    value: Expr,
    span: Span,
) -> Result<Stmt, CompileError> {
    if validation_only() {
        return Ok(Stmt::new(StmtKind::ExprStmt(Expr::new(ExprKind::Null, span)), span));
    }
    let mut lowerer = EffectfulTargetLowerer::new(span);
    // The bucket is read and written back through the same target, so a key that reads an
    // element would warn twice for a missing key where PHP warns once.
    lowerer.hoist_element_read_keys = true;
    let delayed_receiver = has_delayed_static_receiver(&target);
    let target = lowerer.stabilize_array_target(target);
    let value = if delayed_receiver {
        lowerer.stabilize_unconditionally(value)
    } else {
        value
    };
    let temp = lowerer.next_nested_append_temp_name();
    lowerer.stmts.push(Stmt::new(
        StmtKind::Assign {
            name: temp.clone(),
            value: target.clone(),
        },
        span,
    ));
    lowerer.stmts.push(Stmt::new(
        StmtKind::ArrayPush {
            array: temp.clone(),
            value,
        },
        span,
    ));
    let write_back =
        assignment_target_store_stmt(target, Expr::new(ExprKind::Variable(temp), span), span)?;
    Ok(lowerer.finish(write_back))
}

/// Builds the statement that writes `value` back into an already-stabilized
/// assignment target. Supports the same local, property, static property, and
/// array target families as postfix assignment lowering.
pub fn assignment_target_store_stmt(
    target: Expr,
    value: Expr,
    span: Span,
) -> Result<StmtKind, CompileError> {
    match target.kind {
        ExprKind::Variable(name) => Ok(StmtKind::Assign { name, value }),
        ExprKind::PropertyAccess { object, property } => Ok(StmtKind::PropertyAssign {
            object,
            property,
            value,
        }),
        ExprKind::StaticPropertyAccess { receiver, property } => {
            Ok(StmtKind::StaticPropertyAssign {
                receiver,
                property,
                value,
            })
        }
        ExprKind::ArrayAccess { array, index } => match array.kind {
            ExprKind::Variable(array) => Ok(StmtKind::ArrayAssign {
                array,
                index: *index,
                value,
            }),
            ExprKind::PropertyAccess { object, property } => Ok(StmtKind::PropertyArrayAssign {
                object,
                property,
                index: *index,
                value,
            }),
            ExprKind::StaticPropertyAccess { receiver, property } => {
                Ok(StmtKind::StaticPropertyArrayAssign {
                    receiver,
                    property,
                    index: *index,
                    value,
                })
            }
            _ => Ok(StmtKind::NestedArrayAssign {
                target: Expr::new(ExprKind::ArrayAccess { array, index }, span),
                value,
            }),
        },
        _ => Err(CompileError::new(span, "Invalid assignment target")),
    }
}

/// Parses discarded post-increment/decrement on a scoped (static class member) l-value target.
/// Handles `A::$x++`, `static::$x--`, `parent::$y++`, etc. Returns `Ok(None)` when no
/// postfix `++`/`--` is found at the top level of the statement.
pub(in crate::syntax::parser::stmt) fn try_parse_scoped_postfix_incdec(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Option<Stmt>, CompileError> {
    let start = *pos;
    let Some((incdec_pos, is_increment)) = find_top_level_postfix_incdec(tokens, start) else {
        return Ok(None);
    };
    if incdec_pos < start + 3 {
        return Ok(None);
    }
    if assignment_precedes(tokens, start, incdec_pos) {
        return Ok(None);
    }

    let lhs = &tokens[start..incdec_pos];
    if contains_empty_dimension(lhs) {
        return parse_append_write_statement(tokens, pos, span).map(Some);
    }
    let mut lhs_pos = 0;
    let lhs_expr = parse_expr(lhs, &mut lhs_pos)?;
    if lhs_pos != lhs.len() {
        return Err(CompileError::new(span, "Invalid increment target"));
    }

    if !matches!(lhs_expr.kind, ExprKind::StaticPropertyAccess { .. }) {
        return Ok(None);
    }

    *pos = incdec_pos + 1;
    expect_semicolon(tokens, pos)?;

    lower_postfix_incdec_assignment(lhs_expr, is_increment, span).map(Some)
}

/// Claims a discarded computed property-element postfix without consuming surrounding expressions.
pub(in crate::syntax::parser::stmt) fn try_parse_computed_property_element_postfix_incdec(
    tokens: &[SpannedToken], pos: &mut usize, span: Span,
) -> Result<Option<Stmt>, CompileError> {
    let start = *pos;
    let Some((position, increment)) = find_top_level_postfix_incdec(tokens, start) else { return Ok(None); };
    if !matches!(tokens.get(position + 1), Some((Token::Semicolon, _)))
        || assignment_precedes(tokens, start, position) { return Ok(None); }
    let lhs = &tokens[start..position];
    if contains_empty_dimension(lhs) { return Ok(None); }
    let mut consumed = 0;
    let Ok(target) = parse_expr(lhs, &mut consumed) else { return Ok(None); };
    if consumed != lhs.len() || !matches!(target.kind, ExprKind::ArrayAccess { .. })
        || !computed_receiver_property_target(&target) { return Ok(None); }
    *pos = position + 1;
    expect_semicolon(tokens, pos)?;
    lower_postfix_incdec_assignment(target, increment, span).map(Some)
}

/// Parses discarded post-increment/decrement on a complex l-value target.
///
/// For statement contexts the original expression result is unused, so `$a[0]++`
/// can be lowered to the same read-modify-write shape as `$a[0] += 1`.
/// Simple local `$x++` is left to the existing local-variable parser.
pub(in crate::syntax::parser::stmt) fn try_parse_postfix_incdec(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Option<Stmt>, CompileError> {
    let start = *pos;
    let Some((incdec_pos, is_increment)) = find_top_level_postfix_incdec(tokens, start) else {
        return Ok(None);
    };
    if incdec_pos < start + 3 {
        return Ok(None);
    }
    if assignment_precedes(tokens, start, incdec_pos) {
        return Ok(None);
    }

    let lhs = &tokens[start..incdec_pos];
    let contains_complex_target = lhs
        .iter()
        .skip(1)
        .any(|(token, _)| matches!(token, Token::Arrow | Token::QuestionArrow | Token::LBracket));
    if !contains_complex_target {
        return Ok(None);
    }
    if contains_empty_dimension(lhs) {
        return parse_append_write_statement(tokens, pos, span).map(Some);
    }

    let mut lhs_pos = 0;
    let lhs_expr = parse_expr(lhs, &mut lhs_pos)?;
    if lhs_pos != lhs.len() {
        return Err(CompileError::new(span, "Invalid increment target"));
    }

    *pos = incdec_pos + 1;
    expect_semicolon(tokens, pos)?;

    lower_postfix_incdec_assignment(lhs_expr, is_increment, span).map(Some)
}

/// Reports whether a top-level assignment operator comes BEFORE `incdec_pos`.
///
/// When it does, the `++`/`--` belongs to the assignment's right-hand side, not to the statement:
/// `$t += $b[0]++;` increments `$b[0]`, it does not increment `$t += $b[0]`. Both postfix-incdec
/// statement parsers used to claim such a statement anyway, parse the whole `$t += $b[0]` as their
/// target, and reject it with `Invalid assignment target` (issue #682). Declining here hands the
/// statement to the assignment parsers, which lower the increment inside the value expression.
fn assignment_precedes(tokens: &[SpannedToken], start: usize, incdec_pos: usize) -> bool {
    find_top_level_assignment(tokens, start)
        .is_some_and(|(assign_pos, _)| assign_pos < incdec_pos)
}

/// Detects write-only dimensions without substituting an ordinary array index.
fn contains_empty_dimension(tokens: &[SpannedToken]) -> bool {
    tokens.windows(2).any(|pair| pair[0].0 == Token::LBracket && pair[1].0 == Token::RBracket)
}

/// Lets the expression parser choose the fetch context for an append/update statement.
fn parse_append_write_statement(
    tokens: &[SpannedToken], pos: &mut usize, span: Span,
) -> Result<Stmt, CompileError> {
    let value = parse_expr(tokens, pos)?;
    expect_semicolon(tokens, pos)?;
    Ok(Stmt::new(StmtKind::ExprStmt(value), span))
}

/// Parses a scoped (static class member) postfix assignment, handling targets like
/// `$obj::prop`, `$obj::$prop`, and `$obj::prop[]`. Detects `+=` append style via `[]`.
/// For compound operators on static properties that cannot be replayed safely, lowers
/// to a temporary-variable sequence via `lower_effectful_static_assignment`.
/// Returns `Ok(None)` when no scoped assignment pattern is found.
pub(in crate::syntax::parser::stmt) fn try_parse_scoped_property_assignment(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Option<Stmt>, CompileError> {
    let start = *pos;
    let Some((assign_pos, op)) = find_top_level_assignment(tokens, start) else {
        return Ok(None);
    };
    if assign_pos < start + 3 {
        return Ok(None);
    }

    let lhs = &tokens[start..assign_pos];
    let is_append = lhs.len() >= 3
        && lhs[lhs.len() - 2].0 == Token::LBracket
        && lhs[lhs.len() - 1].0 == Token::RBracket;
    if contains_empty_dimension(lhs)
        && (!is_append || op != AssignmentOperator::Assign
            || contains_empty_dimension(&lhs[..lhs.len() - 2]))
    {
        return parse_append_write_statement(tokens, pos, span).map(Some);
    }
    let mut lhs_pos = 0;
    let lhs_expr_tokens = if is_append {
        &lhs[..lhs.len() - 2]
    } else {
        lhs
    };
    let lhs_expr = parse_expr(lhs_expr_tokens, &mut lhs_pos)?;
    if lhs_pos != lhs_expr_tokens.len() {
        return Err(CompileError::new(span, "Invalid assignment target"));
    }

    if op == AssignmentOperator::Assign
        && matches!(tokens.get(assign_pos + 1).map(|(token, _)| token), Some(Token::Ampersand))
        && !matches!(lhs_expr.kind, ExprKind::StaticPropertyAccess { .. })
    {
        // A scoped receiver can still lead to a property or array target (`Foo::make()->p`,
        // `Foo::items()[0]`); let the postfix writer name the actual unsupported shape.
        return try_parse_postfix_assignment(tokens, pos, span);
    }

    // A static property followed by object access is an instance-property target,
    // not a static store. The shared expression prelude evaluates an effectful RHS before
    // the delayed static receiver fetch, matching PHP instead of retaining a stale object.
    if is_instance_property_assignment_target(&lhs_expr) {
        if !is_append {
            let value = parse_expr(tokens, pos)?;
            expect_semicolon(tokens, pos)?;
            return Ok(Some(Stmt::new(StmtKind::ExprStmt(value), span)));
        }
        return try_parse_postfix_assignment(tokens, pos, span);
    }

    *pos = assign_pos + 1;
    // `C::$property =& $local` rebinds the static slot to the local's reference cell. The
    // checker rejects it when the property already has an alias, which the store-then-alias
    // lowering cannot detach. The source can also be a property access (`self::$p = &$this->q`),
    // which the lowering binds through the static slot's reference cell.
    if op == AssignmentOperator::Assign
        && !is_append
        && matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::Ampersand))
    {
        if let ExprKind::StaticPropertyAccess { receiver, property } = &lhs_expr.kind {
            *pos += 1; // consume '&'
            let source = parse_assignment_value_expr(tokens, pos)?;
            expect_semicolon(tokens, pos)?;
            let value = Expr::new(
                ExprKind::Reference(Box::new(source)),
                span,
            );
            return Ok(Some(Stmt::new(
                StmtKind::StaticPropertyAssign {
                    receiver: receiver.clone(),
                    property: property.clone(),
                    value,
                },
                span,
            )));
        }
    }
    let rhs = parse_assignment_value_expr(tokens, pos)?;
    expect_semicolon(tokens, pos)?;
    if op != AssignmentOperator::Assign && !can_replay_assignment_target(&lhs_expr) {
        return lower_effectful_static_assignment(lhs_expr, op, rhs, span).map(Some);
    }
    // A compound update settles a disturbing right-hand side, then captures a mutable index,
    // exactly as `try_parse_postfix_assignment` does for local and property targets.
    let mut hoisted = EffectfulTargetLowerer::new(span);
    let (lhs_expr, rhs) = if matches!(op, AssignmentOperator::Compound(_)) {
        let rhs = if matches!(lhs_expr.kind, ExprKind::StaticPropertyAccess { .. })
            || compound_rhs_can_disturb_index(&lhs_expr, &rhs)
        {
            // Bare static reads also follow the RHS, including hooks and exceptions.
            hoisted.stabilize_unconditionally(rhs)
        } else {
            rhs
        };
        (hoisted.snapshot_update_dimension(lhs_expr), rhs)
    } else {
        (lhs_expr, rhs)
    };
    let value = assignment_value(lhs_expr.clone(), op, rhs, span);

    // `self::$b[$k][] = $v` (and its `static::` / `parent::` / `Named::` siblings) is an append
    // through a *nested* target. The trailing `[]` was stripped from the LHS tokens above, so
    // `lhs_expr` is an `ExprKind::ArrayAccess` and the `if is_append` guard on the bare
    // `StaticPropertyAccess` arm below — which only ever handles `self::$b[] = $v` — cannot
    // match it. Left alone it falls into the plain `ArrayAccess` arm, which ignores `is_append`
    // entirely and emits `StaticPropertyArrayAssign`: the append is silently dropped and the
    // bucket is OVERWRITTEN with the single value. Route it through the same read/append/
    // write-back desugar every other nested-append target already uses; the write-back builder
    // (`assignment_target_store_stmt`) already supports the static-property family.
    if is_append && matches!(lhs_expr.kind, ExprKind::ArrayAccess { .. }) {
        return lower_nested_append_assignment(lhs_expr, value, span).map(Some);
    }

    let stmt = match lhs_expr.kind {
        ExprKind::StaticPropertyAccess { receiver, property } if is_append => {
            StmtKind::StaticPropertyArrayPush {
                receiver,
                property,
                value,
            }
        }
        ExprKind::ArrayAccess { array, index } => match array.kind {
            ExprKind::StaticPropertyAccess { receiver, property } => {
                StmtKind::StaticPropertyArrayAssign {
                    receiver,
                    property,
                    index: *index,
                    value,
                }
            }
            _ => StmtKind::NestedArrayAssign {
                target: Expr::new(ExprKind::ArrayAccess { array, index }, span),
                value,
            },
        },
        ExprKind::StaticPropertyAccess { receiver, property } => StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value,
        },
        _ => return Err(CompileError::new(span, "Invalid assignment target")),
    };

    Ok(Some(hoisted.finish_if_used(stmt, span)))
}

/// Recognizes an instance-property write even when one or more array dimensions follow it.
fn is_instance_property_assignment_target(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. } => true,
        ExprKind::ArrayAccess { array, .. } => is_instance_property_assignment_target(array),
        _ => false,
    }
}

/// Recognizes computed hops in a property-ending chain with a live storage root.
fn computed_storage_property_target(target: &Expr) -> bool {
    matches!(target.kind, ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. })
        && storage_receiver_root(target) && !can_replay_assignment_target(target)
}

/// Recognizes computed receiver values that must be captured separately from writable hops.
fn computed_receiver_property_target(target: &Expr) -> bool {
    if !is_instance_property_assignment_target(target) { return false; }
    let mut root = target;
    loop {
        root = match &root.kind {
            ExprKind::PropertyAccess { object, .. } | ExprKind::DynamicPropertyAccess { object, .. } => object,
            ExprKind::ArrayAccess { array, .. } => array,
            _ => return !can_replay_assignment_target(root),
        };
    }
}

/// Shares scoped receiver and name capture planning with indexed incdec expressions.
pub(crate) fn lower_scoped_instance_dimension_incdec(
    target: &Expr, increment: bool, span: Span,
) -> Option<Stmt> {
    if !matches!(target.kind, ExprKind::ArrayAccess { .. })
        || !is_instance_property_assignment_target(target) { return None; }
    let mut hop = target;
    let mut computed_name = false;
    loop {
        hop = match &hop.kind {
            ExprKind::DynamicPropertyAccess { object, property } => {
                computed_name |= !matches!(property.kind, ExprKind::StringLiteral(_));
                object
            }
            ExprKind::PropertyAccess { object, .. } => object,
            ExprKind::ArrayAccess { array, .. } => array,
            _ => break,
        };
    }
    if !computed_name && !computed_receiver_property_target(target) { return None; }
    lower_computed_property_element_update(target.clone(), AssignmentOperator::IncDec(increment),
        Expr::new(ExprKind::IntLiteral(1), span), span).ok()
}

/// Distinguishes live storage roots from computed values captured once before assignment operands.
fn storage_receiver_root(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::PropertyAccess { object, .. } | ExprKind::DynamicPropertyAccess { object, .. } => storage_receiver_root(object),
        ExprKind::ArrayAccess { array, .. } => storage_receiver_root(array),
        ExprKind::Variable(_) | ExprKind::This | ExprKind::StaticPropertyAccess { .. } => true,
        _ => false,
    }
}

/// Finds a delayed static receiver through literal, runtime-name, and array traversal.
fn has_delayed_static_receiver(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::DynamicPropertyAccess { object, .. } => has_delayed_static_receiver(object),
        ExprKind::ArrayAccess { array, .. } => has_delayed_static_receiver(array),
        _ => false,
    }
}

/// Scans tokens starting from `start` (skipping nested parentheses, brackets, and braces)
/// and returns the position and operator of the first top-level assignment at nesting depth 0.
/// Returns `None` if no assignment operator is found before a semicolon at depth 0.
/// Also returns `None` when a top-level `?` (ternary) is encountered: an `=` inside a ternary
/// branch belongs to the branch expression, not to a statement-level assignment.
pub(super) fn find_top_level_assignment(
    tokens: &[SpannedToken],
    start: usize,
) -> Option<(usize, AssignmentOperator)> {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut pos = start;

    while pos < tokens.len() {
        match tokens[pos].0 {
            Token::LParen => paren_depth += 1,
            Token::RParen => paren_depth = paren_depth.saturating_sub(1),
            Token::LBracket => bracket_depth += 1,
            Token::RBracket => bracket_depth = bracket_depth.saturating_sub(1),
            Token::LBrace | Token::DollarBrace => brace_depth += 1,
            Token::RBrace => brace_depth = brace_depth.saturating_sub(1),
            Token::Semicolon if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                return None;
            }
            Token::Question if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                return None;
            }
            _ if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                if let Some(op) = assignment_operator(&tokens[pos].0) {
                    return Some((pos, op));
                }
            }
            _ => {}
        }
        pos += 1;
    }

    None
}

/// Finds a top-level `++` or `--` before the statement semicolon.
///
/// Nested occurrences inside indexes or call arguments are ignored so expressions
/// such as `$items[$i++] = 1` remain assignment statements with an effectful index.
pub(super) fn find_top_level_postfix_incdec(tokens: &[SpannedToken], start: usize) -> Option<(usize, bool)> {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut pos = start;

    while pos < tokens.len() {
        match tokens[pos].0 {
            Token::LParen => paren_depth += 1,
            Token::RParen => paren_depth = paren_depth.saturating_sub(1),
            Token::LBracket => bracket_depth += 1,
            Token::RBracket => bracket_depth = bracket_depth.saturating_sub(1),
            Token::LBrace | Token::DollarBrace => brace_depth += 1,
            Token::RBrace => brace_depth = brace_depth.saturating_sub(1),
            Token::Semicolon if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                return None;
            }
            // `$k = $c->i++;` is an ASSIGNMENT whose right-hand side ends in `++`, not an
            // increment statement targeting `$k = $c->i`. Stopping at a top-level `=` hands
            // it to the expression parser, which desugars the increment in place; without
            // this the whole line was claimed here and rejected as an invalid target.
            Token::Assign if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                return None;
            }
            // A top-level `?` opens a ternary, so the `++` sits in one of its BRANCHES:
            // `$c ? $a[0]++ : $b;` increments `$a[0]`, it does not increment `$c ? $a[0]`.
            // Claiming it anyway made the scan parse `$c ? $a[0]` as its target and report
            // `Expected ':' in ternary operator` from the middle of a statement the scan had
            // truncated itself (issue #1139). Declining leaves the honest diagnostic, which is
            // that a ternary at statement position is not parsed at all yet (#827, #841).
            // `??` and `?->` are their own tokens, so neither reaches this arm.
            Token::Question if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                return None;
            }
            Token::PlusPlus if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                return Some((pos, true));
            }
            Token::MinusMinus if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                return Some((pos, false));
            }
            _ => {}
        }
        pos += 1;
    }

    None
}

/// Returns `true` if the expression is safe to replay as an l-value in a compound assignment,
/// meaning its value can be read multiple times without observable side effects.
/// Replayable expressions include variables, literals, property/static-property access on
/// replayable bases, and recursively their sub-expressions.
/// Function calls, new[], and most other `ExprKind` variants return `false`.
pub fn can_replay_assignment_target(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_) | ExprKind::This | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::ArrayAccess { array, index } => {
            can_replay_assignment_target(array) && can_replay_assignment_target(index)
        }
        ExprKind::PropertyAccess { object, .. } => can_replay_assignment_target(object),
        ExprKind::DynamicPropertyAccess { object, property } => {
            can_replay_assignment_target(object) && can_replay_assignment_target(property)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            can_replay_assignment_target(left) && can_replay_assignment_target(right)
        }
        ExprKind::InstanceOf { value, target } => {
            can_replay_assignment_target(value) && can_replay_instanceof_target(target)
        }
        ExprKind::Negate(value)
        | ExprKind::Not(value)
        | ExprKind::BitNot(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::PtrCast { expr: value, .. }
        | ExprKind::NamedArg { value, .. }
        | ExprKind::Spread(value) => can_replay_assignment_target(value),
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            can_replay_assignment_target(value) && can_replay_assignment_target(default)
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            can_replay_assignment_target(condition)
                && can_replay_assignment_target(then_expr)
                && can_replay_assignment_target(else_expr)
        }
        ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_)
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => true,
        _ => false,
    }
}

/// Returns whether a replay-safe expression reads an array element anywhere, a read that warns
/// on a missing key each time it is evaluated.
fn reads_array_element(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ArrayAccess { .. } => true,
        ExprKind::PropertyAccess { object, .. } => reads_array_element(object),
        ExprKind::DynamicPropertyAccess { object, property } => {
            reads_array_element(object) || reads_array_element(property)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            reads_array_element(left) || reads_array_element(right)
        }
        ExprKind::InstanceOf { value, .. }
        | ExprKind::Negate(value)
        | ExprKind::Not(value)
        | ExprKind::BitNot(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::PtrCast { expr: value, .. }
        | ExprKind::NamedArg { value, .. }
        | ExprKind::Spread(value) => reads_array_element(value),
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            reads_array_element(value) || reads_array_element(default)
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            reads_array_element(condition)
                || reads_array_element(then_expr)
                || reads_array_element(else_expr)
        }
        _ => false,
    }
}

/// Returns whether an update's array base is one whose single dimension gets an index snapshot.
///
/// A local, a property, or a static property is written by the statement itself, so its key
/// can be captured before the read. Deeper places keep their own nested-write handling.
pub fn update_dimension_base_is_snapshotted(array: &Expr) -> bool {
    matches!(
        array.kind,
        ExprKind::Variable(_)
            | ExprKind::PropertyAccess { .. }
            | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
    )
}

/// Returns whether an update must capture an index before its read and write halves.
pub fn update_index_needs_snapshot(index: &Expr) -> bool {
    match &index.kind {
        ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null => false,
        ExprKind::Variable(name) if crate::syntax::names::is_generated_local_name(name) => false,
        _ => true,
    }
}

/// Recursively checks whether `target` can be used as an r-value in a replay-safe assignment.
fn can_replay_instanceof_target(target: &InstanceOfTarget) -> bool {
    match target {
        InstanceOfTarget::Name(_) => true,
        InstanceOfTarget::Generic(_) => true,
        InstanceOfTarget::Expr(expr) => can_replay_assignment_target(expr),
    }
}

/// Lowers `$place = &$source` for the supported targets: a plain local array element, and a
/// nested array element chain rooted in a plain local (desugared through hidden alias temps
/// by [`lower_nested_reference_assignment`]).
///
/// PHP makes the written slot itself the source variable's reference. The array writer
/// rebinds the hash entry to the source local's managed cell, so an existing reference on
/// the entry is detached without being written through and an existing source cell is
/// reused. Every other target shape is rejected by
/// [`unsupported_reference_assignment_target`] because it has no storage-replacement
/// primitive yet, and a non-variable source cannot be rebound by the writer.
fn lower_postfix_reference_assignment(
    target: Expr,
    source: Expr,
    span: Span,
) -> Result<Stmt, CompileError> {
    // `Class::$property =& $local` joins the static storage; the checker refuses it when the
    // property already has an alias because the two-step lowering cannot detach that alias.
    // The source can be a local variable or a property access (`self::$p =& $this->q`).
    if let ExprKind::StaticPropertyAccess { receiver, property } = &target.kind {
        if !matches!(source.kind, ExprKind::Variable(_) | ExprKind::PropertyAccess { .. }) {
            return Err(CompileError::new(
                source.span,
                "Reference assignment source must be a variable or property access",
            ));
        }
        return Ok(Stmt::new(
            StmtKind::StaticPropertyAssign {
                receiver: receiver.clone(),
                property: property.clone(),
                value: Expr::new(ExprKind::Reference(Box::new(source.clone())), span),
            },
            span,
        ));
    }
    // `$object->property =& $local` rebinds the property slot to the local's reference cell.
    // The `Reference` marker tells the checker to promote the property and the IR lowerer to
    // emit a storage-replacing bind, so an existing alias on the property is detached instead
    // of being written through.
    if let ExprKind::PropertyAccess { object, property } = &target.kind {
        if !reference_target_object_is_stable(object) {
            // Freeze a side-effecting receiver once, then bind through the ordinary variable
            // receiver. The generated local keeps the object alive for the frame, so the
            // property reference cell cannot outlive its owner during this scope.
            let temp = crate::syntax::names::generated_local_name(&format!(
                "__elephc_ref_receiver_{}_{}",
                span.line, span.col
            ));
            let bind = Stmt::new(
                StmtKind::Assign {
                    name: temp.clone(),
                    value: object.as_ref().clone(),
                },
                object.span,
            );
            let receiver = Expr::new(ExprKind::Variable(temp), target.span);
            let value = Expr::new(ExprKind::Reference(Box::new(source.clone())), span);
            let property_assign = Stmt::new(
                StmtKind::PropertyAssign {
                    object: Box::new(receiver),
                    property: property.clone(),
                    value,
                },
                span,
            );
            return Ok(Stmt::new(
                StmtKind::Synthetic(vec![bind, property_assign]),
                span,
            ));
        }
        let ExprKind::Variable(_) = &source.kind else {
            return Err(CompileError::new(
                source.span,
                "Reference assignment source must be a variable",
            ));
        };
        let value = Expr::new(ExprKind::Reference(Box::new(source.clone())), span);
        return Ok(Stmt::new(
            StmtKind::PropertyAssign {
                object: object.clone(),
                property: property.clone(),
                value,
            },
            span,
        ));
    }
    // `$GLOBALS['name'] =& $local` cannot replace the program-global binding safely yet.
    if let ExprKind::ArrayAccess { array, .. } = &target.kind {
        if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
            return Err(CompileError::new(
                target.span,
                "Reference assignment to a $GLOBALS element is not supported; use `$value =& $GLOBALS['name']` to alias the global",
            ));
        }
    }
    // `$a[$k1][$k2] = &$local` (and deeper chains rooted in a plain local) walks the
    // dimensions through hidden reference-bound alias temps and rebinds the leaf entry
    // through the existing plain-element reference writer.
    if let Some(stmt) = lower_nested_reference_assignment(&target, &source, span)? {
        return Ok(stmt);
    }
    if let Some(message) = unsupported_reference_assignment_target(&target) {
        return Err(CompileError::new(span, message));
    }
    // `$local =& $GLOBALS['name']` aliases program-global storage. The source is not an
    // ordinary local, so it keeps the ArrayAccess node for lowering to decide between the
    // main frame and a function's global symbol.
    if let ExprKind::Variable(target_name) = &target.kind {
        if is_globals_literal_access(&source) {
            return Ok(Stmt::new(
                StmtKind::RefAssign {
                    target: target_name.clone(),
                    source,
                },
                span,
            ));
        }
    }
    if !matches!(source.kind, ExprKind::Variable(_)) {
        return Err(CompileError::new(
            source.span,
            "Reference assignment source must be a variable",
        ));
    }
    // `unsupported_reference_assignment_target` accepts exactly this shape; keep the
    // fallback for a future target variant instead of panicking.
    let ExprKind::ArrayAccess { array, index } = target.kind else {
        return Err(CompileError::new(
            span,
            "Reference assignment is only supported for a variable's array element",
        ));
    };
    let ExprKind::Variable(array_name) = array.kind else {
        return Err(CompileError::new(
            span,
            "Reference assignment to an array element requires a variable array",
        ));
    };
    // Keep the reference marker in the value position so the array writer can bind the hash
    // entry to the source's managed cell instead of first storing a value through whatever
    // reference the entry already holds.
    let reference = Expr::new(ExprKind::Reference(Box::new(source)), span);
    let store = StmtKind::ArrayAssign {
        array: array_name,
        index: *index,
        value: reference,
    };
    Ok(Stmt::new(store, span))
}

/// Lowers `$root[$k1]...[$kn] = &$source` for a chain of two or more dimensions rooted in a
/// plain local variable, or returns `Ok(None)` for every other target shape so the caller
/// keeps its existing diagnostics.
///
/// PHP replaces the leaf entry's binding with the source variable's reference cell, detaching
/// whatever reference the entry held without writing through it. No storage-replacement
/// primitive addresses a nested entry directly, so the chain is walked through hidden alias
/// temps instead: each `RefAssign` binds a temp to one dimension's managed cell — the same
/// machinery `$tmp =& $arr[$k]` already uses — which makes the next dimension addressable
/// through a plain variable, and the final `ArrayAssign` carrying a `Reference` value rebinds
/// the leaf entry through the established plain-element writer. Every emitted shape is one
/// the resolver, checker and lowerer already support, so no AST node changes. Key expressions
/// keep their PHP left-to-right order ahead of the source, each evaluated exactly once.
fn lower_nested_reference_assignment(
    target: &Expr,
    source: &Expr,
    span: Span,
) -> Result<Option<Stmt>, CompileError> {
    // Collect the dimensions leaf-first while walking down to the chain root.
    let mut dimensions: Vec<&Expr> = Vec::new();
    let mut root = target;
    while let ExprKind::ArrayAccess { array, index } = &root.kind {
        dimensions.push(index.as_ref());
        root = array.as_ref();
    }
    // Only chains of two or more dimensions rooted in a plain local are desugared; a
    // single dimension keeps the established direct writer and every other root keeps
    // its existing diagnostic.
    if dimensions.len() < 2 {
        return Ok(None);
    }
    let ExprKind::Variable(root_name) = &root.kind else {
        return Ok(None);
    };
    if root_name == "GLOBALS" {
        return Err(CompileError::new(
            target.span,
            "Reference assignment to a $GLOBALS element is not supported; use `$value =& $GLOBALS['name']` to alias the global",
        ));
    }
    if !matches!(source.kind, ExprKind::Variable(_)) {
        return Err(CompileError::new(
            source.span,
            "Reference assignment source must be a variable",
        ));
    }
    dimensions.reverse();
    let mut stmts = Vec::with_capacity(dimensions.len());
    let mut receiver = Expr::new(ExprKind::Variable(root_name.clone()), target.span);
    // Bind one hidden alias per intermediate dimension, outermost first.
    for (position, index) in dimensions[..dimensions.len() - 1].iter().enumerate() {
        let alias = crate::syntax::names::generated_nested_reference_alias(span, position);
        let access = Expr::new(
            ExprKind::ArrayAccess {
                array: Box::new(receiver),
                index: Box::new((*index).clone()),
            },
            target.span,
        );
        stmts.push(Stmt::new(
            StmtKind::RefAssign {
                target: alias.clone(),
                source: access,
            },
            span,
        ));
        receiver = Expr::new(ExprKind::Variable(alias), target.span);
    }
    // Rebind the leaf entry to the source's cell through the plain-element reference writer.
    let ExprKind::Variable(array) = receiver.kind else {
        unreachable!("the innermost receiver is always an alias local");
    };
    let reference = Expr::new(ExprKind::Reference(Box::new(source.clone())), span);
    stmts.push(Stmt::new(
        StmtKind::ArrayAssign {
            array,
            index: dimensions[dimensions.len() - 1].clone(),
            value: reference,
        },
        span,
    ));
    Ok(Some(Stmt::new(StmtKind::Synthetic(stmts), span)))
}

/// Returns whether a property-reference target's receiver names storage that outlives the
/// assignment.
///
/// A call or `new` result has no stable cell to alias: the parser desugaring would evaluate it
/// twice and the local would point into an object the temporary releases. Locals, `$this`,
/// static properties and element chains rooted in one of those are stable.
fn reference_target_object_is_stable(object: &Expr) -> bool {
    match &object.kind {
        ExprKind::Variable(_) | ExprKind::This | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::PropertyAccess { object, .. } => reference_target_object_is_stable(object),
        ExprKind::ArrayAccess { array, index } => {
            reference_target_object_is_stable(array) && reference_target_index_is_stable(index)
        }
        _ => false,
    }
}

/// Returns whether an array index in a reference-property receiver is free of side effects.
///
/// The receiver is lowered once per step of the reference bind; an index containing a call,
/// assignment or property read would run its side effects multiple times. Literal and variable
/// indices are safe, and a negated numeric literal keeps the common `$items[-1]->p` shape.
fn reference_target_index_is_stable(index: &Expr) -> bool {
    match &index.kind {
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::Variable(_)
        | ExprKind::ConstRef(_) => true,
        ExprKind::Negate(inner) => {
            matches!(inner.kind, ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_))
        }
        _ => false,
    }
}

/// Returns whether `expr` is a literal `$GLOBALS['name']` access.
fn is_globals_literal_access(expr: &Expr) -> bool {
    let ExprKind::ArrayAccess { array, index } = &expr.kind else {
        return false;
    };
    matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS")
        && matches!(&index.kind, ExprKind::StringLiteral(_))
}

/// Returns the diagnostic for `$place = &$source` targets the reference writer cannot represent.
///
/// A plain local array element is written by replacing the entry's storage with the source
/// variable's managed cell, so an existing reference on the entry is detached without being
/// written through and an existing cell on the source is reused. A chain of two or more
/// dimensions rooted in a plain local is desugared through hidden alias temps before this
/// diagnostic runs ([`lower_nested_reference_assignment`]). The shapes still rejected here —
/// a property, static property, property array element, or a chain rooted in one of those —
/// have no storage-replacement primitive yet: the two-step desugaring would write through an
/// old reference and would rebind the source local instead of making the target join its
/// reference set. Reject those shapes instead of silently producing different PHP semantics.
fn unsupported_reference_assignment_target(target: &Expr) -> Option<&'static str> {
    match &target.kind {
        ExprKind::DynamicPropertyAccess { .. } => Some(
            "Reference assignment to a dynamic property is not supported; use `$value =& $object->property` to alias the property",
        ),
        ExprKind::ArrayAccess { array, .. } => match &array.kind {
            ExprKind::Variable(name) if name == "GLOBALS" => {
                Some("Reference assignment to a $GLOBALS element is not supported")
            }
            ExprKind::Variable(_) => None,
            ExprKind::ArrayAccess { .. } => {
                // A multi-dimension chain rooted in a plain local never reaches this
                // diagnostic (it is desugared first); name the root the chain actually has.
                let mut root = array.as_ref();
                while let ExprKind::ArrayAccess { array: inner, .. } = &root.kind {
                    root = inner.as_ref();
                }
                match &root.kind {
                    ExprKind::Variable(name) if name == "GLOBALS" => {
                        Some("Reference assignment to a $GLOBALS element is not supported")
                    }
                    ExprKind::PropertyAccess { .. }
                    | ExprKind::DynamicPropertyAccess { .. }
                    | ExprKind::StaticPropertyAccess { .. } => {
                        Some("Reference assignment to a property array element is not supported")
                    }
                    _ => Some("Reference assignment to an array element requires a variable array"),
                }
            }
            ExprKind::PropertyAccess { .. }
            | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. } => {
                Some("Reference assignment to a property array element is not supported")
            }
            _ => Some("Reference assignment to an array element requires a variable array"),
        },
        _ => Some("Reference assignment is only supported for a variable's array element"),
    }
}

/// Lowers a compound postfix assignment (e.g., `+=`, `-=`) on a non-replayable l-value
/// by extracting sub-expressions into temporary variables so each is evaluated exactly once.
/// Builds a `Synthetic` statement containing the temporaries followed by the final assignment.
#[allow(unreachable_code)]
fn lower_effectful_postfix_assignment(
    lhs_expr: Expr,
    op: AssignmentOperator,
    rhs: Expr,
    span: Span,
) -> Result<Stmt, CompileError> {
    if validation_only() {
        return Ok(Stmt::new(StmtKind::ExprStmt(Expr::new(ExprKind::Null, span)), span));
    }
    let mut lowerer = EffectfulTargetLowerer::new(span);
    let lowered = match lhs_expr.kind {
        ExprKind::ArrayAccess { array, index } => match array.kind {
            ExprKind::Variable(array) => {
                let index = lowerer.stabilize(*index);
                let target = Expr::new(
                    ExprKind::ArrayAccess {
                        array: Box::new(Expr::new(ExprKind::Variable(array.clone()), span)),
                        index: Box::new(index.clone()),
                    },
                    span,
                );
                let value = assignment_value(target, op, rhs, span);
                StmtKind::ArrayAssign {
                    array,
                    index,
                    value,
                }
            }
            ExprKind::PropertyAccess { object, property } => {
                let object = Box::new(lowerer.stabilize(*object));
                let index = lowerer.stabilize(*index);
                let target = Expr::new(
                    ExprKind::ArrayAccess {
                        array: Box::new(Expr::new(
                            ExprKind::PropertyAccess {
                                object: object.clone(),
                                property: property.clone(),
                            },
                            span,
                        )),
                        index: Box::new(index.clone()),
                    },
                    span,
                );
                let value = assignment_value(target, op, rhs, span);
                StmtKind::PropertyArrayAssign {
                    object,
                    property,
                    index,
                    value,
                }
            }
            _ => {
                let target = lowerer.stabilize_array_target(Expr::new(
                    ExprKind::ArrayAccess { array, index },
                    span,
                ));
                let value = assignment_value(target.clone(), op, rhs, span);
                StmtKind::NestedArrayAssign { target, value }
            }
        },
        ExprKind::PropertyAccess { object, property } => {
            let object = Box::new(lowerer.stabilize(*object));
            let target = Expr::new(
                ExprKind::PropertyAccess {
                    object: object.clone(),
                    property: property.clone(),
                },
                span,
            );
            let value = assignment_value(target, op, rhs, span);
            StmtKind::PropertyAssign {
                object,
                property,
                value,
            }
        }
        _ => return Err(CompileError::new(span, "Invalid assignment target")),
    };
    Ok(lowerer.finish(lowered))
}

/// Captures computed roots and keys without reading an indexed property's writable receiver.
fn lower_computed_property_element_update(
    target: Expr, op: AssignmentOperator, rhs: Expr, span: Span,
) -> Result<Stmt, CompileError> {
    let mut lowerer = EffectfulTargetLowerer::new(span);
    lowerer.scoped = true;
    let target = lowerer.stabilize_array_base(target);
    let rhs = if matches!(op, AssignmentOperator::Compound(_))
        && compound_rhs_can_disturb_index(&target, &rhs)
    { lowerer.stabilize_unconditionally(rhs) } else { rhs };
    // This writer lowers one shared key after receiver handoff. A user variable must
    // remain live until then, since a temporary parent's destructor can change it.
    let target = if matches!(&target.kind, ExprKind::ArrayAccess { index, .. }
        if matches!(&index.kind, ExprKind::Variable(name) if !crate::syntax::names::is_generated_local_name(name))) {
        target
    } else { lowerer.snapshot_update_dimension(target) };
    let value = assignment_value(target.clone(), op, rhs, span);
    let statement = assignment_target_store_stmt(target, value, span)?;
    Ok(lowerer.finish(statement))
}

/// Lowers discarded post-increment/decrement to the existing assignment statement forms.
///
/// Statement position discards the operator's value, so prefix `++$obj->n;` lowers through
/// here too. Array-element places retain the shared PHP incdec kernel instead of numeric `+= 1`.
#[allow(unreachable_code)]
pub fn lower_postfix_incdec_assignment(
    lhs_expr: Expr,
    is_increment: bool,
    span: Span,
) -> Result<Stmt, CompileError> {
    if validation_only() {
        return Ok(Stmt::new(StmtKind::ExprStmt(Expr::new(ExprKind::Null, span)), span));
    }
    // `IncDec` captures the place once and runs PHP's `++`/`--` semantics on the captured
    // value. Array elements and CData's `cdata` payload need that kernel (a string CData must
    // string-increment); ordinary property increments keep the compound form, whose lowering
    // already owns the read-modify-write and avoids a source-named capture temp that collides
    // when the same include is spliced twice. A delayed static receiver also keeps the compound
    // form so the shared-receiver expression path below stays valid.
    let delayed_static_property = matches!(
        &lhs_expr.kind,
        ExprKind::PropertyAccess { object, .. } | ExprKind::DynamicPropertyAccess { object, .. }
            if has_delayed_static_receiver(object)
    );
    // Internal preludes are written with the compound shape their builders emit.
    let internal_source =
        crate::syntax::source::current_parse_mode() == crate::syntax::source::SourceMode::Internal;
    let op = if delayed_static_property || internal_source {
        if is_increment {
            AssignmentOperator::Compound(BinOp::Add)
        } else {
            AssignmentOperator::Compound(BinOp::Sub)
        }
    } else {
        AssignmentOperator::IncDec(is_increment)
    };
    let one = Expr::new(ExprKind::IntLiteral(1), span);

    if matches!(lhs_expr.kind, ExprKind::ArrayAccess { .. })
        && computed_receiver_property_target(&lhs_expr)
    {
        return lower_computed_property_element_update(lhs_expr, op, one, span);
    }

    if computed_storage_property_target(&lhs_expr)
        || (matches!(lhs_expr.kind, ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. })
            && computed_receiver_property_target(&lhs_expr)) {
        if let Some(expression) = crate::syntax::parser::expr::desugar_scoped_lvalue_incdec(
            lhs_expr.clone(), is_increment, false, span,
        ) {
            return Ok(Stmt::new(StmtKind::ExprStmt(expression), span));
        }
    }

    if matches!(&lhs_expr.kind,
        ExprKind::PropertyAccess { object, .. } | ExprKind::DynamicPropertyAccess { object, .. }
            if has_delayed_static_receiver(object))
    {
        // The expression path shares one static receiver between the read and write,
        // including property hooks whose syntactically replayable reads return fresh objects.
        let AssignmentOperator::Compound(op) = op else { unreachable!("incdec is a compound update"); };
        let expression = crate::syntax::parser::expr::compound_assignment_expression(lhs_expr, op, one, span);
        return Ok(Stmt::new(StmtKind::ExprStmt(expression), span));
    }

    if !can_replay_assignment_target(&lhs_expr) {
        if matches!(&lhs_expr.kind, ExprKind::ArrayAccess { array, .. }
            if matches!(array.kind, ExprKind::StaticPropertyAccess { .. }))
        {
            return lower_effectful_static_assignment(lhs_expr, op, one, span);
        }
        return lower_effectful_postfix_assignment(lhs_expr, op, one, span);
    }

    let mut lowerer = EffectfulTargetLowerer::new(span);
    let lhs_expr = lowerer.snapshot_update_dimension(lhs_expr);
    let value = assignment_value(lhs_expr.clone(), op, one, span);
    let kind = match lhs_expr.kind {
        ExprKind::ArrayAccess { array, index } => match array.kind {
            ExprKind::Variable(array) => StmtKind::ArrayAssign {
                array,
                index: *index,
                value,
            },
            ExprKind::PropertyAccess { object, property } => StmtKind::PropertyArrayAssign {
                object,
                property,
                index: *index,
                value,
            },
            ExprKind::StaticPropertyAccess { receiver, property } => {
                StmtKind::StaticPropertyArrayAssign {
                    receiver,
                    property,
                    index: *index,
                    value,
                }
            },
            _ => StmtKind::NestedArrayAssign {
                target: Expr::new(ExprKind::ArrayAccess { array, index }, span),
                value,
            },
        },
        ExprKind::PropertyAccess { object, property } => StmtKind::PropertyAssign {
            object,
            property,
            value,
        },
        ExprKind::StaticPropertyAccess { receiver, property } => {
            StmtKind::StaticPropertyAssign {
                receiver,
                property,
                value,
            }
        }
        _ => return Err(CompileError::new(span, "Invalid increment target")),
    };

    Ok(lowerer.finish_if_used(kind, span))
}

/// Lowers a compound static property assignment where the target cannot be replayed safely.
/// Temporaries are created for any sub-expression that could produce observable side effects
/// (e.g., method calls on the object or array accesses). Returns a `Synthetic` statement.
#[allow(unreachable_code)]
fn lower_effectful_static_assignment(
    lhs_expr: Expr,
    op: AssignmentOperator,
    rhs: Expr,
    span: Span,
) -> Result<Stmt, CompileError> {
    if validation_only() {
        return Ok(Stmt::new(StmtKind::ExprStmt(Expr::new(ExprKind::Null, span)), span));
    }
    let mut lowerer = EffectfulTargetLowerer::new(span);
    let lowered = match lhs_expr.kind {
        ExprKind::ArrayAccess { array, index } => match array.kind {
            ExprKind::StaticPropertyAccess { receiver, property } => {
                let index = lowerer.stabilize(*index);
                let target = Expr::new(
                    ExprKind::ArrayAccess {
                        array: Box::new(Expr::new(
                            ExprKind::StaticPropertyAccess {
                                receiver: receiver.clone(),
                                property: property.clone(),
                            },
                            span,
                        )),
                        index: Box::new(index.clone()),
                    },
                    span,
                );
                let value = assignment_value(target, op, rhs, span);
                StmtKind::StaticPropertyArrayAssign {
                    receiver,
                    property,
                    index,
                    value,
                }
            }
            _ => {
                let target = lowerer.stabilize_array_target(Expr::new(
                    ExprKind::ArrayAccess { array, index },
                    span,
                ));
                let value = assignment_value(target.clone(), op, rhs, span);
                StmtKind::NestedArrayAssign { target, value }
            }
        },
        ExprKind::StaticPropertyAccess { receiver, property } => {
            let target = Expr::new(
                ExprKind::StaticPropertyAccess {
                    receiver: receiver.clone(),
                    property: property.clone(),
                },
                span,
            );
            let value = assignment_value(target, op, rhs, span);
            StmtKind::StaticPropertyAssign {
                receiver,
                property,
                value,
            }
        }
        _ => return Err(CompileError::new(span, "Invalid assignment target")),
    };
    Ok(lowerer.finish(lowered))
}

/// Helper that rewrites complex l-value targets into sequences of temporary-variable
/// assignments so that source evaluation order is preserved and side effects are not duplicated.
struct EffectfulTargetLowerer {
    span: Span,
    scoped: bool,
    next_temp: usize,
    stmts: Vec<Stmt>,
    /// Whether a subscript key that reads an array element is moved into a temporary although
    /// it is replay-safe as a value: its missing-key warning is not.
    hoist_element_read_keys: bool,
}

impl EffectfulTargetLowerer {
    /// Initializes the lowerer with the source span used for all synthesized statements
    /// and temporary variable names.
    fn new(span: Span) -> Self {
        Self {
            span,
            scoped: false,
            next_temp: 0,
            stmts: Vec::new(),
            hoist_element_read_keys: false,
        }
    }

    /// If `expr` is replay-safe, returns it unchanged. Otherwise, emits an `Assign`
    /// statement to a uniquely-named temporary and returns a `Variable` reference to it.
    /// Increments `next_temp` to keep temporary names unique across the same statement.
    fn stabilize(&mut self, expr: Expr) -> Expr {
        if can_replay_assignment_target(&expr) {
            return expr;
        }
        let name = self.next_temp_name();
        self.stmts.push(Stmt::new(
            StmtKind::Assign {
                name: name.clone(),
                value: expr,
            },
            self.span,
        ));
        Expr::new(ExprKind::Variable(name), self.span)
    }

    /// Captures a mutable index once for both halves of an update.
    ///
    /// Covers one dimension of a local, property, or static-property array: the read reports a
    /// float key's conversion, and the write must land on that same key even when a diagnostic
    /// handler reassigns the index variable in between.
    fn snapshot_update_dimension(&mut self, target: Expr) -> Expr {
        let span = target.span;
        match target.kind {
            ExprKind::ArrayAccess { array, index }
                if update_dimension_base_is_snapshotted(&array) =>
            {
                let index = if update_index_needs_snapshot(&index) {
                    self.stabilize_unconditionally(*index)
                } else {
                    *index
                };
                Expr::new(ExprKind::ArrayAccess {
                    array,
                    index: Box::new(index),
                }, span)
            }
            kind => Expr::new(kind, span),
        }
    }

    /// Returns a unique synthetic temporary name for this lowered statement.
    fn next_temp_name(&mut self) -> String {
        let name = crate::syntax::names::generated_local_name(&format!(
            "{}{}_{}_{}",
            if self.scoped { crate::syntax::parser::ast::SCOPED_WRITE_TEMP_PREFIX } else { "__elephc_compound_" },
            self.span.line, self.span.col, self.next_temp
        ));
        self.next_temp += 1;
        name
    }

    /// Mints the temporary that holds the bucket of a nested append, under its own reserved
    /// prefix.
    ///
    /// The prefix is what lets IR lowering recognize a nested-append `Synthetic` group and
    /// lower it as a fused, in-place append instead of the read/copy/write-back it desugars
    /// to here. `next_temp_name`'s prefix is shared with the `.=` / `+=` desugars, which emit
    /// the same statement shapes, so it cannot serve as that signal. PHP source cannot forge
    /// either lock: the name carries `crate::syntax::names::GENERATED_LOCAL_MARKER`, whose `#` is not a
    /// legal PHP identifier character, and `StmtKind::Synthetic` has no surface syntax.
    fn next_nested_append_temp_name(&mut self) -> String {
        let name = crate::syntax::names::generated_local_name(&format!(
            "{}{}_{}_{}",
            NESTED_APPEND_TEMP_PREFIX, self.span.line, self.span.col, self.next_temp
        ));
        self.next_temp += 1;
        name
    }

    /// Stabilizes a subscript key: as `stabilize` does, and also unconditionally when the lowerer
    /// hoists element-read keys and this key reads an array element.
    fn stabilize_key(&mut self, index: Expr) -> Expr {
        if self.hoist_element_read_keys && reads_array_element(&index) {
            return self.stabilize_unconditionally(index);
        }
        self.stabilize(index)
    }

    /// Stabilizes an array-access target, recursively stabilizing both the array base
    /// and the index. For simple array bases (Variable, This, StaticPropertyAccess),
    /// the array base is kept as-is; deeper bases are stabilized via `stabilize_array_base`.
    fn stabilize_array_target(&mut self, expr: Expr) -> Expr {
        let span = expr.span;
        match expr.kind {
            ExprKind::ArrayAccess { array, index } => Expr::new(
                ExprKind::ArrayAccess {
                    array: Box::new(self.stabilize_array_base(*array)),
                    index: Box::new(self.stabilize_key(*index)),
                },
                span,
            ),
            _ => self.stabilize(expr),
        }
    }

    /// Stabilizes the base of a nested array access chain. Recursively processes
    /// `ArrayAccess`, `PropertyAccess`, and `DynamicPropertyAccess` chains; captures indices before
    /// a later effectful dimension can change their inputs. Bare variables retain
    /// PHP's deferred store-time lookup instead of becoming eager expression reads.
    fn stabilize_array_base(&mut self, expr: Expr) -> Expr {
        let span = expr.span;
        match expr.kind {
            ExprKind::ArrayAccess { array, index } => {
                let array = Box::new(self.stabilize_array_base(*array));
                let index = if update_index_needs_snapshot(&index)
                    && !matches!(index.kind, ExprKind::Variable(_))
                {
                    self.stabilize_unconditionally(*index)
                } else {
                    self.stabilize_key(*index)
                };
                Expr::new(ExprKind::ArrayAccess { array, index: Box::new(index) }, span)
            }
            ExprKind::PropertyAccess { object, property } => Expr::new(
                ExprKind::PropertyAccess {
                    object: Box::new(self.stabilize_array_base(*object)),
                    property,
                },
                span,
            ),
            ExprKind::DynamicPropertyAccess { object, property } => Expr::new(
                ExprKind::DynamicPropertyAccess {
                    object: Box::new(self.stabilize_array_base(*object)),
                    property: Box::new(self.stabilize(*property)),
                },
                span,
            ),
            ExprKind::Variable(_) | ExprKind::This | ExprKind::StaticPropertyAccess { .. } => expr,
            _ => self.stabilize(expr),
        }
    }

    /// Appends `final_stmt` as the last statement and wraps the entire sequence
    /// in a `Synthetic` statement node returned as a single `Stmt`.
    fn finish(mut self, final_stmt: StmtKind) -> Stmt {
        self.stmts.push(Stmt::new(final_stmt, self.span));
        Stmt::new(StmtKind::Synthetic(self.stmts), self.span)
    }

    /// Returns `final_stmt` unwrapped when nothing was hoisted, so a caller that only
    /// SOMETIMES needs a temporary does not wrap every other statement in a `Synthetic`
    /// group it has no use for.
    fn finish_if_used(self, final_stmt: StmtKind, span: Span) -> Stmt {
        if self.stmts.is_empty() {
            return Stmt::new(final_stmt, span);
        }
        self.finish(final_stmt)
    }

    /// Emits `expr` into a fresh temporary and returns a reference to it, even when the
    /// expression is replay-safe. `stabilize` exists to make an effectful expression
    /// evaluate ONCE; this exists to make it evaluate EARLY.
    fn stabilize_unconditionally(&mut self, expr: Expr) -> Expr {
        let name = self.next_temp_name();
        self.stmts.push(Stmt::new(
            StmtKind::Assign {
                name: name.clone(),
                value: expr,
            },
            self.span,
        ));
        Expr::new(ExprKind::Variable(name), self.span)
    }
}
