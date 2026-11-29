//! Purpose:
//! Shares one frame slot between hidden call-operand temporaries whose lifetimes cannot overlap.
//!
//! Called from:
//! - The pass driver, as a finalizer that runs after every ownership-changing pass.
//!
//! Key details:
//! - Every rooted call operand is a hidden slot, and every slot of a refcounted type is walked by
//!   the epilogue cleanup table of every call, so a function with N throw sites paid for N
//!   copies of the same few temporaries on every call, whether or not a throw ever ran.
//! - A slot qualifies only when its whole life is one straight line inside one basic block:
//!   `store_local`, an immediately following `push_call_operand_owner`, optional loads, the
//!   matching `pop_call_operand_owner`, then `release_local_slot` or `unset_local`. Such a slot is
//!   empty on entry to the block and empty again at its end, and while it holds a value the
//!   unwind chain owns it, so no path (normal, thrown, caught in this frame) can observe a stale
//!   value in it. Two such slots of the same kind and storage type can therefore be one slot
//!   whenever their instruction ranges inside a block do not overlap, in this block or any other.
//! - Slots with any other reference (ref-cell ops, iterator state, terminators, parameters,
//!   explicit cleanup exclusions) are left alone, and so is a function that can run dynamic eval,
//!   which observes the frame without naming slots.
//! - The merged-away slot keeps its table entry but is never stored, so frame discovery omits it
//!   from the epilogue cleanup.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::ir::{Function, Immediate, InstId, LocalKind, LocalSlotId, Op};

use super::driver::IrPass;

/// Coalesces non-overlapping straight-line hidden temporaries into shared slots.
pub struct TempSlotCoalesce;

impl IrPass for TempSlotCoalesce {
    /// Returns the stable pass name used in driver diagnostics.
    fn name(&self) -> &'static str {
        "temp-slot-coalesce"
    }

    /// Runs after ownership finalization, which is what retires or keeps the releases the
    /// straight-line shape depends on.
    fn run_after_fixed_point(&self) -> bool {
        true
    }

    /// Rewrites the slot of every later temporary onto the first free slot of its group.
    fn run(&self, function: &mut Function, _data: &mut crate::ir::DataPool) -> bool {
        if super::local_scope::has_dynamic_eval(function) {
            return false;
        }
        let candidates = straight_line_temporaries(function);
        if candidates.len() < 2 {
            return false;
        }
        let renames = assign_shared_slots(function, candidates);
        if renames.is_empty() {
            return false;
        }
        for inst in &mut function.instructions {
            if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
                if let Some(target) = renames.get(&slot) {
                    inst.immediate = Some(Immediate::LocalSlot(*target));
                }
            }
        }
        true
    }
}

/// One slot's single straight-line life inside one block.
struct Lifetime {
    slot: LocalSlotId,
    /// Position of the first and last reference in the block's instruction list.
    start: usize,
    end: usize,
    block: usize,
}

/// Finds the slots whose every reference forms the straight-line shape described above.
fn straight_line_temporaries(function: &Function) -> Vec<Lifetime> {
    let eligible_kind = |kind: LocalKind| matches!(kind, LocalKind::HiddenTemp | LocalKind::OwnedTemp);
    let mut excluded: HashSet<LocalSlotId> = HashSet::default();
    for local in &function.locals {
        if let Some(owner) = local.ref_cell_owner {
            excluded.insert(owner);
            excluded.insert(local.id);
        }
        if !eligible_kind(local.kind) || local.is_reference_argument_owner {
            excluded.insert(local.id);
        }
    }
    excluded.extend(function.no_epilogue_cleanup_slots.iter().copied());
    excluded.extend(function.by_ref_argument_param_slots.iter().copied());
    let parameter_count = function.params.len() as u32;
    for raw in 0..parameter_count {
        excluded.insert(LocalSlotId::from_raw(raw));
    }

    // Every reference, in program order, per slot: (block index, position, op, adjacent-push).
    let mut references: HashMap<LocalSlotId, Vec<(usize, usize, Op)>> = HashMap::default();
    for (block_index, block) in function.blocks.iter().enumerate() {
        for (position, inst_id) in block.instructions.iter().enumerate() {
            let Some(inst) = function.instruction(*inst_id) else { continue };
            match inst.immediate {
                Some(Immediate::LocalSlot(slot)) => {
                    references.entry(slot).or_default().push((block_index, position, inst.op));
                }
                Some(Immediate::LocalSlotPair { first, second }) => {
                    excluded.insert(first);
                    excluded.insert(second);
                }
                Some(Immediate::IterStart(metadata)) => {
                    excluded.extend(metadata.local_slots());
                }
                _ => {}
            }
        }
    }
    // An instruction that is not listed in any block still names its slots (a neutralized
    // instruction keeps its immediate); such a stray reference keeps the slot out.
    let mut listed: HashSet<InstId> = HashSet::default();
    for block in &function.blocks {
        listed.extend(block.instructions.iter().copied());
    }
    for (index, inst) in function.instructions.iter().enumerate() {
        if listed.contains(&InstId::from_raw(index as u32)) {
            continue;
        }
        match inst.immediate {
            Some(Immediate::LocalSlot(slot)) => {
                excluded.insert(slot);
            }
            Some(Immediate::LocalSlotPair { first, second }) => {
                excluded.insert(first);
                excluded.insert(second);
            }
            Some(Immediate::IterStart(metadata)) => excluded.extend(metadata.local_slots()),
            _ => {}
        }
    }

    let mut lifetimes = Vec::new();
    for (slot, refs) in references {
        if excluded.contains(&slot) || !is_straight_line(function, &refs) {
            continue;
        }
        let (block, start, _) = refs[0];
        let (_, end, _) = refs[refs.len() - 1];
        lifetimes.push(Lifetime { slot, start, end, block });
    }
    lifetimes.sort_by_key(|lifetime| (lifetime.block, lifetime.start, lifetime.slot));
    lifetimes
}

