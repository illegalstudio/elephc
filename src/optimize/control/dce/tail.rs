//! Purpose:
//! Handles DCE tail cases.
//! Preserves observable effects while removing unreachable tails, redundant branches, or dead writes.
//!
//! Called from:
//! - `crate::optimize::control::dce`
//!
//! Key details:
//! - The pass must remain conservative around throws, finally blocks, switch fallthrough, method calls, and variable writes.

use super::*;
use super::ifs::dce_if_stmt;
use super::state::GuardState;
use super::switches::dce_switch_stmt_with_tail;
use super::tries::dce_try_stmt_with_tail;
use crate::termination::block_may_break_current_loop;

/// Appends `tail` statements to `body` only when `body` can reach the following statement
/// (i.e., when it falls through). If `body` terminates (break/return/throw/exit), the tail is
/// discarded to avoid creating unreachable code.
pub(super) fn append_tail_to_fallthrough_path(mut body: Vec<Stmt>, tail: Vec<Stmt>) -> Vec<Stmt> {
    if block_reaches_following_stmt(&body) {
        body.extend(tail);
    }
    body
}

/// Dispatches a statement to the appropriate DCE handler, threading `tail` statements through
/// control-flow paths that sink to the tail position. Handles If, IfDef, Switch, and Try by
/// recursively passing tail into branches that reach the tail sink; all other statements are
/// processed with `dce_stmt_with_guards` and extended with the tail only when they fall through.
pub(super) fn dce_stmt_with_tail(stmt: Stmt, tail: Vec<Stmt>, guards: &GuardState) -> Vec<Stmt> {
    let span = stmt.span;
    match stmt.kind {
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            let reachability = analyze_if_tail_paths(&then_body, &elseif_clauses, &else_body);
            let then_body = if reachability.then_sinks_tail {
                append_tail_to_fallthrough_path(then_body, tail.clone())
            } else {
                then_body
            };
            let elseif_clauses: Vec<_> = elseif_clauses
                .into_iter()
                .zip(reachability.elseif_sinks_tail)
                .map(|((condition, body), sinks_tail)| {
                    let body = if sinks_tail {
                        append_tail_to_fallthrough_path(body, tail.clone())
                    } else {
                        body
                    };
                    (condition, body)
                })
                .collect();
            let else_body = match else_body {
                Some(body) if reachability.else_sinks_tail => Some(append_tail_to_fallthrough_path(body, tail)),
                Some(body) => Some(body),
                None if reachability.implicit_else_sinks_tail => Some(tail),
                None => None,
            };
            dce_if_stmt(condition, then_body, elseif_clauses, else_body, span, guards)
        }
        StmtKind::IfDef {
            symbol,
            then_body,
            else_body,
        } => {
            let reachability = analyze_ifdef_tail_paths(&then_body, &else_body);
            let then_body = if reachability.then_sinks_tail {
                append_tail_to_fallthrough_path(then_body, tail.clone())
            } else {
                then_body
            };
            let else_body = match else_body {
                Some(body) if reachability.else_sinks_tail => Some(append_tail_to_fallthrough_path(body, tail)),
                Some(body) => Some(body),
                None if reachability.implicit_else_sinks_tail => Some(tail),
                None => None,
            };
            dce_stmt_with_guards(Stmt::new(
                StmtKind::IfDef {
                    symbol,
                    then_body,
                    else_body,
                },
                span,
            ), guards)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => dce_switch_stmt_with_tail(subject, cases, default, tail, span, guards),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => dce_try_stmt_with_tail(try_body, catches, finally_body, tail, span, guards),
        _ => {
            let mut stmts = dce_stmt_with_guards(stmt, guards);
            if stmts
                .last()
                .is_some_and(|stmt| matches!(stmt_terminal_effect(stmt), TerminalEffect::FallsThrough))
            {
                stmts.extend(dce_block_with_guards(tail, guards.clone()));
            }
            stmts
        }
    }
}

/// Returns whether [`sink_tail_into_breaks`] would copy the tail before every `break` in `body`
/// that leaves the enclosing `switch`.
///
/// It only rewrites a `break` that ends the body, or that ends a branch of an `if` / `ifdef`
/// ending the body. One anywhere else (`if ($c) { break; } echo 1; break;`) leaves the switch
/// without running the sunk tail. A `break` inside a `try` is not rewritten either: there the tail
/// would run before the `finally` body, and its exceptions would reach the wrong `catch`.
pub(super) fn every_break_can_take_tail(body: &[Stmt]) -> bool {
    let Some((last, before)) = body.split_last() else {
        return true;
    };
    if block_may_break_current_loop(before) {
        return false;
    }
    match &last.kind {
        StmtKind::Break(1) => true,
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            every_break_can_take_tail(then_body)
                && elseif_clauses.iter().all(|(_, body)| every_break_can_take_tail(body))
                && else_body.as_deref().is_none_or(every_break_can_take_tail)
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            every_break_can_take_tail(then_body)
                && else_body.as_deref().is_none_or(every_break_can_take_tail)
        }
        _ => !block_may_break_current_loop(std::slice::from_ref(last)),
    }
}

/// Copies `tail` before each `break` that ends `body` or a branch of an `if` / `ifdef` ending it.
///
/// The caller checks [`every_break_can_take_tail`] first. The `break` is kept unless the tail
/// itself never reaches it.
pub(super) fn sink_tail_into_breaks(mut body: Vec<Stmt>, tail: &[Stmt]) -> Vec<Stmt> {
    let Some(mut last) = body.pop() else {
        return body;
    };
    let sink = |branch: &mut Vec<Stmt>| {
        *branch = sink_tail_into_breaks(std::mem::take(branch), tail);
    };
    match &mut last.kind {
        StmtKind::Break(1) => {
            body.extend_from_slice(tail);
            if !block_reaches_following_stmt(tail) {
                return body;
            }
        }
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            sink(then_body);
            elseif_clauses.iter_mut().for_each(|(_, body)| sink(body));
            else_body.iter_mut().for_each(sink);
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            sink(then_body);
            else_body.iter_mut().for_each(sink);
        }
        _ => {}
    }
    body.push(last);
    body
}
