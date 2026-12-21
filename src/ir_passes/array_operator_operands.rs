//! Purpose:
//! Prepares the operands of a Mixed `+`, `-` or `*`, or of the array guard of `/`, `%` and
//! `**`, that may throw PHP's `Unsupported operand types` for an array on its other side.
//!
//! Called from:
//! - `crate::pipeline` once per module, after the optional optimization passes.
//!
//! Key details:
//! - Lowering leaves the boxed result of inner arithmetic (`$a + $n * 3`) unpinned and reads a
//!   `?int` as an int, because the numeric loop and stack-cell passes match those shapes. This
//!   runs when they are done, and without them, so the throw is correct either way.
//! - A box this frame releases after the operator is published as a call-operand owner across
//!   it, so an unwinding `TypeError` releases it.
//! - A `?int` is handed over with its runtime tag, so PHP's message says `null` for a null.
//! - Operators whose operands are proven numeric cannot throw and are left alone.

use std::collections::HashSet;

use crate::ir::{
    Effects, Function, Immediate, InstId, Instruction, IrHeapKind, IrType, LocalKind, LocalSlotId,
    Module, Op, Ownership, PassOrigin, ValueDef, ValueId,
};
use crate::types::PhpType;

use super::numeric_domain::{self, NumericInputs};
use super::rewrite::defining_instruction;

/// Guards the operands of every Mixed operator of the module that may meet an array.
pub fn guard_array_operator_operands(module: &mut Module) {
    super::driver::for_each_function(module, |function, _| guard_function(function));
    #[cfg(debug_assertions)]
    if let Err(error) = crate::ir::validate_module(module) {
        panic!("array operator guards produced invalid module: {:?}", error);
    }
}

/// One operator to rewrite: its operands with `?int` reads undone, and the boxes to pin.
struct Site {
    inst: InstId,
    operands: Vec<ValueId>,
    pins: Vec<ValueId>,
}

/// Rewrites every operator of `function` that needs it. Returns whether any did.
fn guard_function(function: &mut Function) -> bool {
    let sites = find_sites(function);
    for site in &sites {
        function.instructions[site.inst.as_raw() as usize].operands = site.operands.clone();
        if !site.pins.is_empty() {
            pin(function, site);
        }
    }
    !sites.is_empty()
}

/// Finds the operators that may throw and have an unpinned box or a narrowed `?int` operand.
fn find_sites(function: &Function) -> Vec<Site> {
    if !function.instructions.iter().any(throwing_operator) {
        return Vec::new();
    }
    let released: HashSet<ValueId> = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .map(|id| &function.instructions[id.as_raw() as usize])
        .filter(|inst| inst.op == Op::Release)
        .flat_map(|inst| inst.operands.iter().copied())
        .collect();
    let mut numeric = NumericInputs::new(function);
    let mut sites = Vec::new();
    for (block, position, id) in function.blocks.iter().flat_map(|block| {
        block.instructions.iter().enumerate().map(move |(position, id)| (block, position, id))
    }) {
        let inst = &function.instructions[id.as_raw() as usize];
        if !throwing_operator(inst) || numeric.prove(&inst.operands) {
            continue;
        }
        let operands: Vec<ValueId> =
            inst.operands.iter().map(|value| tagged_source(function, *value)).collect();
        let mut pins: Vec<ValueId> = Vec::new();
        for value in &operands {
            if released.contains(value)
                && owned_number(function, *value)
                && !pins.contains(value)
                && !pinned(function, &block.instructions[..position], *value)
            {
                pins.push(*value);
            }
        }
        if !pins.is_empty() || operands != inst.operands {
            sites.push(Site { inst: *id, operands, pins });
        }
    }
    sites
}

/// Returns whether `inst` may throw for an array operand: a Mixed `+`, `-` or `*`, or the
/// array guard of `/`, `%` and `**`.
fn throwing_operator(inst: &Instruction) -> bool {
    numeric_domain::mixed(inst) || inst.op == Op::MixedOperatorGuard
}

