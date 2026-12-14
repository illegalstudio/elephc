//! Purpose:
//! While, do-while, and for-loop CFG lowering.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.
//! - Each loop records locals it assigns a missing-string sentinel, so a cast earlier in the
//!   body still sees the store the back-edge runs first.

use super::*;
use crate::ir_lower::loop_closures::{begin_loop_closure_facts, retain_loop_body_facts};

/// Lowers a `while` loop.
pub(super) fn lower_while(
    ctx: &mut LoweringContext<'_, '_>,
    condition: &Expr,
    body: &[Stmt],
    loop_span: Span,
) {
    remember_loop_missing_strings(ctx, body, Some(condition), None);
    apply_loop_storage_contracts(ctx, loop_span, Some(condition.span));
    apply_null_entry_boxing(ctx, Some(condition), body, None);
    let closure_facts = begin_loop_closure_facts(ctx, Some(condition), None, body, true);
    let boxed = apply_null_store_boxing(ctx, Some(condition), body, None);
    let header = ctx.builder.create_named_block("while.cond", Vec::new());
    let body_block = ctx.builder.create_named_block("while.body", Vec::new());
    let exit = ctx.builder.create_named_block("while.exit", Vec::new());
    let joins = LoopJumpJoins::begin(ctx, body, exit, header, false);
    branch_to(ctx, header);

    // Conditions execute on every backedge, so their first lexical store can
    // overwrite a previous iteration's owner just like a store in the body.
    ctx.loop_stack.push(LoopFrame {
        break_block: exit,
        continue_block: LoopJumpJoins::continue_target(&joins, header),
        cleanup: None,
        source_owner: None,
        source_pin: None,
        iterator_owner: None,
        iterator_cleanup: None,
        receiver_pin: None,
    });
    ctx.builder.position_at_end(header);
    // The back edge re-enters the condition, so a store inside it — `while (($s = f()) !== '')`,
    // the idiomatic read loop — overwrites the previous iteration's value and must release it.
    ctx.enter_loop_back_edge_expression();
    lower_condition(ctx, condition, body_block, LoopJumpJoins::exit_target(&joins, exit));
    ctx.leave_loop_back_edge_expression();

    retain_loop_body_facts(ctx, &closure_facts);
    ctx.builder.position_at_end(body_block);
    lower_block(ctx, body);
    ctx.loop_stack.pop();
    ctx.pop_loop_carried_missing_strings();
    match joins {
        Some(joins) => {
            joins.finish_latch(ctx, loop_span);
            joins.finish_exit(ctx, loop_span);
        }
        None => {
            branch_to(ctx, header);
            ctx.builder.position_at_end(exit);
        }
    }
    finish_null_store_boxing(ctx, &boxed);
    ctx.clear_static_callable_locals();
}

/// Lowers a `do while` loop.
pub(super) fn lower_do_while(
    ctx: &mut LoweringContext<'_, '_>,
    body: &[Stmt],
    condition: &Expr,
    loop_span: Span,
) {
    remember_loop_missing_strings(ctx, body, Some(condition), None);
    apply_loop_storage_contracts(ctx, loop_span, Some(condition.span));
    apply_null_entry_boxing(ctx, Some(condition), body, None);
    let _ = begin_loop_closure_facts(ctx, Some(condition), None, body, false);
    let boxed = apply_null_store_boxing(ctx, Some(condition), body, None);
    let body_block = ctx.builder.create_named_block("do.body", Vec::new());
    let cond_block = ctx.builder.create_named_block("do.cond", Vec::new());
    let exit = ctx.builder.create_named_block("do.exit", Vec::new());
    let joins = LoopJumpJoins::begin(ctx, body, exit, cond_block, true);
    branch_to(ctx, body_block);

    ctx.builder.position_at_end(body_block);
    ctx.loop_stack.push(LoopFrame {
        break_block: exit,
        continue_block: cond_block,
        cleanup: None,
        source_owner: None,
        source_pin: None,
        iterator_owner: None,
        iterator_cleanup: None,
        receiver_pin: None,
    });
    lower_block(ctx, body);
    match &joins {
        Some(joins) => joins.finish_latch(ctx, loop_span),
        None => branch_to(ctx, cond_block),
    }

    ctx.builder.position_at_end(cond_block);
    ctx.enter_loop_back_edge_expression();
    lower_condition(ctx, condition, body_block, LoopJumpJoins::exit_target(&joins, exit));
    ctx.leave_loop_back_edge_expression();
    ctx.loop_stack.pop();
    ctx.pop_loop_carried_missing_strings();
    ctx.clear_static_callable_locals();
    match joins {
        Some(joins) => joins.finish_exit(ctx, loop_span),
        None => ctx.builder.position_at_end(exit),
    }
    finish_null_store_boxing(ctx, &boxed);
    ctx.clear_static_callable_locals();
}