/// Checks `store, push, loads*, pop, release|unset` inside one block, with only `nop` between the
/// store and the push, so no throwing instruction can run while the slot holds an unpublished
/// value.
fn is_straight_line(function: &Function, refs: &[(usize, usize, Op)]) -> bool {
    if refs.len() < 4 {
        return false;
    }
    let block = refs[0].0;
    if refs.iter().any(|(candidate, _, _)| *candidate != block) {
        return false;
    }
    let ops: Vec<Op> = refs.iter().map(|(_, _, op)| *op).collect();
    if ops[ops.len() - 2] != Op::PopCallOperandOwner
        || !matches!(ops[ops.len() - 1], Op::ReleaseLocalSlot | Op::UnsetLocal)
    {
        return false;
    }
    let middle = &ops[..ops.len() - 2];
    let instructions = &function.blocks[block].instructions;
    match middle[0] {
        // A rooted operand: stored, then published at once. Only inert instructions may sit
        // between the store and the publication of its record.
        Op::StoreLocal => {
            middle[1] == Op::PushCallOperandOwner
                && middle[2..].iter().all(|op| *op == Op::LoadLocal)
                && (refs[0].1 + 1..refs[1].1).all(|position| {
                    function
                        .instruction(instructions[position])
                        .is_some_and(|inst| inst.op == Op::Nop)
                })
        }
        // A staged result: the empty slot is published first, the owned result moved in once.
        Op::PushCallOperandOwner => {
            middle[1..].iter().filter(|op| **op == Op::StoreLocal).count() == 1
                && middle[1..].iter().all(|op| matches!(op, Op::StoreLocal | Op::LoadLocal))
        }
        _ => false,
    }
}

/// Greedy interval colouring per (kind, storage type) group; the first slot of a colour is the
/// representative every later slot of that colour is renamed onto.
fn assign_shared_slots(
    function: &Function,
    lifetimes: Vec<Lifetime>,
) -> HashMap<LocalSlotId, LocalSlotId> {
    let mut renames = HashMap::default();
    // group key -> representatives, each with the block and last position it is busy until.
    let mut groups: HashMap<String, Vec<(LocalSlotId, usize, usize)>> = HashMap::default();
    for lifetime in lifetimes {
        let Some(local) = function.locals.get(lifetime.slot.as_raw() as usize) else { continue };
        let key = format!("{:?}|{:?}|{:?}", local.kind, local.ir_type, local.php_type);
        let representatives = groups.entry(key).or_default();
        let free = representatives.iter_mut().find(|(_, busy_block, busy_until)| {
            *busy_block != lifetime.block || *busy_until < lifetime.start
        });
        match free {
            Some(representative) => {
                renames.insert(lifetime.slot, representative.0);
                representative.1 = lifetime.block;
                representative.2 = lifetime.end;
            }
            None => representatives.push((lifetime.slot, lifetime.block, lifetime.end)),
        }
    }
    renames
}
