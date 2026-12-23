//! Purpose:
//! Gives builtins whose runtimes only read hashes a hash when their operand is a boxed PHP
//! `array`, whose list-or-hash layout only run time knows.
//!
//! Called from:
//! - `super::lower_builtin_call_args()`, once every operand has been evaluated.
//!
//! Key details:
//! - A key-preserving sort turns the array inside its box into a unique hash and reorders that
//!   hash, so the variable holding the box sees the result without a write-back.
//! - A set operation reads a hash copy of its operand. The copy is an owning operand that the
//!   call releases like any other temporary argument.

use crate::ir::{ArrayKeySort, Immediate, IrHeapKind, IrType, Op, RuntimeCallTarget, ValueId};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::span::Span;
use crate::types::PhpType;

/// Replaces the boxed array operands of `canonical` with the hashes its runtime reads.
pub(super) fn boxed_arrays_as_hashes(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    operands: &mut [ValueId],
    span: Span,
) {
    let sort = match canonical {
        "asort" => ArrayKeySort::AscendingValues,
        "arsort" => ArrayKeySort::DescendingValues,
        "uasort" => ArrayKeySort::UserValues,
        "uksort" => ArrayKeySort::UserKeys,
        "array_diff" | "array_intersect" | "array_diff_key" | "array_intersect_key" => {
            for operand in operands {
                if ctx.builder.value_php_type(*operand).is_php_array() {
                    let boxed = LoweredValue {
                        value: *operand,
                        ir_type: IrType::Heap(IrHeapKind::Mixed),
                    };
                    *operand = super::super::indexed_array_literals::lower_boxed_array_spread_source(
                        ctx, boxed, span,
                    )
                    .value;
                }
            }
            return;
        }
        _ => return,
    };
    let Some(receiver) = operands.first_mut() else { return };
    if ctx.builder.value_php_type(*receiver).codegen_repr() != PhpType::Mixed {
        return;
    }
    let hash = ctx.emit_value(
        Op::RuntimeCall,
        vec![*receiver],
        Some(Immediate::RuntimeCall(RuntimeCallTarget::MixedCellPromoteAttachedToHash(sort))),
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) },
        crate::ir_lower::effects_lookup::runtime_effects(),
        Some(span),
    );
    *receiver = hash.value;
}
