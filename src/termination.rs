//! Purpose:
//! Analyzes whether statements and blocks guarantee function exit or other terminal control flow.
//! Supports parser/type-checker reasoning about returns, throws, breaks, continues, and infinite loops.
//!
//! Called from:
//! - `crate::types` and other frontend passes that need conservative control-flow facts.
//!
//! Key details:
//! - Results are conservative because silent false positives can cause missing return or reachability bugs.

use crate::parser::ast::{CatchClause, Expr, Stmt, StmtKind};

/// Terminal effect of a statement for control flow analysis.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TerminalEffect {
    FallsThrough,
    Breaks,
    ExitsCurrentBlock,
    TerminatesMixed,
}

/// Checks if a statement guarantees termination (return, throw, etc).
pub(crate) fn stmt_guarantees_termination(stmt: &Stmt) -> bool {
    !matches!(stmt_terminal_effect(stmt), TerminalEffect::FallsThrough)
}

/// Checks if a block guarantees function exit, including caller-known diverging expressions.
///
/// Unlike [`block_terminal_effect_with_divergence`], this analysis does not treat `break` or
/// `continue` as function exits. The callback only enriches expression statements whose semantic
/// return type is known by the caller, such as user functions declared `never`.
pub(crate) fn block_guarantees_function_exit_with_divergence(
    stmts: &[Stmt],
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> bool {
    stmts
        .iter()
        .any(|stmt| stmt_guarantees_function_exit(stmt, additional_expr_diverges))
}

/// Computes the terminal effect of a block of statements.
pub(crate) fn block_terminal_effect(stmts: &[Stmt]) -> TerminalEffect {
    block_terminal_effect_with_divergence(stmts, &|_| false)
}

/// Computes the terminal effect of a block, including caller-known diverging expressions.
///
/// The callback extends the shared syntax-only model for consumers with semantic information
/// unavailable here, such as calls to user functions declared `never`. It is consulted recursively,
/// so nested `if`/`switch`/`try` structures use the same definition of expression divergence.
pub(crate) fn block_terminal_effect_with_divergence(
    stmts: &[Stmt],
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> TerminalEffect {
    stmts
        .iter()
        .map(|stmt| stmt_terminal_effect_with_divergence(stmt, additional_expr_diverges))
        .find(|effect| !matches!(effect, TerminalEffect::FallsThrough))
        .unwrap_or(TerminalEffect::FallsThrough)
}

/// Computes the terminal effect of a single statement.
pub(crate) fn stmt_terminal_effect(stmt: &Stmt) -> TerminalEffect {
    stmt_terminal_effect_with_divergence(stmt, &|_| false)
}

/// Computes one statement's terminal effect with caller-known expression divergence.
fn stmt_terminal_effect_with_divergence(
    stmt: &Stmt,
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> TerminalEffect {
    match &stmt.kind {
        StmtKind::Synthetic(stmts) | StmtKind::NamespaceBlock { body: stmts, .. } => {
            block_terminal_effect_with_divergence(stmts, additional_expr_diverges)
        }
        StmtKind::Return(_) | StmtKind::Throw(_) | StmtKind::Continue(_) => {
            TerminalEffect::ExitsCurrentBlock
        }
        StmtKind::Break(1) => TerminalEffect::Breaks,
        StmtKind::Break(_) => TerminalEffect::ExitsCurrentBlock,
        StmtKind::ExprStmt(expr)
            if expr_guarantees_function_exit(expr) || additional_expr_diverges(expr) =>
        {
            TerminalEffect::ExitsCurrentBlock
        }
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => combine_branch_effects(
            std::iter::once(block_terminal_effect_with_divergence(
                then_body,
                additional_expr_diverges,
            ))
            .chain(elseif_clauses.iter().map(|(_, body)| {
                block_terminal_effect_with_divergence(body, additional_expr_diverges)
            })),
            else_body.as_ref().map(|body| {
                block_terminal_effect_with_divergence(body, additional_expr_diverges)
            }),
        ),
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => combine_branch_effects(
            std::iter::once(block_terminal_effect_with_divergence(
                then_body,
                additional_expr_diverges,
            )),
            else_body.as_ref().map(|body| {
                block_terminal_effect_with_divergence(body, additional_expr_diverges)
            }),
        ),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => try_terminal_effect(
            try_body,
            catches,
            finally_body,
            additional_expr_diverges,
        ),
        StmtKind::Switch { cases, default, .. } => {
            switch_terminal_effect(cases, default, additional_expr_diverges)
        }
        StmtKind::While { condition, body }
            if expr_is_truthy_literal(condition)
                && (block_guarantees_function_exit_with_divergence(
                    body,
                    additional_expr_diverges,
                ) || !block_may_break_current_loop(body)) =>
        {
            TerminalEffect::ExitsCurrentBlock
        }
        StmtKind::DoWhile { condition, body }
            if block_guarantees_function_exit_with_divergence(
                body,
                additional_expr_diverges,
            ) || (expr_is_truthy_literal(condition) && !block_may_break_current_loop(body)) =>
        {
            TerminalEffect::ExitsCurrentBlock
        }
        StmtKind::For {
            condition, body, ..
        } if condition.as_ref().is_none_or(expr_is_truthy_literal)
            && (block_guarantees_function_exit_with_divergence(
                body,
                additional_expr_diverges,
            ) || !block_may_break_current_loop(body)) =>
        {
            TerminalEffect::ExitsCurrentBlock
        }
        _ => TerminalEffect::FallsThrough,
    }
}

/// Returns true if the statement guarantees function exit under the supplied divergence model.
fn stmt_guarantees_function_exit(
    stmt: &Stmt,
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> bool {
    match &stmt.kind {
        StmtKind::Synthetic(stmts) | StmtKind::NamespaceBlock { body: stmts, .. } => {
            block_guarantees_function_exit_with_divergence(stmts, additional_expr_diverges)
        }
        StmtKind::Return(_) | StmtKind::Throw(_) => true,
        StmtKind::ExprStmt(expr) => {
            expr_guarantees_function_exit(expr) || additional_expr_diverges(expr)
        }
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            else_body
                .as_ref()
                .is_some_and(|body| {
                    block_guarantees_function_exit_with_divergence(
                        body,
                        additional_expr_diverges,
                    )
                })
                && block_guarantees_function_exit_with_divergence(
                    then_body,
                    additional_expr_diverges,
                )
                && elseif_clauses.iter().all(|(_, body)| {
                    block_guarantees_function_exit_with_divergence(
                        body,
                        additional_expr_diverges,
                    )
                })
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            block_guarantees_function_exit_with_divergence(
                then_body,
                additional_expr_diverges,
            ) && else_body.as_ref().is_some_and(|body| {
                block_guarantees_function_exit_with_divergence(body, additional_expr_diverges)
            })
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => try_guarantees_function_exit(
            try_body,
            catches,
            finally_body,
            additional_expr_diverges,
        ),
        StmtKind::Switch { cases, default, .. } => {
            switch_guarantees_function_exit(cases, default, additional_expr_diverges)
        }
        StmtKind::While { condition, body } => {
            expr_is_truthy_literal(condition)
                && (block_guarantees_function_exit_with_divergence(
                    body,
                    additional_expr_diverges,
                ) || !block_may_break_current_loop(body))
        }
        StmtKind::DoWhile { body, condition } => {
            block_guarantees_function_exit_with_divergence(body, additional_expr_diverges)
                || (expr_is_truthy_literal(condition) && !block_may_break_current_loop(body))
        }
        StmtKind::For {
            condition, body, ..
        } => {
            condition
                .as_ref()
                .is_none_or(expr_is_truthy_literal)
                && (block_guarantees_function_exit_with_divergence(
                    body,
                    additional_expr_diverges,
                ) || !block_may_break_current_loop(body))
        }
        _ => false,
    }
}

/// Returns true if the given expression guarantees that the current function will exit.
/// Recognizes `throw`, `exit`/`die` function calls, and expressions wrapping these.
///
/// Also answers whether a lazy merge arm (`$v ?? throw ...`, `$v ?: exit(1)`) ever yields a
/// value: the checker and the EIR lowering both keep the other arm's type for such a default.
pub(crate) fn expr_guarantees_function_exit(expr: &Expr) -> bool {
    match &expr.kind {
        crate::parser::ast::ExprKind::Throw(_) => true,
        crate::parser::ast::ExprKind::ErrorSuppress(inner) => expr_guarantees_function_exit(inner),
        crate::parser::ast::ExprKind::FunctionCall { name, .. } => {
            matches!(name.as_str().to_ascii_lowercase().as_str(), "exit" | "die")
        }
        _ => false,
    }
}

/// Returns true if a try/catch/finally block guarantees function exit.
/// Exit is guaranteed if the finally body exits, or if the try body and all catch bodies exit.
fn try_guarantees_function_exit(
    try_body: &[Stmt],
    catches: &[CatchClause],
    finally_body: &Option<Vec<Stmt>>,
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> bool {
    if finally_body.as_ref().is_some_and(|body| {
        block_guarantees_function_exit_with_divergence(body, additional_expr_diverges)
    }) {
        return true;
    }
    // A `finally` that can BREAK out overrides whatever the try was doing, a throw included:
    // control resumes after the loop it leaves. Only an included file's `return`, rewritten into
    // a `break` to the include's wrapper, can do this (the checker refuses any other jump out
    // of a `finally`). Missing it made `try { throw … } finally { return 9; }` in an included
    // file look like a function exit, and everything after the include was pruned as dead.
    if finally_body.as_ref().is_some_and(|body| block_may_break_current_loop(body)) {
        return false;
    }

    block_guarantees_function_exit_with_divergence(try_body, additional_expr_diverges)
        && catches.iter().all(|catch| {
            block_guarantees_function_exit_with_divergence(
                &catch.body,
                additional_expr_diverges,
            )
        })
}

/// Returns true if a switch block guarantees function exit.
/// The switch exits only if all cases and the default exit, and no case body may
/// break out of the switch before reaching an exit.
fn switch_guarantees_function_exit(
    cases: &[(Vec<Expr>, Vec<Stmt>)],
    default: &Option<Vec<Stmt>>,
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> bool {
    if cases
        .iter()
        .any(|(_, body)| {
            block_may_leave_current_switch_before_function_exit(
                body,
                additional_expr_diverges,
            )
        })
        || default.as_ref().is_some_and(|body| {
            block_may_leave_current_switch_before_function_exit(
                body,
                additional_expr_diverges,
            )
        })
    {
        return false;
    }

    matches!(
        switch_terminal_effect(cases, default, additional_expr_diverges),
        TerminalEffect::ExitsCurrentBlock
    )
}

/// Returns true if the expression is a truthy literal constant.
/// Recognizes bool, int, float, and non-empty non-"0" string literals.
pub(crate) fn expr_is_truthy_literal(expr: &Expr) -> bool {
    match &expr.kind {
        crate::parser::ast::ExprKind::BoolLiteral(value) => *value,
        crate::parser::ast::ExprKind::IntLiteral(value) => *value != 0,
        crate::parser::ast::ExprKind::FloatLiteral(value) => *value != 0.0,
        crate::parser::ast::ExprKind::StringLiteral(value) => !value.is_empty() && value != "0",
        _ => false,
    }
}

/// Returns true if any statement in the block may break out of the current loop
/// at the given breakable depth.
fn block_may_break_current_loop(stmts: &[Stmt]) -> bool {
    stmts
        .iter()
        .any(|stmt| stmt_may_break_current_loop(stmt, 1))
}

/// Returns true if any statement in the block may leave the current switch before
/// a function exit is reached, blocking guaranteed exit analysis.
fn block_may_leave_current_switch_before_function_exit(
    stmts: &[Stmt],
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> bool {
    for stmt in stmts {
        if stmt_guarantees_function_exit(stmt, additional_expr_diverges) {
            return false;
        }
        if stmt_may_leave_current_switch(stmt, 1) {
            return true;
        }
    }
    false
}

/// Returns true if the statement may break out of `breakable_depth_to_loop` or more
/// enclosing loops. `break(1)` at depth 1 matches one loop, `break(2)` requires two.
fn stmt_may_break_current_loop(stmt: &Stmt, breakable_depth_to_loop: usize) -> bool {
    match &stmt.kind {
        StmtKind::Break(level) => *level >= breakable_depth_to_loop,
        StmtKind::Synthetic(stmts)
        | StmtKind::NamespaceBlock { body: stmts, .. }
        | StmtKind::IncludeOnceGuard { body: stmts, .. } => stmts
            .iter()
            .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop)),
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            then_body
                .iter()
                .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                || elseif_clauses.iter().any(|(_, body)| {
                    body.iter()
                        .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                })
                || else_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                })
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            then_body
                .iter()
                .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                || else_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                })
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            try_body
                .iter()
                .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                || catches.iter().any(|catch| {
                    catch
                        .body
                        .iter()
                        .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                })
                || finally_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                })
        }
        StmtKind::Switch { cases, default, .. } => {
            cases.iter().any(|(_, body)| {
                body.iter().any(|stmt| {
                    stmt_may_break_current_loop(stmt, breakable_depth_to_loop + 1)
                })
            }) || default.as_ref().is_some_and(|body| {
                body.iter().any(|stmt| {
                    stmt_may_break_current_loop(stmt, breakable_depth_to_loop + 1)
                })
            })
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. } => body.iter().any(|stmt| {
            stmt_may_break_current_loop(stmt, breakable_depth_to_loop + 1)
        }),
        StmtKind::For {
            init, update, body, ..
        } => {
            init.as_ref()
                .is_some_and(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                || update
                    .as_ref()
                    .is_some_and(|stmt| stmt_may_break_current_loop(stmt, breakable_depth_to_loop))
                || body.iter().any(|stmt| {
                    stmt_may_break_current_loop(stmt, breakable_depth_to_loop + 1)
                })
        }
        _ => false,
    }
}

