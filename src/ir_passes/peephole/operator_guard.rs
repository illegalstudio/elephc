//! Purpose:
//! Drops a `MixedOperatorGuard` (the array-operand check of `/`, `%` and `**`) once neither
//! operand can hold a PHP array, so loops whose operands narrow to scalars stop calling it.
//!
//! Called from:
//! - `crate::ir_passes::peephole::Peephole::run` via `collect`.
//!
//! Key details:
//! - The guard only throws for an array operand and has no result, so removing a guard whose
//!   operands are proven array-free is unobservable.
//! - A value is array-free when its EIR storage is a scalar, an object or a buffer, or when it
//!   is (through ownership forwards) the boxed result of checked integer arithmetic or of a
//!   numeric `-`, `*` or `**`, which is always an int or a float. `+` is excluded: it is
//!   PHP's array union. Failing that, `NumericInputs` proves a boxed value (a Mixed loop counter
//!   included, through every writer of its slot) holds only ints and floats.
//! - Lowering emits the guard over boxed values; later passes (counter scalarization,
//!   load forwarding, checked-int sinking) narrow them, and this fold then removes it.

use crate::ir::{Function, Immediate, InstId, IrHeapKind, IrType, MixedNumericOp, Op, ValueId};

use super::super::numeric_domain::NumericInputs;
use super::super::rewrite::defining_instruction;
use super::Rewrites;

/// Collects every operator guard whose operands are all proven array-free.
pub(super) fn collect(function: &Function, rewrites: &mut Rewrites) {
    if !function.instructions.iter().any(|inst| inst.op == Op::MixedOperatorGuard) {
        return;
    }
    let mut numeric = NumericInputs::new(function);
    for (index, inst) in function.instructions.iter().enumerate() {
        if inst.op != Op::MixedOperatorGuard {
            continue;
        }
        if inst
            .operands
            .iter()
            .all(|operand| array_free(function, *operand) || numeric.prove(&[*operand]))
        {
            rewrites.nops.push(InstId::from_raw(index as u32));
        }
    }
}

/// Returns true when `value` can never hold a PHP array at run time.
///
/// Ownership forwards are followed a bounded number of steps back to the producer.
fn array_free(function: &Function, mut value: ValueId) -> bool {
    for _ in 0..8 {
        let Some(found) = function.value(value) else {
            return false;
        };
        match found.ir_type {
            IrType::I64 | IrType::F64 | IrType::Str | IrType::TaggedScalar | IrType::Void => {
                return true;
            }
            IrType::Heap(IrHeapKind::Object | IrHeapKind::Buffer) => return true,
            IrType::Heap(_) => {}
        }
        let Some(producer) = defining_instruction(function, value) else {
            return false;
        };
        match producer.op {
            Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedPow => return true,
            Op::MixedNumericBinop => {
                return matches!(
                    producer.immediate,
                    Some(Immediate::MixedNumericOp(
                        MixedNumericOp::Sub | MixedNumericOp::Mul | MixedNumericOp::Pow
                    ))
                );
            }
            Op::Acquire | Op::Move | Op::Borrow | Op::MixedClone if producer.immediate.is_none() => {
                let Some(source) = producer.operands.first() else {
                    return false;
                };
                value = *source;
            }
            _ => return false,
        }
    }
    false
}
