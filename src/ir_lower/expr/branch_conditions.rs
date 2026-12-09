//! Purpose:
//! Lowers boolean conditions directly to their true and false control-flow edges.
//!
//! Called from:
//! - Statement conditionals and loops, and full ternary expression lowering.
//!
//! Key details:
//! - Logical operators preserve lazy source-order evaluation without boolean merge slots.
//! - Whole logical trees allocate operand blocks in source order for fallthrough edges.
//! - Leaf operands use ordinary expression lowering and consuming PHP truthiness.

use super::*;

/// Branches on a condition without materializing intermediate logical results.
///
/// Expression nesting matches `lower_expr`, including for reference-returning operands.
/// Value-producing consumers keep using `lower_expr` instead of this branch-only entry point.
///
/// Returns the slots initialized on the edge to each target. Initialization is a must-fact per
/// edge: the right operand of `A || B` ran on the false edge but not on every true edge, and
/// `A && B` is the mirror. The context is left holding the facts both edges share; a consumer
/// that lowers the targets separately restores the edge it is entering.
pub(crate) fn lower_condition(
    ctx: &mut LoweringContext<'_, '_>,
    condition: &Expr,
    then_target: BlockId,
    else_target: BlockId,
) -> ConditionEdges {
    let mut continuations = Vec::new();
    plan_condition_blocks(ctx, condition, &mut continuations);
    let mut continuations = continuations.into_iter()
        .map(|block| block.expect("every logical node has a continuation block"));
    let edges = lower_condition_tree(ctx, condition, then_target, else_target, &mut continuations);
    debug_assert!(continuations.next().is_none());
    let mut shared = edges.then_initialized.clone();
    shared.retain(|slot| edges.else_initialized.contains(slot));
    ctx.restore_initialized_slots(shared);
    edges
}

/// The definitely initialized slots on the edges a condition leaves through.
pub(crate) struct ConditionEdges {
    pub(crate) then_initialized: HashSet<LocalSlotId>,
    pub(crate) else_initialized: HashSet<LocalSlotId>,
}

/// Reserves binary-node continuations in AST preorder, allocating their blocks in leaf order.
///
/// Each right subtree starts after every leaf of its left subtree. Planning before lowering
/// keeps that order even when a subtree mixes And, Or and Not.
fn plan_condition_blocks(
    ctx: &mut LoweringContext<'_, '_>,
    condition: &Expr,
    continuations: &mut Vec<Option<BlockId>>,
) {
    match &condition.kind {
        ExprKind::BinaryOp { left, op, right } if matches!(op, BinOp::And | BinOp::Or) => {
            let index = continuations.len();
            continuations.push(None);
            plan_condition_blocks(ctx, left, continuations);
            continuations[index] = Some(ctx.builder.create_named_block("condition.rhs", Vec::new()));
            plan_condition_blocks(ctx, right, continuations);
        }
        ExprKind::Not(inner) => plan_condition_blocks(ctx, inner, continuations),
        _ => {}
    }
}

/// Emits the logical AST against its preplanned continuations at its original expression depth.
fn lower_condition_tree(
    ctx: &mut LoweringContext<'_, '_>,
    condition: &Expr,
    then_target: BlockId,
    else_target: BlockId,
    continuations: &mut impl Iterator<Item = BlockId>,
) -> ConditionEdges {
    ctx.expression_depth += 1;
    let edges;
    match &condition.kind {
        ExprKind::BinaryOp { left, op, right } if matches!(op, BinOp::And | BinOp::Or) => {
            let rhs = continuations.next().expect("logical continuation was planned");
            let is_and = matches!(op, BinOp::And);
            let left_edges = lower_condition_tree(
                ctx, left, if is_and { rhs } else { then_target },
                if is_and { else_target } else { rhs }, continuations,
            );
            ctx.builder.position_at_end(rhs);
            // The right operand only runs once the left has decided: `!$r instanceof C || $r->p`
            // reaches `$r->p` having PROVED the receiver. `lower_logical_binary` narrows there,
            // and a condition lowered through this tree must too, or `$request->command` is read
            // through the declared (wider) class and refused as a missing property.
            let saved_types = ctx.local_types_snapshot();
            // The right operand starts from the facts of the edge that reaches it.
            let (reaches_rhs, short_circuit) = if is_and {
                (left_edges.then_initialized, left_edges.else_initialized)
            } else {
                (left_edges.else_initialized, left_edges.then_initialized)
            };
            ctx.restore_initialized_slots(reaches_rhs);
            crate::ir_lower::stmt::conditionals::apply_instanceof_branch_narrowing(
                ctx, left, is_and,
            );
            let right_edges =
                lower_condition_tree(ctx, right, then_target, else_target, continuations);
            super::unary_logic::join_short_circuit_operand_types(ctx, saved_types);
            // Whatever the right operand initialized (a by-reference argument's promoted cell,
            // an assignment) did not happen on the edge the left operand short-circuited, which
            // reaches the same target: that target keeps only the facts of both edges. The
            // other target is reached only through the right operand.
            let mut joined = short_circuit;
            if is_and {
                joined.retain(|slot| right_edges.else_initialized.contains(slot));
                edges = ConditionEdges {
                    then_initialized: right_edges.then_initialized,
                    else_initialized: joined,
                };
            } else {
                joined.retain(|slot| right_edges.then_initialized.contains(slot));
                edges = ConditionEdges {
                    then_initialized: joined,
                    else_initialized: right_edges.else_initialized,
                };
            }
        }
        ExprKind::Not(inner) => {
            let inner_edges =
                lower_condition_tree(ctx, inner, else_target, then_target, continuations);
            edges = ConditionEdges {
                then_initialized: inner_edges.else_initialized,
                else_initialized: inner_edges.then_initialized,
            };
        }
        _ => {
            let value = lower_expr_inner(ctx, condition);
            // A condition that never completes (`if (exit())`, `if (throw ...)`) already ended its
            // block; the arms behind it are unreachable and take no branch from it.
            if ctx.builder.insertion_block_is_terminated() {
                ctx.expression_depth -= 1;
                let both = ctx.initialized_slots_snapshot();
                return ConditionEdges { then_initialized: both.clone(), else_initialized: both };
            }
            let value = ctx.truthy_consuming(value, Some(condition.span));
            ctx.builder.terminate(Terminator::CondBr {
                cond: value.value,
                then_target,
                then_args: Vec::new(),
                else_target,
                else_args: Vec::new(),
            });
            let both = ctx.initialized_slots_snapshot();
            edges = ConditionEdges { then_initialized: both.clone(), else_initialized: both };
        }
    }
    ctx.expression_depth -= 1;
    edges
}
