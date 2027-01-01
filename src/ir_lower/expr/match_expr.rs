//! Purpose:
//! Lazy match-expression lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.
//! - Without a default arm, a subject no arm matches throws PHP's `UnhandledMatchError`.

use super::*;

/// Lowers a match expression with lazy arm-result evaluation.
pub(super) fn lower_match(
    ctx: &mut LoweringContext<'_, '_>,
    subject: &Expr,
    arms: &[(Vec<Expr>, Expr)],
    default: Option<&Expr>,
    expr: &Expr,
) -> LoweredValue {
    let subject_span = subject.span;
    let subject_end = last_compiled_span(subject);
    let subject = lower_expr(ctx, subject);
    let (subject, subject_owner) = root_owned_call_operand(ctx, subject, subject_span);
    let result_type = match_merge_result_type(ctx, arms, default, expr);
    let temp_name = ctx.declare_owned_hidden_temp(result_type.clone());
    let merge = ctx.builder.create_named_block("match.merge", Vec::new());
    // Every arm starts from the facts of the dispatch path that reaches it: a result arm's
    // assignments hold neither for the arm tests lowered after it nor below the merge.
    let mut join = crate::ir_lower::stmt::ExprBranchJoin::at_split(ctx);

    for (conditions, result) in arms {
        let result_block = ctx.builder.create_named_block("match.result", Vec::new());
        let mut fallthrough = ctx.builder.insertion_block();
        // A condition list reaches the result block once per condition, each edge carrying the
        // facts that condition left: `($v = null), ($v = 1) => …` enters with `$v` null on the
        // first edge and int on the second. Those edges are joined like `if` arms, so the result
        // (and everything below the merge) reads `$v` through a type every edge can represent.
        let mut hits =
            (conditions.len() > 1).then(|| crate::ir_lower::stmt::ExprBranchJoin::at_split(ctx));
        for condition in conditions {
            let next_test = ctx.builder.create_named_block("match.next", Vec::new());
            let condition_span = condition.span;
            let condition = lower_expr(ctx, condition);
            let matched = ctx.emit_value(
                Op::StrictEq,
                vec![subject.value, condition.value],
                None,
                PhpType::Bool,
                Op::StrictEq.default_effects(),
                Some(expr.span),
            );
            release_binary_operand_temporary(ctx, condition, condition_span);
            let hit_block = match hits {
                Some(_) => ctx.builder.create_named_block("match.hit", Vec::new()),
                None => result_block,
            };
            ctx.builder.terminate(Terminator::CondBr {
                cond: matched.value,
                then_target: hit_block,
                then_args: Vec::new(),
                else_target: next_test,
                else_args: Vec::new(),
            });
            if let Some(hits) = hits.as_mut() {
                ctx.builder.position_at_end(hit_block);
                hits.leave_arm(ctx);
            }
            ctx.builder.position_at_end(next_test);
            fallthrough = Some(next_test);
        }
        let dispatch = crate::ir_lower::stmt::ExprBranchJoin::at_split(ctx);
        match hits {
            Some(hits) => hits.finish(ctx, result_block, expr.span),
            None => ctx.builder.position_at_end(result_block),
        }
        store_expr_into_temp(ctx, &temp_name, result_type.clone(), result, expr.span);
        join.leave_arm(ctx);
        dispatch.enter_arm(ctx);
        if let Some(fallthrough) = fallthrough {
            ctx.builder.position_at_end(fallthrough);
        }
    }
    if let Some(default) = default {
        store_expr_into_temp(ctx, &temp_name, result_type.clone(), default, expr.span);
        join.leave_arm(ctx);
    } else if !ctx.builder.insertion_block_is_terminated() {
        let span = unhandled_match_span(subject_span, subject_end, arms);
        throw_unhandled_match(ctx, subject, subject_owner, span);
    }
    join.finish(ctx, merge, expr.span);
    if let Some(owner) = subject_owner {
        retire_owned_call_operand(ctx, owner, expr.span);
    }
    take_owned_temp(ctx, &temp_name, expr.span)
}


