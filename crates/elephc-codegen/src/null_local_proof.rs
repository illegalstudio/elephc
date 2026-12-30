//! Purpose:
//! Proves, for one `load_local`, that every path reaching it last stored `null` into the slot.
//!
//! Called from:
//! - `crate::context::FunctionContext::current_load_reads_stored_null()`, on behalf of
//!   `crate::lower_inst::local_loads::lower_load_local()`.
//!
//! Key details:
//! - A pointer slot (object, array, hash, callable, iterable) keeps its storage when `null` is
//!   stored into it, so the slot then holds a zero pointer that no pointer-typed read may use.
//!   EIR types such a read `null` from the lowering env's flow fact, but that fact is only as good
//!   as the env: a ternary, `match` or `switch` arm does not isolate it, so `$c ? ($o = null) : 0`
//!   leaves `$o` typed `null` after the merge while the other path still holds the object.
//! - The proof therefore reads the EIR itself: within the load's block the most recent
//!   instruction naming the slot must be a `store_local` of a `null` value, or, when no
//!   instruction in the block names it, the same must hold at the end of EVERY predecessor
//!   (a forward must-analysis over the terminator graph, `false` at the entry).
//! - Straight-line trust matches the rest of lowering: within a block a plain frame slot changes
//!   only through instructions that name it. Slots that may hold a reference cell are refused,
//!   since a write through the alias names a different slot.
//! - Exception handlers are entered through implicit edges absent from the terminator graph, so a
//!   function that pushes one only accepts the in-block proof.

use elephc_ir::{BlockId, Function, Immediate, InstId, Instruction, LocalKind, LocalSlotId, Op};
use elephc_types::PhpType;

use super::local_analysis::terminator_successors;

/// What one instruction sequence leaves in a slot, as far as the proof is concerned.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotEffect {
    /// No instruction in the sequence names the slot.
    Transparent,
    /// The last instruction naming the slot stores a `null` value into it.
    StoresNull,
    /// The last instruction naming the slot may leave anything else in it.
    Clobbers,
}

/// Returns whether `slot` holds `null` on every path reaching instruction `load`.
///
/// `slot_may_hold_ref_cell` is the caller's representation fact for the slot; a slot that may be
/// a reference cell on any path is never proven, because writes through its alias do not name it.
pub fn null_store_reaches_load(
    function: &Function,
    load: InstId,
    slot: LocalSlotId,
    slot_may_hold_ref_cell: bool,
) -> bool {
    let is_plain_local = function
        .locals
        .get(slot.as_raw() as usize)
        .is_some_and(|local| local.kind == LocalKind::PhpLocal);
    if !is_plain_local || slot_may_hold_ref_cell {
        return false;
    }
    let Some((block_index, position)) = locate_instruction(function, load) else {
        return false;
    };
    let before_load = &function.blocks[block_index].instructions[..position];
    match slot_effect(function, before_load, slot) {
        SlotEffect::StoresNull => return true,
        SlotEffect::Clobbers => return false,
        SlotEffect::Transparent => {}
    }
    if function.instructions.iter().any(|inst| inst.op == Op::TryPushHandler) {
        return false;
    }
    null_at_block_entries(function, slot)[block_index]
}

/// Returns the block index and in-block position of instruction `id`.
fn locate_instruction(function: &Function, id: InstId) -> Option<(usize, usize)> {
    function.blocks.iter().enumerate().find_map(|(block_index, block)| {
        block
            .instructions
            .iter()
            .position(|inst| *inst == id)
            .map(|position| (block_index, position))
    })
}

/// Folds a straight-line instruction sequence into its last effect on `slot`.
fn slot_effect(function: &Function, instructions: &[InstId], slot: LocalSlotId) -> SlotEffect {
    for inst_id in instructions.iter().rev() {
        let Some(inst) = function.instruction(*inst_id) else {
            return SlotEffect::Clobbers;
        };
        if !names_slot(inst, slot) || inst.op == Op::LoadLocal {
            continue;
        }
        return if inst.op == Op::StoreLocal && stores_null(function, inst) {
            SlotEffect::StoresNull
        } else {
            SlotEffect::Clobbers
        };
    }
    SlotEffect::Transparent
}

/// Returns whether `inst` names `slot` in its immediate.
fn names_slot(inst: &Instruction, slot: LocalSlotId) -> bool {
    match inst.immediate {
        Some(Immediate::LocalSlot(named)) => named == slot,
        Some(Immediate::LocalSlotPair { first, second })
        | Some(Immediate::PropertyRefCell { first, second, .. }) => first == slot || second == slot,
        Some(Immediate::IterStart(metadata)) => metadata.local_slots().any(|named| named == slot),
        _ => false,
    }
}

/// Returns whether a `store_local` stores a value typed `null`.
fn stores_null(function: &Function, store: &Instruction) -> bool {
    store
        .operands
        .first()
        .and_then(|operand| function.value(*operand))
        .is_some_and(|value| value.php_type.codegen_repr() == PhpType::Void)
}

/// Computes, per block, whether `slot` holds `null` on every terminator path into the block.
///
/// A greatest fixpoint: every block but the entry starts optimistic and is lowered until stable.
/// The entry and blocks with no terminator predecessor start `false`, so an uninitialized slot, a
/// parameter, or a block reached some other way is never assumed to hold `null`.
fn null_at_block_entries(function: &Function, slot: LocalSlotId) -> Vec<bool> {
    let block_count = function.blocks.len();
    let mut predecessors: Vec<Vec<BlockId>> = vec![Vec::new(); block_count];
    for block in &function.blocks {
        if let Some(terminator) = &block.terminator {
            for successor in terminator_successors(terminator) {
                if let Some(preds) = predecessors.get_mut(successor.as_raw() as usize) {
                    preds.push(block.id);
                }
            }
        }
    }
    let effects = function
        .blocks
        .iter()
        .map(|block| slot_effect(function, &block.instructions, slot))
        .collect::<Vec<_>>();
    let entry = function.entry.as_raw() as usize;
    let mut null_in = (0..block_count)
        .map(|index| index != entry && !predecessors[index].is_empty())
        .collect::<Vec<_>>();
    let null_out = |null_in: &[bool], index: usize| match effects[index] {
        SlotEffect::StoresNull => true,
        SlotEffect::Clobbers => false,
        SlotEffect::Transparent => null_in[index],
    };
    let mut changed = true;
    while changed {
        changed = false;
        for index in 0..block_count {
            if !null_in[index] {
                continue;
            }
            let all_null = predecessors[index]
                .iter()
                .all(|pred| null_out(&null_in, pred.as_raw() as usize));
            if !all_null {
                null_in[index] = false;
                changed = true;
            }
        }
    }
    null_in
}

#[cfg(test)]
mod tests {
    use super::null_store_reaches_load;
    use crate::platform::Target;
    use elephc_ir::{Function, Immediate, InstId, LocalSlotId, Module, Op};
    use elephc_types::PhpType;
    use std::path::Path;

}
