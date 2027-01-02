//! Purpose:
//! Handles DCE tries cases.
//! Preserves observable effects while removing unreachable tails, redundant branches, or dead writes.
//!
//! Called from:
//! - `crate::optimize::control::dce`
//!
//! Key details:
//! - The pass must remain conservative around throws, finally blocks, switch fallthrough, method calls, and variable writes.

use super::*;
use super::guards::clear_guards_for_name;
use super::state::GuardState;
use super::tail::append_tail_to_fallthrough_path;
use super::writes::{invalidated_guards_for_finally_paths, invalidated_guards_for_throw_paths};
use crate::optimize::exception_flow::{active_catch_reachability, with_caught_throw_binding};

/// Applies DCE to a `try` statement, processing try-body, catch clauses, and finally-body
/// with appropriate guard state.
///
/// Guard state is propagated into each block; catch blocks additionally clear guards for
/// the caught exception variable since it is only bound if the catch is entered. Catch clauses
/// are normalized and pruned when the try-body cannot throw. Returns the try statement with
/// dead code removed, or a simplified structure when catches/finally are redundant.
pub(super) fn dce_try_stmt(
    try_body: Vec<Stmt>,
    catches: Vec<crate::parser::ast::CatchClause>,
    finally_body: Option<Vec<Stmt>>,
    span: crate::span::Span,
    guards: &GuardState,
) -> Vec<Stmt> {
    let try_body = dce_block_with_guards(try_body, guards.clone());
    let catch_reachability = active_catch_reachability(&try_body, &catches);
    let catches: Vec<_> = catches
        .into_iter()
        .zip(catch_reachability)
        .filter_map(|(catch, reachability)| {
            if !reachability.is_reachable() {
                return None;
            }
            let mut body_guards = invalidated_guards_for_throw_paths(
                guards,
                &try_body,
                Some(&reachability.incoming),
            );
            if let Some(variable) = catch.variable.as_deref() {
                clear_guards_for_name(&mut body_guards, variable);
            }
            let variable = catch.variable.clone();
            let body = with_caught_throw_binding(
                variable.as_deref(),
                &reachability.incoming,
                || dce_block_with_guards(catch.body, body_guards),
            );
            Some(crate::parser::ast::CatchClause {
                exception_type_args: catch.exception_type_args,
                exception_types: catch.exception_types,
                variable,
                body,
            })
        })
        .collect();
    let catches =
        normalize_catch_clauses(drop_shadowed_catch_clauses(normalize_catch_clauses(catches)));
    let finally_guards = invalidated_guards_for_finally_paths(guards, &try_body, &catches);
    let finally_body =
        normalize_optional_block(finally_body.map(|body| dce_block_with_guards(body, finally_guards)));

    if try_body.is_empty() {
        return finally_body.unwrap_or_default();
    }

    if catches.is_empty() && finally_body.is_none() {
        return try_body;
    }

    if catches.is_empty() {
        if let Some(finally_body) = finally_body {
            if !block_may_throw(&try_body)
                && matches!(block_terminal_effect(&try_body), TerminalEffect::FallsThrough)
                && !block_has_early_exit(&try_body, 0)
            {
                let mut stmts = try_body;
                stmts.extend(finally_body);
                return stmts;
            }

            return vec![Stmt::new(
                StmtKind::Try {
                    try_body,
                    catches: Vec::new(),
                    finally_body: Some(finally_body),
                },
                span,
            )];
        }
    }

    vec![Stmt::new(
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        },
        span,
    )]
}

