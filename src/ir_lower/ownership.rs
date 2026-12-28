//! Purpose:
//! Provides small helpers for explicit EIR ownership operations during
//! AST-to-EIR lowering.
//!
//! Called from:
//! - `crate::ir_lower::stmt` and `crate::ir_lower::expr` when values cross
//!   assignment, call, and cleanup boundaries.
//!
//! Key details:
//! - Explicit EIR ownership operations preserve distinct value boxes across PHP assignments.

#![allow(dead_code)]

use crate::ir::{Op, Ownership};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::span::Span;

/// Borrows a tracked lease while leaving ordinary scalar values in their plain ownership state.
pub(crate) fn borrow_value(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Option<Span>,
) -> LoweredValue {
    let ty = ctx.builder.value_php_type(value.value);
    if !crate::ir::Ownership::php_type_needs_lifetime_tracking(&ty) { return value; }
    let borrowed = ctx.emit_value(Op::Borrow, vec![value.value], None, ty,
        Op::Borrow.default_effects(), span);
    ctx.builder.set_value_ownership(borrowed.value, crate::ir::Ownership::Borrowed);
    borrowed
}

/// Detaches a mutable Mixed value box for a by-value assignment and consumes an owned RHS.
/// Array payloads retain COW sharing, while objects and resources preserve their PHP identity.
/// Provisional local-load boxes use the existing deferred cleanup, which finalization removes
/// if later storage decisions make the load borrow the frame's existing box.
pub(crate) fn copy_assignment_value(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    let php_type = ctx.builder.value_php_type(value.value);
    if !matches!(php_type.codegen_repr(), crate::types::PhpType::Mixed | crate::types::PhpType::Union(_)) {
        return value;
    }
    let copied = ctx.emit_owned_value(Op::MixedClone, vec![value.value], None, php_type,
        Op::MixedClone.default_effects(), span);
    if ctx.value_needs_release_after_use(value) { release_if_owned(ctx, value, span); }
    copied
}

/// Emits an acquire operation when the value can carry runtime lifetime state.
pub(crate) fn acquire_if_refcounted(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    let php_type = ctx.builder.value_php_type(value.value);
    if Ownership::php_type_needs_lifetime_tracking(&php_type) {
        return ctx.emit_value(
            Op::Acquire,
            vec![value.value],
            None,
            php_type,
            Op::Acquire.default_effects(),
            span,
        );
    }
    value
}

/// Emits an acquire that is marked as a lifetime pin: a reference taken purely so the value
/// outlives an interval, not so it can be read through the acquired result.
///
/// The `Immediate::Bool(true)` marker is what tells the paired acquire/release peephole to leave
/// this pair alone. That peephole cancels an `Acquire` whose only use is its `Release` on the
/// premise that the raised refcount in between is unobservable — true for a value nobody else
/// touches, false by construction here: the whole point of a pin is that something inside the
/// interval may drop the other owner, and cancelling the pair would hand that interval freed
/// storage (issue #580).
///
/// Returns the operand unchanged when its type carries no runtime lifetime state, so callers can
/// detect "nothing was pinned" by comparing value ids.
pub(crate) fn acquire_lifetime_pin_if_refcounted(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    let php_type = ctx.builder.value_php_type(value.value);
    if Ownership::php_type_needs_lifetime_tracking(&php_type) {
        return ctx.emit_value(
            Op::Acquire,
            vec![value.value],
            Some(crate::ir::Immediate::Bool(true)),
            php_type,
            Op::Acquire.default_effects(),
            span,
        );
    }
    value
}

/// Gives a borrowed string-offset byte independent storage before later expressions can
/// replace the string that owns the selected byte.
pub(crate) fn persist_string_byte_view(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    if ctx.builder.value_defining_op(value.value) == Some(Op::StrCharAt) {
        return acquire_lifetime_pin_if_refcounted(ctx, value, span);
    }
    value
}

/// Releases normalized `(string)` copies nested under `value`.
///
/// `trim((string)$s)` and a hash key `(string)$s` own that copy separately from
/// the value a caller sees. After the caller has copied or finished reading it,
/// the copy is released here. A call whose result cannot alias its operands (`md5`,
/// `strtolower`, `sprintf`) already released them, so only aliasing results are followed.
pub(crate) fn release_marked_normalized_cast_copies(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<Span>,
) {
    let Some(inst) = ctx.builder.value_defining_instruction(value.value) else {
        return;
    };
    let copies = if inst.op == Op::StrPersist && inst.immediate == Some(crate::ir::Immediate::Bool(true)) {
        vec![value.value]
    } else if inst.runtime_result_may_alias_operands() {
        inst.operands
            .iter()
            .copied()
            .filter(|operand| {
                ctx.builder.value_defining_instruction(*operand).is_some_and(|producer| {
                    producer.op == Op::StrPersist
                        && producer.immediate == Some(crate::ir::Immediate::Bool(true))
                })
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    for copy in copies {
        release_if_owned(
            ctx,
            LoweredValue { value: copy, ir_type: crate::ir::IrType::Str },
            span,
        );
    }
}

/// Emits a type-gated release; the backend filters the value's ownership state.
pub(crate) fn release_if_owned(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Option<Span>) {
    let php_type = ctx.builder.value_php_type(value.value);
    if Ownership::php_type_needs_lifetime_tracking(&php_type)
        && !matches!(php_type, crate::types::PhpType::Void)
    {
        ctx.emit_void(
            Op::Release,
            vec![value.value],
            None,
            Op::Release.default_effects(),
            span,
        );
    }
}

/// Emits an explicit cycle-collection safe point after PHP roots were updated.
pub(crate) fn collect_cycles(ctx: &mut LoweringContext<'_, '_>, span: Option<Span>) {
    ctx.emit_void(
        Op::GcCollect,
        Vec::new(),
        None,
        Op::GcCollect.default_effects(),
        span,
    );
}

/// Returns whether an ownership state means the value is potentially released by this path.
pub(crate) fn may_require_release(ownership: Ownership) -> bool {
    ownership.may_require_release()
}
