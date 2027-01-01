//! Purpose:
//! Publishes pending operand owners only across EIR that can unwind.
//!
//! Called from:
//! - Concatenation, comparison, arithmetic and array-write operand lowering.
//! - Indexed array literal lowering, which publishes its partial array the same way.
//!
//! Key details:
//! - Lower first to inspect authoritative EIR effects, then place ownership preparation before the window.
//! - Non-throwing scalar paths introduce no ownership slots or optimizer barriers.
//! - Provisional local views use prunable guards instead of non-retaining temporary slots.

use super::*;

/// Lowers an operand window and protects earlier owners when that window can throw.
/// Warning handlers can throw too. Fresh transient strings become owned before publication;
/// both steps precede the window.
pub(crate) fn lower_with_pending_owners<'m, 'f, T>(
    ctx: &mut LoweringContext<'m, 'f>,
    operands: &mut [LoweredValue],
    span: Span,
    lower: impl FnOnce(&mut LoweringContext<'m, 'f>) -> T,
) -> (T, Vec<PinnedInFlightOwner>) {
    lower_with_pending_owners_where(ctx, operands, span, UnwindTest::Conservative, lower)
}

/// Which EIR in a lowered window counts as able to unwind.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnwindTest {
    /// Every instruction whose effects may throw or warn.
    Conservative,
    /// The same, except `release_local_slot`: argument rooting emits one per rooted operand,
    /// and its worst-case effects would otherwise make every call window look throwing.
    IgnoringSlotReleases,
}

/// Same as [`lower_with_pending_owners`], with an explicit test for what can unwind.
pub(crate) fn lower_with_pending_owners_where<'m, 'f, T>(
    ctx: &mut LoweringContext<'m, 'f>,
    operands: &mut [LoweredValue],
    span: Span,
    test: UnwindTest,
    lower: impl FnOnce(&mut LoweringContext<'m, 'f>) -> T,
) -> (T, Vec<PinnedInFlightOwner>) {
    let (result, pins) = lower_with_guard_if_unwinding_where(ctx, test, lower, |ctx| {
        for operand in operands.iter_mut() {
            if string_value_needs_persistence(ctx, *operand) {
                *operand = string_concat::persist_pending_string(ctx, *operand, span);
            }
        }
        protect_pending_operands(ctx, operands, span)
    });
    (result, pins.unwrap_or_default())
}

/// Lowers a window, then, only when its EIR can unwind, emits `guard` so it runs BEFORE the
/// window. Returns the window's result and the guard's, `None` when the window cannot unwind.
///
/// The guard is emitted after the window, at the end of the current block, and its
/// instructions are then moved to where the window started, so the guard may only use values
/// defined before the window.
pub(crate) fn lower_with_guard_if_unwinding<'m, 'f, T, G>(
    ctx: &mut LoweringContext<'m, 'f>,
    lower: impl FnOnce(&mut LoweringContext<'m, 'f>) -> T,
    guard: impl FnOnce(&mut LoweringContext<'m, 'f>) -> G,
) -> (T, Option<G>) {
    lower_with_guard_if_unwinding_where(ctx, UnwindTest::Conservative, lower, guard)
}

/// Same as [`lower_with_guard_if_unwinding`], with an explicit test for what can unwind.
pub(crate) fn lower_with_guard_if_unwinding_where<'m, 'f, T, G>(
    ctx: &mut LoweringContext<'m, 'f>,
    test: UnwindTest,
    lower: impl FnOnce(&mut LoweringContext<'m, 'f>) -> T,
    guard: impl FnOnce(&mut LoweringContext<'m, 'f>) -> G,
) -> (T, Option<G>) {
    let anchor = ctx.builder.insertion_block().expect("pending operand insertion block");
    let position = ctx.builder.function().block(anchor).unwrap().instructions.len();
    let first_instruction = ctx.builder.function().instructions.len();
    let first_block = ctx.builder.function().blocks.len();
    let result = lower(ctx);
    let function = ctx.builder.function();
    let can_unwind = function.instructions[first_instruction..].iter()
        .filter(|inst| test == UnwindTest::Conservative || inst.op != Op::ReleaseLocalSlot)
        .any(|inst| instruction_can_unwind(function, inst))
        || matches!(function.block(anchor).unwrap().terminator, Some(crate::ir::Terminator::Throw { .. }))
        || function.blocks[first_block..].iter().any(|block| {
            matches!(block.terminator, Some(crate::ir::Terminator::Throw { .. }))
        });
    if !can_unwind { return (result, None); }
    let source = ctx.builder.insertion_block().expect("pending owner publication block");
    let start = ctx.builder.function().block(source).unwrap().instructions.len();
    let guarded = guard(ctx);
    if ctx.builder.function().block(source).unwrap().instructions.len() != start {
        ctx.builder.move_trailing_instructions(source, start, anchor, position);
    }
    (result, Some(guarded))
}

/// Publishes distinct operands in evaluation order without consuming live variable storage.
fn protect_pending_operands(
    ctx: &mut LoweringContext<'_, '_>, operands: &[LoweredValue], span: Span,
) -> Vec<PinnedInFlightOwner> {
    let mut seen = Vec::new();
    let mut records = Vec::new();
    for operand in operands {
        if seen.contains(&operand.value) { continue; }
        seen.push(operand.value);
        records.extend(ctx.guard_owned_local_views(&[*operand], span).into_iter()
            .map(|value| PinnedInFlightOwner::LocalView { value }));
        records.extend(pin_in_flight_owners(ctx, &[operand.value], span));
    }
    records
}

/// Recognizes real unwind windows while retaining canonical conservative Cast effects.
/// Object construction counts as unwinding whatever its declared effects say.
/// Integer casts of fresh checked arithmetic only inspect numeric payloads and cannot warn.
fn instruction_can_unwind(function: &crate::ir::Function, inst: &crate::ir::Instruction) -> bool {
    if inst.effects.contains(crate::ir::Effects::MAY_THROW) { return true; }
    // `object_new` runs the constructor but declares only its allocation, so a throwing
    // constructor (`[$built, new Throws()]`) would otherwise look like a window that cannot unwind.
    if inst.op == Op::ObjectNew { return true; }
    if !inst.effects.contains(crate::ir::Effects::MAY_WARN) { return false; }
    if inst.op == Op::Cast && inst.result_php_type == PhpType::Int
        && inst.immediate == Some(Immediate::CastTarget(IrType::I64))
    {
        let producer = inst.operands.first().and_then(|value| function.value(*value))
            .and_then(|value| match value.def {
                crate::ir::ValueDef::Instruction { inst, .. } => function.instruction(inst),
                _ => None,
            });
        if producer.is_some_and(|producer| matches!(producer.op,
            Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedPow))
        {
            return false;
        }
    }
    true
}