/// Throws `UnhandledMatchError` for a subject no arm matched, and ends the current block.
///
/// The error is complete before the subject is released, so a destructor that runs then cannot
/// change its message.
fn throw_unhandled_match(
    ctx: &mut LoweringContext<'_, '_>,
    subject: LoweredValue,
    subject_owner: Option<crate::ir::LocalSlotId>,
    span: Span,
) {
    let boxed = match ctx.builder.value_php_type(subject.value).codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => subject,
        _ => {
            // The rooted subject keeps its own owner, so the box must not consume it.
            let view = if subject_owner.is_some() {
                crate::ir_lower::ownership::acquire_if_refcounted(ctx, subject, Some(span))
            } else {
                subject
            };
            ctx.box_value_as_mixed(view, PhpType::Mixed, Some(span))
        }
    };
    let operation = crate::ir::CoreBuiltinOp::MatchErrorMessage;
    let message = ctx.emit_value(
        Op::CoreBuiltin,
        vec![boxed.value],
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Str,
        operation.effects(),
        Some(span),
    );
    if boxed.value != subject.value {
        crate::ir_lower::ownership::release_if_owned(ctx, boxed, Some(span));
    }
    let temp = ctx.declare_hidden_temp(PhpType::Str);
    store_value_into_temp(ctx, &temp, PhpType::Str, message, span);
    let slot = ctx.local_slots[&temp];
    let error = lower_expr(ctx, &Expr::new(ExprKind::NewObject {
        class_name: Name::unqualified("UnhandledMatchError"),
        args: vec![Expr::new(ExprKind::Variable(temp), span)],
    }, span));
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
    if let Some(owner) = subject_owner {
        retire_owned_call_operand(ctx, owner, span);
    }
    crate::ir_lower::stmt::throw_lowered_exception(ctx, error.value);
}

/// Returns the position php-src gives the `UnhandledMatchError` of a `match`.
///
/// php-src compiles the throw after the arm conditions, so it has the line compiled last. Before
/// that it looks for a jump table: two or more conditions that are all integers or strings are not
/// compiled at all, which leaves the line of the subject. The search ends at the first condition of
/// another type, and a `null` or boolean constant it reached was replaced on the subject's line.
fn unhandled_match_span(subject: Span, subject_end: Span, arms: &[(Vec<Expr>, Expr)]) -> Span {
    let conditions: Vec<&Expr> = arms.iter().flat_map(|(conditions, _)| conditions).collect();
    let Some(last) = conditions.last() else { return subject_end };
    let other_type = conditions.iter().position(|condition| {
        let value = match &condition.kind {
            ExprKind::Negate(inner) => &inner.kind,
            kind => kind,
        };
        !matches!(value, ExprKind::IntLiteral(_) | ExprKind::StringLiteral(_))
    });
    let on_subject_line = match other_type {
        None => conditions.len() > 1,
        Some(index) => index + 1 == conditions.len()
            && matches!(last.kind, ExprKind::Null | ExprKind::BoolLiteral(_)),
    };
    let span = if on_subject_line { subject_end } else { last_compiled_span(last) };
    if span.line == 0 { subject } else { span }
}

/// Returns the position of the part of an expression php-src compiles last.
fn last_compiled_span(expr: &Expr) -> Span {
    let last = match &expr.kind {
        ExprKind::BinaryOp { right, .. } => Some(right.as_ref()),
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Cast { expr: inner, .. } => Some(inner.as_ref()),
        ExprKind::InstanceOf { value, .. } => Some(value.as_ref()),
        ExprKind::NullCoalesce { default, .. } | ExprKind::ShortTernary { default, .. } => {
            Some(default.as_ref())
        }
        ExprKind::Ternary { else_expr, .. } => Some(else_expr.as_ref()),
        ExprKind::ArrayAccess { index, .. } => Some(index.as_ref()),
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::ExprCall { args, .. }
        | ExprKind::MethodCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. } => args.last(),
        _ => None,
    };
    last.map_or(expr.span, last_compiled_span)
}
