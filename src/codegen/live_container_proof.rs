//! Purpose:
//! Proves that a typed array or hash value cannot be null, so its use needs no null check.
//!
//! Called from:
//! - `crate::codegen::lower_inst::null_containers`, before it emits a check.
//!
//! Key details:
//! - A typed container word can carry PHP null (zero or the in-band sentinel): a missed element
//!   read, an untyped return and an unset local all keep the container type.
//! - A fresh allocation is never null, and a conversion or retain of a live container stays live.
//!   A `load_local` is live when the last instruction naming the slot stored a live container, or
//!   when a container write already went through the slot: that write creates a missing container.
//! - When nothing in the block names the slot, the same must hold at the end of every predecessor
//!   (a forward must-analysis, `false` at the entry). Exception handlers are entered through
//!   implicit edges, so a function that pushes one only accepts the in-block proof.
//! - Slots that may hold a reference cell are refused: a write through the alias names another slot.
//! - The answer is conservative. An unproven value only costs the check.

use std::collections::HashMap;

use crate::ir::{Function, Immediate, InstId, Instruction, LocalSlotId, Op, ValueDef, ValueId};

use super::local_analysis::terminator_successors;
use super::null_local_proof::names_slot;

/// How many producer steps a proof follows before giving up.
const MAX_DEPTH: usize = 6;
/// How many instructions a proof scans back inside one block before giving up.
const MAX_SCAN: usize = 512;

/// What one instruction sequence leaves in a slot, as far as the proof is concerned.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotEffect {
    /// No instruction in the sequence changes the slot.
    Transparent,
    /// The slot holds a live container.
    Live,
    /// The slot may hold anything.
    Unknown,
}

/// Per-function answers for slots live at block entry, filled on demand.
#[derive(Default)]
pub(super) struct LiveContainerFacts {
    entries: HashMap<LocalSlotId, Vec<bool>>,
}

impl LiveContainerFacts {
    /// Returns whether `value` is proven to hold a live container.
    ///
    /// `may_hold_ref_cell` is the caller's representation fact for a slot.
    pub(super) fn value_is_live(
        &mut self,
        function: &Function,
        value: ValueId,
        may_hold_ref_cell: impl Fn(LocalSlotId) -> bool,
    ) -> bool {
        let Some((load, block, index)) = container_source(function, value) else {
            return false;
        };
        let Some(inst) = function.instruction(load) else {
            return false;
        };
        if allocates_container(inst.op) {
            return true;
        }
        let (Op::LoadLocal, Some(Immediate::LocalSlot(slot))) = (inst.op, inst.immediate.as_ref()) else {
            return false;
        };
        let slot = *slot;
        if may_hold_ref_cell(slot) {
            return false;
        }
        match slot_effect_before(function, block, index, slot, 0) {
            SlotEffect::Live => true,
            SlotEffect::Unknown => false,
            SlotEffect::Transparent => {
                !function.instructions.iter().any(|inst| inst.op == Op::TryPushHandler)
                    && self
                        .entries
                        .entry(slot)
                        .or_insert_with(|| live_at_block_entries(function, slot))[block]
            }
        }
    }
}

/// Returns whether `op` always returns a fresh container.
fn allocates_container(op: Op) -> bool {
    matches!(op, Op::ArrayNew | Op::HashNew)
}

/// Follows conversions and retains back to the instruction that produced the container.
fn container_source(function: &Function, mut value: ValueId) -> Option<(InstId, usize, usize)> {
    for _ in 0..MAX_DEPTH {
        let ValueDef::Instruction { block, index, inst } = function.value(value)?.def else {
            return None;
        };
        let source = function.instruction(inst)?;
        if !matches!(
            source.op,
            Op::Acquire | Op::Borrow | Op::Move | Op::EnsureOwned | Op::ArrayToMixed
                | Op::HashToMixed | Op::ArrayToHash
        ) {
            return Some((inst, block.as_raw() as usize, index as usize));
        }
        value = *source.operands.first()?;
    }
    None
}

/// Returns whether `value` is live by its producers alone, without looking across blocks.
fn stored_value_is_live(function: &Function, value: ValueId, depth: usize) -> bool {
    if depth >= MAX_DEPTH {
        return false;
    }
    let Some((source, block, index)) = container_source(function, value) else {
        return false;
    };
    let Some(inst) = function.instruction(source) else {
        return false;
    };
    match (inst.op, inst.immediate.as_ref()) {
        (op, _) if allocates_container(op) => true,
        (Op::LoadLocal, Some(Immediate::LocalSlot(slot))) => {
            slot_effect_before(function, block, index, *slot, depth + 1) == SlotEffect::Live
        }
        _ => false,
    }
}