/// Returns the `?int` an operator's implicit null-as-zero cast read, or `value` itself.
///
/// The result of a written `(int)` or `intval()` is an int to PHP too, so it is left alone.
fn tagged_source(function: &Function, value: ValueId) -> ValueId {
    defining_instruction(function, value)
        .filter(|inst| {
            inst.op == Op::Cast && inst.origin == Some(PassOrigin::NullAsZeroOperand)
        })
        .and_then(|inst| inst.operands.first().copied())
        .filter(|source| {
            function.value(*source).is_some_and(|source| source.ir_type == IrType::TaggedScalar)
        })
        .unwrap_or(value)
}

/// Returns whether `value` is an owned box holding the result of inner arithmetic.
fn owned_number(function: &Function, value: ValueId) -> bool {
    function.value(value).is_some_and(|value| {
        value.ownership == Ownership::Owned && value.ir_type == IrType::Heap(IrHeapKind::Mixed)
    }) && defining_instruction(function, value).is_some_and(|inst| {
        matches!(
            inst.op,
            Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedPow | Op::MixedNumericBinop
        )
    })
}

/// Returns whether a call-operand owner published in `preceding` still holds `value` at its end.
fn pinned(function: &Function, preceding: &[InstId], value: ValueId) -> bool {
    let mut holders = HashSet::new();
    let mut published = HashSet::new();
    for id in preceding {
        let inst = &function.instructions[id.as_raw() as usize];
        let Some(Immediate::LocalSlot(slot)) = inst.immediate else { continue };
        match inst.op {
            Op::StoreLocal if inst.operands.first() == Some(&value) => {
                holders.insert(slot);
            }
            Op::PushCallOperandOwner => {
                published.insert(slot);
            }
            Op::PopCallOperandOwner => {
                published.remove(&slot);
            }
            _ => {}
        }
    }
    holders.intersection(&published).next().is_some()
}

/// Publishes the site's boxes right before the operator and retires them right after it.
fn pin(function: &mut Function, site: &Site) {
    let Some((block, position)) = function.blocks.iter().enumerate().find_map(|(block, body)| {
        body.instructions.iter().position(|id| *id == site.inst).map(|position| (block, position))
    }) else {
        return;
    };
    let mut before = Vec::new();
    let mut after = Vec::new();
    for value in &site.pins {
        let slot = function.add_local(
            None,
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::OwnedTemp,
        );
        before.push(slot_instruction(function, site.inst, Op::StoreLocal, slot, vec![*value]));
        before.push(slot_instruction(function, site.inst, Op::PushCallOperandOwner, slot, Vec::new()));
        // Pins retire in reverse publication order, each popped before its slot is cleared.
        after.insert(0, slot_instruction(function, site.inst, Op::UnsetLocal, slot, Vec::new()));
        after.insert(0, slot_instruction(function, site.inst, Op::PopCallOperandOwner, slot, Vec::new()));
    }
    let operator = &mut function.instructions[site.inst.as_raw() as usize];
    operator.effects = operator.effects | Effects::MAY_THROW;
    let body = &mut function.blocks[block].instructions;
    body.splice(position + 1..position + 1, after);
    body.splice(position..position, before);
    renumber(function, block);
}

/// Appends one slot instruction carrying the operator's source span.
fn slot_instruction(
    function: &mut Function,
    operator: InstId,
    op: Op,
    slot: LocalSlotId,
    operands: Vec<ValueId>,
) -> InstId {
    let span = function.instructions[operator.as_raw() as usize].span;
    let id = InstId::from_raw(function.instructions.len() as u32);
    function.instructions.push(Instruction::new(
        op,
        operands,
        Some(Immediate::LocalSlot(slot)),
        None,
        IrType::Void,
        PhpType::Void,
        Ownership::NonHeap,
        op.default_effects(),
        span,
    ));
    id
}

/// Restores the definition positions of a block whose instructions moved.
fn renumber(function: &mut Function, block: usize) {
    let id = function.blocks[block].id;
    for (index, inst) in function.blocks[block].instructions.clone().into_iter().enumerate() {
        if let Some(value) = function.instructions[inst.as_raw() as usize].result {
            function.values[value.as_raw() as usize].def =
                ValueDef::Instruction { block: id, index: index as u32, inst };
        }
    }
}