/// Lowers a `for` loop after establishing its loop-carried storage representation.
///
/// The fixed-point region starts below the initializer because an array created by the initializer
/// does not exist at the statement entry and therefore cannot be discovered by the outer
/// statement-level representation scan.
pub(super) fn lower_for(
    ctx: &mut LoweringContext<'_, '_>,
    init: Option<&Stmt>,
    condition: Option<&Expr>,
    update: Option<&Stmt>,
    body: &[Stmt],
    loop_span: Span,
) {
    if let Some(init) = init {
        lower_stmt(ctx, init);
    }
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    let contract_span = condition
        .map(|c| c.span)
        .or_else(|| body.first().map(|s| s.span));
    apply_loop_storage_contracts(ctx, loop_span, contract_span);
    apply_null_entry_boxing(ctx, condition, body, update);

    repr_fixpoint::lower_for_body_at_type_fixpoint(
        ctx,
        loop_span,
        condition,
        update,
        body,
        |ctx| lower_for_once(ctx, condition, update, body, loop_span),
    );
}

/// Emits the control-flow graph, body, and update of a `for` loop exactly once.
fn lower_for_once(
    ctx: &mut LoweringContext<'_, '_>,
    condition: Option<&Expr>,
    update: Option<&Stmt>,
    body: &[Stmt],
    loop_span: Span,
) {
    remember_loop_missing_strings(ctx, body, condition, update);
    let closure_facts = begin_loop_closure_facts(ctx, condition, update, body, true);
    let boxed = apply_null_store_boxing(ctx, condition, body, update);
    let header = ctx.builder.create_named_block("for.cond", Vec::new());
    let body_block = ctx.builder.create_named_block("for.body", Vec::new());
    let update_block = ctx.builder.create_named_block("for.update", Vec::new());
    let exit = ctx.builder.create_named_block("for.exit", Vec::new());
    let joins = LoopJumpJoins::begin(ctx, body, exit, update_block, true);
    let exit_target = LoopJumpJoins::exit_target(&joins, exit);
    branch_to(ctx, header);

    ctx.loop_stack.push(LoopFrame {
        break_block: exit,
        continue_block: update_block,
        cleanup: None,
        source_owner: None,
        source_pin: None,
        iterator_owner: None,
        iterator_cleanup: None,
        receiver_pin: None,
    });
    // A `for` tail assigns its target AFTER the body, but the body's back-edge iteration reads
    // that store. Declare those locals before lowering the body so the read is a slot load, not
    // a baked `WarnedNull`: `for ($i=0; $i<3; $prev=$i, $i++) { echo $prev; }` printed nothing.
    predeclare_loop_update_locals(ctx, update);
    ctx.builder.position_at_end(header);
    if let Some(condition) = condition {
        // The back edge re-enters the condition, so a store inside it — `while (($s = f()) !== '')`,
        // the idiomatic read loop — overwrites the previous iteration's value and must release it.
        ctx.enter_loop_back_edge_expression();
        lower_condition(ctx, condition, body_block, exit_target);
        ctx.leave_loop_back_edge_expression();
    } else {
        let cond = emit_const_bool(ctx, true, None);
        ctx.builder.terminate(Terminator::CondBr {
            cond: cond.value,
            then_target: body_block,
            then_args: Vec::new(),
            else_target: exit_target,
            else_args: Vec::new(),
        });
    }

    retain_loop_body_facts(ctx, &closure_facts);
    ctx.builder.position_at_end(body_block);
    lower_block(ctx, body);
    match &joins {
        Some(joins) => joins.finish_latch(ctx, loop_span),
        None => branch_to(ctx, update_block),
    }

    ctx.builder.position_at_end(update_block);
    if let Some(update) = update {
        ctx.enter_loop_back_edge_expression();
        lower_stmt(ctx, update);
        ctx.leave_loop_back_edge_expression();
    }
    ctx.loop_stack.pop();
    ctx.pop_loop_carried_missing_strings();
    branch_to(ctx, header);
    match joins {
        Some(joins) => joins.finish_exit(ctx, loop_span),
        None => ctx.builder.position_at_end(exit),
    }
    finish_null_store_boxing(ctx, &boxed);
    ctx.clear_static_callable_locals();
}