/// Returns true if a loop body may `break` or `continue` that loop or an enclosing one.
///
/// EIR lowering uses it to decide whether a loop needs join points for those jumps (see
/// `ir_lower::stmt::conditionals::LoopJumpJoins`). A `break`/`continue` that only targets a
/// nested loop or `switch` does not count.
pub(crate) fn block_may_jump_out_of_current_loop(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| stmt_may_leave_current_switch(stmt, 1))
}

/// Returns true if the statement may break or continue out of `breakable_depth_to_switch`
/// or more enclosing switch levels.
fn stmt_may_leave_current_switch(stmt: &Stmt, breakable_depth_to_switch: usize) -> bool {
    match &stmt.kind {
        StmtKind::Break(level) | StmtKind::Continue(level) => {
            *level >= breakable_depth_to_switch
        }
        StmtKind::Synthetic(stmts)
        | StmtKind::NamespaceBlock { body: stmts, .. }
        | StmtKind::IncludeOnceGuard { body: stmts, .. } => stmts
            .iter()
            .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch)),
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            then_body
                .iter()
                .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                || elseif_clauses.iter().any(|(_, body)| {
                    body.iter()
                        .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                })
                || else_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                })
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            then_body
                .iter()
                .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                || else_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                })
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            try_body
                .iter()
                .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                || catches.iter().any(|catch| {
                    catch
                        .body
                        .iter()
                        .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                })
                || finally_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                })
        }
        StmtKind::Switch { cases, default, .. } => {
            cases.iter().any(|(_, body)| {
                body.iter().any(|stmt| {
                    stmt_may_leave_current_switch(stmt, breakable_depth_to_switch + 1)
                })
            }) || default.as_ref().is_some_and(|body| {
                body.iter().any(|stmt| {
                    stmt_may_leave_current_switch(stmt, breakable_depth_to_switch + 1)
                })
            })
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. } => body.iter().any(|stmt| {
            stmt_may_leave_current_switch(stmt, breakable_depth_to_switch + 1)
        }),
        StmtKind::For {
            init, update, body, ..
        } => {
            init.as_ref()
                .is_some_and(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                || update
                    .as_ref()
                    .is_some_and(|stmt| stmt_may_leave_current_switch(stmt, breakable_depth_to_switch))
                || body.iter().any(|stmt| {
                    stmt_may_leave_current_switch(stmt, breakable_depth_to_switch + 1)
                })
        }
        _ => false,
    }
}

