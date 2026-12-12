//! Purpose:
//! Keeps the selected boxed array alive until an element reference has its own lease.
//!
//! Called from:
//! - Element reference assignment, reference literals and call argument preparation.
//!
//! Key details:
//! - Selection and copy-on-write precede the lease, preserving the PHP destination.
//! - A scoped owner survives diagnostic callbacks and retires immediately after binding.

use super::*;
use crate::ir::{LocalSlotId, RuntimeCallTarget};

/// Separates a writable boxed receiver and roots the selected value across key conversion.
pub(crate) fn prepare_array_reference_receiver(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span,
) -> (LoweredValue, Option<LocalSlotId>) {
    if !matches!(ctx.builder.value_php_type(value.value).codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return (value, None);
    }
    let selected = ctx.emit_owned_value(
        Op::RuntimeCall,
        vec![value.value],
        Some(Immediate::RuntimeCall(RuntimeCallTarget::PrepareArrayReferenceReceiver)),
        PhpType::Mixed,
        Op::RuntimeCall.default_effects(),
        Some(span),
    );
    root_owned_call_operand(ctx, selected, span)
}

/// Retires the receiver after the selected element's consumer has acquired its independent owner.
pub(crate) fn retire_array_reference_receiver(
    ctx: &mut LoweringContext<'_, '_>, owner: Option<LocalSlotId>, span: Span,
) {
    if let Some(owner) = owner {
        retire_owned_call_operand(ctx, owner, span);
    }
}
