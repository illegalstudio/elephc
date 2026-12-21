//! Purpose:
//! Implements optimizer control-flow if chain logic.
//! Supports normalization, reachability, path analysis, and structural rewrites used by pruning and DCE.
//!
//! Called from:
//! - `crate::optimize::control`
//!
//! Key details:
//! - Control-flow helpers must treat terminal effects, switch fallthrough, and exception paths conservatively.

use super::*;

/// Prunes an if/elseif/else chain by evaluating known condition values.
///
/// Takes the condition, then body, elseif clauses, and optional else body.
/// Returns a pruned vector of statements:
///
/// - If the condition is statically truthy, returns the pruned then body.
/// - If the condition is statically falsy, delegates to `prune_else_if_chain`.
/// - If the condition is dynamic:
///   - If the then body is empty and there is a fallback chain, inverts the
///     condition and emits the fallback chain wrapped in a single `if`.
///   - If the then body equals the canonical else body, emits the condition
///     as an effect followed by the then body.
///   - Otherwise emits a normalized `if` statement with the pruned bodies.
///
/// Takes ownership of all inputs. Preserves any terminal effects, switch
/// fallthrough, and exception paths by delegating to `prune_block` and
/// `expr_to_effect_stmt` rather than discarding them.
pub(crate) fn prune_if_chain(
    condition: Expr,
    then_body: Vec<Stmt>,
    elseif_clauses: Vec<(Expr, Vec<Stmt>)>,
    else_body: Option<Vec<Stmt>>,
) -> Vec<Stmt> {
    let condition = prune_expr(condition);
    match scalar_value(&condition).and_then(|value| value.diagnostic_free_truthiness()) {
        Some(true) => prune_block(then_body),
        Some(false) => prune_else_if_chain(elseif_clauses, else_body),
        None => {
            let span = condition.span;
            let then_body = prune_block(then_body);
            let (kept_elseifs, kept_else) = prune_remaining_elseif_chain(elseif_clauses, else_body);
            let kept_else = normalize_optional_block(kept_else);

            if then_body.is_empty() && kept_elseifs.is_empty() && kept_else.is_none() {
                return condition_to_effect_stmt(condition);
            }

            if then_body.is_empty() {
                let fallback_body =
                    build_if_chain_body(kept_elseifs.clone(), kept_else.clone());
                if !fallback_body.is_empty() {
                    return vec![build_if_stmt(
                        invert_condition(condition),
                        fallback_body,
                        Vec::new(),
                        None,
                        span,
                    )];
                }
            }

            let canonical_else_body =
                normalize_optional_block(Some(build_if_chain_body(kept_elseifs, kept_else)));

            if canonical_else_body.as_ref() == Some(&then_body) {
                let mut stmts = condition_to_effect_stmt(condition);
                stmts.extend(then_body);
                return stmts;
            }

            let (condition, then_body, canonical_else_body) =
                canonicalize_negated_branches(condition, then_body, canonical_else_body);

            vec![build_if_stmt(
                condition,
                then_body,
                Vec::new(),
                canonical_else_body,
                span,
            )]
        }
    }
}

/// Rewrites `if (!c) { A } else { B }` into `if (c) { B } else { A }` so two-way branches test
/// the positive condition. The swap is skipped when the `else` body is a lone `if`, because that
/// is the canonical nested form of an `elseif` chain and the chain merges in `build_if_stmt`
/// key on it. Both bodies are already normalized, so no re-pruning is needed.
fn canonicalize_negated_branches(
    condition: Expr,
    then_body: Vec<Stmt>,
    else_body: Option<Vec<Stmt>>,
) -> (Expr, Vec<Stmt>, Option<Vec<Stmt>>) {
    let Some(else_body) = else_body else {
        return (condition, then_body, None);
    };
    let else_is_chain = matches!(else_body.as_slice(), [Stmt { kind: StmtKind::If { .. }, .. }]);
    match condition.kind {
        ExprKind::Not(inner) if !else_is_chain && !then_body.is_empty() => {
            (*inner, else_body, Some(then_body))
        }
        kind => (Expr::new(kind, condition.span), then_body, Some(else_body)),
    }
}

/// Prunes an elseif/else chain when the parent condition is known false.
///
/// Iterates clauses in order. When a clause condition is statically truthy,
/// returns the pruned body immediately (short-circuit). When falsy, skips it
/// and continues. When dynamic, emits a normalized `if` for that clause with
/// the remaining chain as its canonical else body.
///
/// If no clause is truthy, returns the pruned else body or empty vec.
/// Takes ownership of all inputs.
pub(crate) fn prune_else_if_chain(
    elseif_clauses: Vec<(Expr, Vec<Stmt>)>,
    else_body: Option<Vec<Stmt>>,
) -> Vec<Stmt> {
    let mut clauses = elseif_clauses.into_iter();
    while let Some((condition, body)) = clauses.next() {
        let condition = prune_expr(condition);
        match scalar_value(&condition).and_then(|value| value.diagnostic_free_truthiness()) {
            Some(true) => return prune_block(body),
            Some(false) => continue,
            None => {
                let span = condition.span;
                let remaining: Vec<_> = clauses.collect();
                let (kept_elseifs, kept_else) = prune_remaining_elseif_chain(remaining, else_body);
                let canonical_else_body =
                    normalize_optional_block(Some(build_if_chain_body(kept_elseifs, kept_else)));
                return vec![build_if_stmt(
                    condition,
                    prune_block(body),
                    Vec::new(),
                    canonical_else_body,
                    span,
                )];
            }
        }
    }
    else_body.map(prune_block).unwrap_or_default()
}

/// Filters an elseif/else chain, dropping statically-false conditions.
///
/// Iterates clauses in order. Truthy conditions stop the walk and include the
/// pruned body in the returned else body. Falsy conditions are dropped.
/// Dynamic conditions are retained with their pruned bodies. The else body is
/// pruned and wrapped in `normalize_optional_block` in all cases.
///
/// Returns the kept dynamic clauses paired with the final else body option.
pub(crate) fn prune_remaining_elseif_chain(
    elseif_clauses: Vec<(Expr, Vec<Stmt>)>,
    else_body: Option<Vec<Stmt>>,
) -> (Vec<(Expr, Vec<Stmt>)>, Option<Vec<Stmt>>) {
    let mut kept = Vec::new();
    for (condition, body) in elseif_clauses {
        let condition = prune_expr(condition);
        match scalar_value(&condition).and_then(|value| value.diagnostic_free_truthiness()) {
            Some(true) => return (kept, Some(prune_block(body))),
            Some(false) => {}
            None => kept.push((condition, prune_block(body))),
        }
    }
    (kept, normalize_optional_block(else_body.map(prune_block)))
}