/// Computes the terminal effect of a try/catch/finally block.
/// If a finally body is present and does not fall through, its effect takes precedence.
/// Otherwise merges the effects of the try body and all catch bodies.
fn try_terminal_effect(
    try_body: &[Stmt],
    catches: &[CatchClause],
    finally_body: &Option<Vec<Stmt>>,
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> TerminalEffect {
    if let Some(finally_body) = finally_body {
        let finally_effect =
            block_terminal_effect_with_divergence(finally_body, additional_expr_diverges);
        if !matches!(finally_effect, TerminalEffect::FallsThrough) {
            return finally_effect;
        }
    }

    merge_terminal_effects(
        std::iter::once(block_terminal_effect_with_divergence(
            try_body,
            additional_expr_diverges,
        ))
        .chain(catches.iter().map(|catch| {
            block_terminal_effect_with_divergence(&catch.body, additional_expr_diverges)
        })),
    )
}

/// Computes the terminal effect of an if/ifndef branch structure.
/// Requires an else branch; returns FallsThrough if absent.
/// Merges the else branch first, then then/elseif branches.
fn combine_branch_effects(
    branch_effects: impl Iterator<Item = TerminalEffect>,
    else_effect: Option<TerminalEffect>,
) -> TerminalEffect {
    let Some(else_effect) = else_effect else {
        return TerminalEffect::FallsThrough;
    };

    merge_terminal_effects(std::iter::once(else_effect).chain(branch_effects))
}

/// Merges a sequence of terminal effects into a single result.
/// Any FallsThrough short-circuits the merge. TerminatesMixed results if both Breaks
/// and ExitsCurrentBlock are seen, or if any input is TerminatesMixed.
fn merge_terminal_effects(effects: impl Iterator<Item = TerminalEffect>) -> TerminalEffect {
    let mut saw_any = false;
    let mut saw_break = false;
    let mut saw_exit = false;
    let mut saw_mixed = false;

    for effect in effects {
        saw_any = true;
        match effect {
            TerminalEffect::FallsThrough => return TerminalEffect::FallsThrough,
            TerminalEffect::Breaks => saw_break = true,
            TerminalEffect::ExitsCurrentBlock => saw_exit = true,
            TerminalEffect::TerminatesMixed => saw_mixed = true,
        }
    }

    if !saw_any {
        TerminalEffect::FallsThrough
    } else if saw_mixed || (saw_break && saw_exit) {
        TerminalEffect::TerminatesMixed
    } else if saw_exit {
        TerminalEffect::ExitsCurrentBlock
    } else if saw_break {
        TerminalEffect::Breaks
    } else {
        TerminalEffect::FallsThrough
    }
}

/// Computes the terminal effect of a switch statement.
///
/// Returns ExitsCurrentBlock only when a default exists and entering at ANY body leaves the
/// enclosing block: every case and the default are entry points. The bodies are walked from the
/// last one in execution order, with `default` at its source position (see
/// [`switch_default_position`]), so falling off the last body continues after the switch rather
/// than into a default written earlier. A body that may leave the switch (`break`, or `continue`,
/// which targets a switch like `break`) before a function exit does not exit, even when the
/// `break` sits inside an `if` whose other path returns.
fn switch_terminal_effect(
    cases: &[(Vec<Expr>, Vec<Stmt>)],
    default: &Option<Vec<Stmt>>,
    additional_expr_diverges: &dyn Fn(&Expr) -> bool,
) -> TerminalEffect {
    // A break that only SOME paths take is invisible below: `block_terminal_effect_with_divergence`
    // keeps the first effect that is not `FallsThrough`, and an `if` with no `else` reports
    // `FallsThrough` however its branches end — so `[ if (…) { break; }, return 1; ]` reads as
    // "always exits" and everything after the switch is deleted as dead code. MEASURED: a function
    // whose `return 99` sat after such a switch lost it, and answered a sentinel where php answers
    // 99. `switch_guarantees_function_exit` already asks this question; its sibling never did.
    if cases.iter().any(|(_, body)| {
        block_may_leave_current_switch_before_function_exit(body, additional_expr_diverges)
    }) || default.as_ref().is_some_and(|body| {
        block_may_leave_current_switch_before_function_exit(body, additional_expr_diverges)
    }) {
        // A break inside the switch resumes right AFTER it, so the switch itself falls through.
        return TerminalEffect::FallsThrough;
    }

    let Some(default_body) = default.as_ref() else {
        return TerminalEffect::FallsThrough;
    };
    let mut bodies: Vec<&[Stmt]> = cases.iter().map(|(_, body)| body.as_slice()).collect();
    bodies.insert(switch_default_position(cases, default_body), default_body);

    let mut suffix_exits = false;
    for body in bodies.iter().rev() {
        suffix_exits =
            if block_may_leave_current_switch_before_function_exit(body, additional_expr_diverges) {
                false
            } else {
                match block_terminal_effect_with_divergence(body, additional_expr_diverges) {
                    TerminalEffect::ExitsCurrentBlock => true,
                    TerminalEffect::FallsThrough => suffix_exits,
                    TerminalEffect::Breaks | TerminalEffect::TerminatesMixed => false,
                }
            };

        if !suffix_exits {
            return TerminalEffect::FallsThrough;
        }
    }

    TerminalEffect::ExitsCurrentBlock
}

/// Returns how many case bodies run before the `default` body in execution order, by the rule
/// `ir_lower::stmt::switches::switch_default_source_index` lowers with: the cases whose first pattern precedes the default's
/// first statement, or all of them when a span is missing.
pub(crate) fn switch_default_position(cases: &[(Vec<Expr>, Vec<Stmt>)], default: &[Stmt]) -> usize {
    let Some(default_start) = default.first().map(|stmt| stmt.span) else {
        return cases.len();
    };
    if default_start == crate::span::Span::dummy() {
        return cases.len();
    }
    for (index, (patterns, _)) in cases.iter().enumerate() {
        let Some(case_start) = patterns.first().map(|pattern| pattern.span) else {
            return cases.len();
        };
        if case_start == crate::span::Span::dummy() {
            return cases.len();
        }
        let case_is_after = case_start.line > default_start.line
            || (case_start.line == default_start.line && case_start.col >= default_start.col);
        if case_is_after {
            return index;
        }
    }
    cases.len()
}

/// Returns whether `stmt` may leave the switch it sits in from INSIDE a nested statement: a
/// `break` or `continue` that targets the switch under an `if`, `try` or similar. A direct
/// `break`/`continue` statement is not counted; its path is visible to a caller walking the body.
pub(crate) fn stmt_may_leave_current_switch_from_nested(stmt: &Stmt) -> bool {
    !matches!(stmt.kind, StmtKind::Break(_) | StmtKind::Continue(_))
        && stmt_may_leave_current_switch(stmt, 1)
}