/// Folds the instructions of `block` before `end` into their last effect on `slot`.
fn slot_effect_before(
    function: &Function,
    block: usize,
    end: usize,
    slot: LocalSlotId,
    depth: usize,
) -> SlotEffect {
    let Some(block) = function.blocks.get(block) else {
        return SlotEffect::Unknown;
    };
    let end = end.min(block.instructions.len());
    for (scanned, inst_id) in block.instructions[..end].iter().rev().enumerate() {
        let Some(inst) = function.instruction(*inst_id).filter(|_| scanned < MAX_SCAN) else {
            return SlotEffect::Unknown;
        };
        if writes_container_loaded_from(function, inst, slot) {
            return SlotEffect::Live;
        }
        if !names_slot(inst, slot) || inst.op == Op::LoadLocal {
            continue;
        }
        let live = inst.op == Op::StoreLocal
            && inst.operands.first().is_some_and(|value| stored_value_is_live(function, *value, depth));
        return if live { SlotEffect::Live } else { SlotEffect::Unknown };
    }
    SlotEffect::Transparent
}

/// Returns whether `inst` is a container write whose receiver was loaded from `slot`.
///
/// Such a write publishes the container it used, so the slot is live afterwards.
fn writes_container_loaded_from(function: &Function, inst: &Instruction, slot: LocalSlotId) -> bool {
    matches!(inst.op, Op::ArrayPush | Op::ArraySet | Op::HashSet | Op::HashSetValue | Op::HashAppend)
        && inst
            .operands
            .first()
            .and_then(|receiver| match function.value(*receiver)?.def {
                ValueDef::Instruction { inst, .. } => function.instruction(inst),
                ValueDef::BlockParam { .. } => None,
            })
            .is_some_and(|load| {
                load.op == Op::LoadLocal && load.immediate == Some(Immediate::LocalSlot(slot))
            })
}

/// Computes, per block, whether `slot` holds a live container on every path into the block.
///
/// A greatest fixpoint: every block but the entry starts optimistic and is lowered until stable.
/// The entry and blocks with no terminator predecessor start `false`, so a parameter or an
/// uninitialized slot is never assumed live.
fn live_at_block_entries(function: &Function, slot: LocalSlotId) -> Vec<bool> {
    let block_count = function.blocks.len();
    let mut predecessors: Vec<Vec<usize>> = vec![Vec::new(); block_count];
    for block in &function.blocks {
        if let Some(terminator) = &block.terminator {
            for successor in terminator_successors(terminator) {
                if let Some(preds) = predecessors.get_mut(successor.as_raw() as usize) {
                    preds.push(block.id.as_raw() as usize);
                }
            }
        }
    }
    let effects = function
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| slot_effect_before(function, index, block.instructions.len(), slot, 0))
        .collect::<Vec<_>>();
    let entry = function.entry.as_raw() as usize;
    let mut live_in = (0..block_count)
        .map(|index| index != entry && !predecessors[index].is_empty())
        .collect::<Vec<_>>();
    loop {
        let mut changed = false;
        for index in 0..block_count {
            let live = live_in[index]
                && predecessors[index].iter().all(|pred| match effects[*pred] {
                    SlotEffect::Live => true,
                    SlotEffect::Unknown => false,
                    SlotEffect::Transparent => live_in[*pred],
                });
            if live_in[index] && !live {
                live_in[index] = false;
                changed = true;
            }
        }
        if !changed {
            return live_in;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LiveContainerFacts;
    use crate::codegen::platform::Target;
    use crate::ir::{Function, Op};
    use std::path::Path;

    /// Returns, for each container write in `go`, whether its receiver is proven live.
    fn write_receivers(source: &str) -> Vec<bool> {
        let module = crate::ir_lower::tests::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::detect_host(),
        );
        let function: &Function = module.functions.iter().find(|f| f.name == "go").unwrap();
        let mut facts = LiveContainerFacts::default();
        function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter_map(|id| function.instruction(*id))
            .filter(|inst| matches!(inst.op, Op::ArrayPush | Op::ArraySet | Op::HashSet))
            .map(|inst| facts.value_is_live(function, inst.operands[0], |_| false))
            .collect()
    }

    /// A builder loop over a fresh array needs no check.
    #[test]
    fn fresh_array_in_a_loop_is_live() {
        let receivers = write_receivers(
            "<?php function go(int $n) { $a = []; for ($i = 0; $i < $n; $i++) { $a[] = $i; } return $a; } \
             echo count(go($argc));",
        );
        assert!(!receivers.is_empty() && receivers.iter().all(|live| *live), "{receivers:?}");
    }

    /// A missed read stays unproven, and the first write settles it for the next one.
    #[test]
    fn missed_read_is_checked_once() {
        let receivers = write_receivers(
            "<?php function go(int $q) { $s = [\"b\" => [3]]; $a = $s[$q > 0 ? \"z\" : \"b\"] ?? null; \
             $a[] = 1; $a[] = 2; return $a; } echo count(go($argc));",
        );
        let count = receivers.len();
        assert!(count >= 2, "{receivers:?}");
        assert_eq!(receivers[count - 2..], [false, true], "{receivers:?}");
    }
}