/// Applies DCE to a `try` statement with a tail: statements that follow the try in the same block.
///
/// The tail is appended to all fallthrough paths from the try/catch/finally structure when
/// safe: when there is no finally and the tail does not enter a try body whose catches could
/// intercept its exceptions, or when the tail can legally sink into a finally block (only
/// possible without catches, so an exception from the tail still propagates outward).
/// When the tail cannot be merged, it is emitted after the try statement only if the try
/// falls through. Delegates to `dce_try_stmt` when the tail is empty.
pub(super) fn dce_try_stmt_with_tail(
    try_body: Vec<Stmt>,
    catches: Vec<crate::parser::ast::CatchClause>,
    finally_body: Option<Vec<Stmt>>,
    tail: Vec<Stmt>,
    span: crate::span::Span,
    guards: &GuardState,
) -> Vec<Stmt> {
    let try_body = dce_block_with_guards(try_body, guards.clone());
    let catch_reachability = active_catch_reachability(&try_body, &catches);
    let catches: Vec<_> = catches
        .into_iter()
        .zip(catch_reachability)
        .filter_map(|(catch, reachability)| {
            if !reachability.is_reachable() {
                return None;
            }
            let mut body_guards = invalidated_guards_for_throw_paths(
                guards,
                &try_body,
                Some(&reachability.incoming),
            );
            if let Some(variable) = catch.variable.as_deref() {
                clear_guards_for_name(&mut body_guards, variable);
            }
            let variable = catch.variable.clone();
            let body = with_caught_throw_binding(
                variable.as_deref(),
                &reachability.incoming,
                || dce_block_with_guards(catch.body, body_guards),
            );
            Some(crate::parser::ast::CatchClause {
                exception_type_args: catch.exception_type_args,
                exception_types: catch.exception_types,
                variable,
                body,
            })
        })
        .collect();
    let catches =
        normalize_catch_clauses(drop_shadowed_catch_clauses(normalize_catch_clauses(catches)));
    let finally_guards = invalidated_guards_for_finally_paths(guards, &try_body, &catches);
    let finally_body =
        normalize_optional_block(finally_body.map(|body| dce_block_with_guards(body, finally_guards)));
    let tail = dce_block_with_guards(tail, guards.clone());

    if tail.is_empty() {
        return dce_try_stmt(try_body, catches, finally_body, span, guards);
    }

    let reachability = analyze_try_tail_paths(&try_body, &catches, &finally_body);

    if finally_body.is_none() {
        let try_falls_through = matches!(reachability.try_tail_path, TailPathKind::FallsThrough);
        let catch_fallthrough_count = reachability
            .catch_tail_paths
            .iter()
            .filter(|path| matches!(path, TailPathKind::FallsThrough))
            .count();
        let fallthrough_paths = usize::from(try_falls_through) + catch_fallthrough_count;
        // Sink the tail into the try/catch fall-through paths only when exactly one path
        // falls through. Sinking clones the tail into every fall-through path, so when
        // multiple paths fall through (for example an empty catch body alongside a
        // fall-through try body) the cloning compounds exponentially for sequential
        // try/catches whose tails themselves contain try/catches. With multiple
        // fall-through paths the tail is kept as a sibling after the try instead, which
        // the EIR lowering lowers into a single shared after-block (one copy, linear).
        //
        // The try body only takes a tail that cannot throw: these catches do not guard the
        // statements after the try, so a throwing tail would be routed to the wrong handler.
        // A catch body is outside that protection and takes any tail.
        if fallthrough_paths == 1 && !(try_falls_through && block_may_throw(&tail)) {
            let try_body = append_tail_to_fallthrough_path(try_body, tail.clone());
            let catches = catches
                .into_iter()
                .zip(reachability.catch_tail_paths)
                .map(|catch| crate::parser::ast::CatchClause {
                    body: if matches!(catch.1, TailPathKind::FallsThrough) {
                        append_tail_to_fallthrough_path(catch.0.body, tail.clone())
                    } else {
                        catch.0.body
                    },
                    ..catch.0
                })
                .collect();
            return dce_try_stmt(try_body, catches, finally_body, span, guards);
        }
    }

    if reachability.can_sink_into_finally {
        let finally_body =
            normalize_optional_block(finally_body.map(|body| append_tail_to_fallthrough_path(body, tail)));
        return dce_try_stmt(try_body, catches, finally_body, span, guards);
    }

    let mut stmts = dce_try_stmt(try_body, catches, finally_body, span, guards);
    if stmts
        .last()
        .is_some_and(|stmt| matches!(stmt_terminal_effect(stmt), TerminalEffect::FallsThrough))
    {
        stmts.extend(tail);
    }
    stmts
}