/// Records locals this loop assigns a missing-string sentinel before its body is lowered.
///
/// The cast inside the body is lowered before a store that follows it, but the next
/// iteration runs that store first. The record is popped with the loop frame.
fn remember_loop_missing_strings(
    ctx: &mut LoweringContext<'_, '_>,
    body: &[Stmt],
    condition: Option<&Expr>,
    update: Option<&Stmt>,
) {
    let names = crate::ir_lower::expr::loop_region_missing_string_names(
        ctx, body, condition, update,
    );
    ctx.push_loop_carried_missing_strings(names);
}

/// Pre-declares plain locals the loop tail assigns before the body is lowered.
///
/// Only names the checker already typed are declared; an untyped/void name keeps the ordinary
/// undefined-read path. The slot is zero-initialized by the frame and the back-edge store fills
/// it, which is what the second and later iterations read.
fn predeclare_loop_update_locals(ctx: &mut LoweringContext<'_, '_>, update: Option<&Stmt>) {
    let Some(update) = update else { return };
    let mut names = Vec::new();
    collect_assigned_names_in_stmt(update, &mut names);
    for name in names {
        if ctx.has_local_slot(&name) {
            continue;
        }
        let ty = ctx.local_type(&name);
        if !matches!(ty.codegen_repr(), PhpType::Void | PhpType::Never) {
            ctx.declare_local(&name, ty);
        }
    }
}

/// Collects plain-variable assignment and increment targets from one statement.
fn collect_assigned_names_in_stmt(stmt: &Stmt, names: &mut Vec<String>) {
    match &stmt.kind {
        StmtKind::ExprStmt(expr) => collect_assigned_names_in_expr(expr, names),
        StmtKind::Assign { name, value } => {
            names.push(name.clone());
            collect_assigned_names_in_expr(value, names);
        }
        StmtKind::Synthetic(body) => {
            for stmt in body {
                collect_assigned_names_in_stmt(stmt, names);
            }
        }
        _ => {}
    }
}

/// Collects plain-variable assignment and increment targets from one expression.
fn collect_assigned_names_in_expr(expr: &Expr, names: &mut Vec<String>) {
    match &expr.kind {
        ExprKind::Assignment { target, value, prelude, .. } => {
            if let ExprKind::Variable(name) = &target.kind {
                names.push(name.clone());
            }
            collect_assigned_names_in_expr(value, names);
            for stmt in prelude {
                collect_assigned_names_in_stmt(stmt, names);
            }
        }
        ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => names.push(name.clone()),
        _ => {}
    }
}
