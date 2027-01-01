//! Purpose:
//! Stages the subscripts of an element read (`$m[f($m)]`) before its receiver is fetched,
//! when evaluating a subscript may replace or modify that receiver.
//!
//! Called from:
//! - `crate::ir_lower::expr::array_access::lower_array_access_with_missing_warning()` and
//!   `lower_array_access_object_probe()`.
//! - `crate::ir_lower::expr::native_isset::lower_native_isset_offset_probe()` and
//!   `crate::ir_lower::expr::lazy_isset::lower_lazy_empty_without_native()`.
//!
//! Key details:
//! - PHP compiles a read of `$m[k1][k2]`, `$o->p[k]`, `$o->a->b[k]` or `C::$p[k]` with a delayed
//!   fetch (checked against `php`, including nested dimensions and property chains): every
//!   subscript is evaluated first, in source order, and the receiver chain is fetched after the
//!   last one. elephc lowers the receiver first, so a subscript that writes the receiver (a
//!   by-reference call, an assignment, a method that sets the property) left the read on the old
//!   array, and, for a boxed slot, on a cell that the write had already freed (issue #2776).
//! - When a subscript may write the root, each subscript that is not already a variable or a
//!   literal is lowered into a synthetic local with ordinary PHP local ownership, and the read is
//!   lowered again over those locals, which now fetches the receiver last. A variable subscript is
//!   left in place: PHP reads it at the fetch too. The locals are released after the read; a
//!   throw before that leaves them to the frame's unwind cleanup.
//! - The rule for a local root is the element-write one
//!   (`stmt::element_write_operands_may_write_receiver`), so reads and writes agree on when the
//!   receiver is late. A property root reached through named properties from a variable or
//!   `$this`, or a static-property root, is late as soon as a subscript may run user code or
//!   write any variable. A call, `new` or other computed root is evaluated before the subscripts
//!   in PHP too, and keeps the early fetch, as does any read whose subscripts are all stable.

use super::*;

/// The subscripts of a read staged into synthetic locals, and the read rebuilt over them.
pub(super) struct StagedDimensionRead {
    pub(super) array: Expr,
    pub(super) index: Expr,
    pub(super) expr: Expr,
    locals: Vec<(String, PhpType)>,
}

/// Stages the subscripts of `expr` (`array[index]`) when one of them may write the root of the
/// receiver chain, or returns `None` to keep the ordinary early fetch.
pub(super) fn stage_late_receiver_read(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    index: &Expr,
    expr: &Expr,
) -> Option<StagedDimensionRead> {
    // One walk gathers each subscript with the span of the read it belongs to, outermost
    // first. Only the outermost level is `expr`: a caller may pass an `expr` whose receiver is
    // not `array` (a receiver it already staged into a hidden local), so the inner spans come
    // from `array` itself.
    let mut indices = vec![index];
    let mut spans = vec![expr.span];
    let mut root = array;
    while let ExprKind::ArrayAccess { array: inner, index: inner_index } = &root.kind {
        indices.push(inner_index);
        spans.push(root.span);
        root = inner;
    }
    if indices.iter().all(|index| subscript_is_stable(index)) {
        return None;
    }
    let late = match &root.kind {
        ExprKind::Variable(name) if name != "GLOBALS" && name != "this" => {
            crate::ir_lower::stmt::element_write_operands_may_write_receiver(ctx, name, &indices)
        }
        ExprKind::PropertyAccess { object, .. } if property_chain_is_fetched_late(object) => {
            crate::ir_lower::stmt::operands_may_run_code_or_write(&indices)
        }
        ExprKind::StaticPropertyAccess { .. } => {
            crate::ir_lower::stmt::operands_may_run_code_or_write(&indices)
        }
        _ => false,
    };
    if !late {
        return None;
    }
    let mut locals = Vec::new();
    // `indices` runs outermost first; PHP evaluates the innermost subscript first.
    let mut staged: Vec<Expr> = Vec::with_capacity(indices.len());
    for index in indices.iter().rev() {
        if subscript_is_stable(index) {
            staged.push((*index).clone());
            continue;
        }
        let value = lower_expr(ctx, index);
        let value_type = normalize_value_php_type(ctx.builder.value_php_type(value.value));
        let local = ctx.declare_synthetic_php_local(value_type.clone());
        ctx.store_local(&local, value, value_type.clone(), Some(index.span));
        staged.push(Expr::new(ExprKind::Variable(local.clone()), index.span));
        locals.push((local, value_type));
    }
    let mut rebuilt = root.clone();
    // `spans` runs outermost first, like `indices`; `staged` runs innermost first.
    for (staged_index, span) in staged.into_iter().zip(spans.into_iter().rev()) {
        rebuilt = Expr::new(
            ExprKind::ArrayAccess { array: Box::new(rebuilt), index: Box::new(staged_index) },
            span,
        );
    }
    let ExprKind::ArrayAccess { array, index } = &rebuilt.kind else {
        unreachable!("a staged dimension read is rebuilt as an array access");
    };
    Some(StagedDimensionRead {
        array: (**array).clone(),
        index: (**index).clone(),
        expr: rebuilt.clone(),
        locals,
    })
}

/// Releases the synthetic locals that held the staged subscripts once the read is done.
pub(super) fn release_staged_subscripts(
    ctx: &mut LoweringContext<'_, '_>,
    staged: StagedDimensionRead,
    span: Span,
) {
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    for (local, php_type) in staged.locals.into_iter().rev() {
        let slot = ctx.declare_local(&local, php_type);
        ctx.emit_void(
            Op::ReleaseLocalSlot,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::ReleaseLocalSlot.default_effects(),
            Some(span),
        );
    }
}

/// Returns whether a property receiver's object chain is fetched only after the subscripts.
///
/// PHP delays the whole fetch of `$o->a->b[...]` and `$this->a->b[...]`, so a chain of named
/// property reads down to a variable or `$this` qualifies. A chain with its own subscript,
/// dynamic name or call keeps the early fetch: those operands run before the outer subscripts
/// in PHP, and staging the outer ones first would reorder them.
fn property_chain_is_fetched_late(object: &Expr) -> bool {
    match &object.kind {
        ExprKind::Variable(_) | ExprKind::This => true,
        ExprKind::PropertyAccess { object, .. } => property_chain_is_fetched_late(object),
        _ => false,
    }
}

/// Returns whether a subscript can be read at the fetch without reordering any side effect: a
/// variable (PHP reads it at the fetch too) or a literal.
fn subscript_is_stable(index: &Expr) -> bool {
    matches!(
        index.kind,
        ExprKind::Variable(_)
            | ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::StringLiteral(_)
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
            | ExprKind::ConstRef(_)
            | ExprKind::ClassConstant { .. }
    )
}
