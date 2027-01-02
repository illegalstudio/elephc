//! Purpose:
//! Calls a magic property method from EIR under PHP's recursion guard.
//!
//! Called from:
//! - `native_isset::lower_magic_property_isset()` and `unset::lower_magic_property_unset()`.
//!
//! Key details:
//! - While the method runs for an object and a name, the same access to both reaches the property
//!   itself. An exception that leaves the method ends its guard in the runtime.

use crate::codegen_support::runtime::MagicGuardKind;
use crate::ir::CoreBuiltinOp;

use super::*;

/// Emits `call` in a branch PHP takes only when the method of `kind` is not already running for
/// this object and property, and leaves the builder after it.
///
/// `call` lowers the method call itself and whatever it must do with the result.
pub(super) fn lower_guarded_magic_call(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    kind: MagicGuardKind,
    site: &Expr,
    call: impl FnOnce(&mut LoweringContext<'_, '_>),
) {
    lower_guarded_magic_call_or(ctx, object, property, kind, site, call, |_| {});
}

/// Like [`lower_guarded_magic_call`], with the access PHP makes to the property itself, lowered by
/// `itself`, while the method is already running.
pub(super) fn lower_guarded_magic_call_or(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    kind: MagicGuardKind,
    site: &Expr,
    call: impl FnOnce(&mut LoweringContext<'_, '_>),
    itself: impl FnOnce(&mut LoweringContext<'_, '_>),
) {
    let name = lower_expr(ctx, &Expr::new(ExprKind::StringLiteral(property.to_string()), site.span));
    let kind = lower_expr(ctx, &Expr::new(ExprKind::IntLiteral(kind as i64), site.span));
    let enter = CoreBuiltinOp::MagicGuardEnter;
    let entered = ctx.emit_value(
        Op::CoreBuiltin,
        vec![object.value, name.value, kind.value],
        Some(Immediate::I64(enter.as_i64())),
        PhpType::Bool,
        enter.effects(),
        Some(site.span),
    );
    let call_block = ctx.builder.create_named_block("magic.guard.call", Vec::new());
    let itself_block = ctx.builder.create_named_block("magic.guard.itself", Vec::new());
    let merge = ctx.builder.create_named_block("magic.guard.merge", Vec::new());
    let initial = ctx.initialized_slots_snapshot();
    let references = ctx.reference_bindings_snapshot();
    let types = ctx.local_types_snapshot();
    ctx.builder.terminate(Terminator::CondBr {
        cond: entered.value,
        then_target: call_block,
        then_args: Vec::new(),
        else_target: itself_block,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(call_block);
    call(ctx);
    let leave = CoreBuiltinOp::MagicGuardLeave;
    ctx.emit_void(
        Op::CoreBuiltin,
        Vec::new(),
        Some(Immediate::I64(leave.as_i64())),
        leave.effects(),
        Some(site.span),
    );
    branch_to(ctx, merge);
    let called = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(itself_block);
    ctx.restore_initialized_slots(initial.clone());
    ctx.restore_reference_bindings(references);
    ctx.restore_local_types(types);
    itself(ctx);
    branch_to(ctx, merge);
    let reached = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(&initial, called, true, reached, true));
}
