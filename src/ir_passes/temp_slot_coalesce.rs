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
//!   matching `pop_call_operand_owner`, then `release_local_slot` or `unset_local` (or the staged
//!   result form that publishes the empty slot first). Such a slot is empty on entry to the block
//!   and empty again at its end, and while it holds a value the unwind chain owns it, so no path
//!   (normal, thrown, caught in this frame) can observe a stale value in it. Two such slots of the
//!   same kind and storage type can therefore be one slot whenever their instruction ranges
//!   inside a block do not overlap, in this block or any other.
//! - Slots with any other reference (ref-cell ops, iterator state, terminators, parameters,
//!   explicit cleanup exclusions) are left alone, and so is a function that can run dynamic eval,
//!   which observes the frame without naming slots.
//! - The merged-away slot keeps its table entry but is never stored, so frame discovery omits it
//!   from the epilogue cleanup.
//! - Cost: this runs over every function of a module (tens of thousands for a framework), so it
//!   is two linear scans over the instruction table with dense per-slot vectors, no hashing, and
//!   a first gate that leaves a function with fewer than two hidden temporaries untouched.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::ir::{Function, Immediate, IrType, LocalKind, LocalSlotId, Op};
use crate::types::PhpType;

use super::driver::IrPass;

/// Coalesces non-overlapping straight-line hidden temporaries into shared slots.
pub struct TempSlotCoalesce;

#[cfg(test)]
thread_local! {
    /// Work units of the last runs on this thread: one per instruction visited and one per
    /// representative probed, so a test can show the cost grows linearly with the temps.
    pub(crate) static COALESCE_WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts one unit of work for the complexity test; free in a normal build.
#[inline(always)]
fn count_work(_units: usize) {
    #[cfg(test)]
    COALESCE_WORK.with(|work| work.set(work.get() + _units as u64));
}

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
        let slot_count = function.locals.len();
        let mut eligible = vec![false; slot_count];
        let mut excluded = vec![false; slot_count];
        let mut candidates = 0usize;
        for local in &function.locals {
            let index = local.id.as_raw() as usize;
            if let Some(owner) = local.ref_cell_owner {
                excluded[owner.as_raw() as usize] = true;
                excluded[index] = true;
            }
            if matches!(local.kind, LocalKind::HiddenTemp | LocalKind::OwnedTemp)
                && !local.is_reference_argument_owner
            {
                eligible[index] = true;
                candidates += 1;
            }
        }
        if candidates < 2 {
            return false;
        }
        for slot in function
            .no_epilogue_cleanup_slots
            .iter()
            .chain(function.by_ref_argument_param_slots.iter())
        {
            excluded[slot.as_raw() as usize] = true;
        }
        for parameter in 0..function.params.len().min(slot_count) {
            excluded[parameter] = true;
        }

        // Scan 1: every instruction once. Counts the references each slot has anywhere (so a
        // slot named by an instruction that sits in no block is noticed), excludes every slot a
        // pair or iterator immediate names, and bails out of dynamic-eval functions.
        let mut total_refs = vec![0u32; slot_count];
        for inst in &function.instructions {
            count_work(1);
            match inst.immediate {
                Some(Immediate::LocalSlot(slot)) => total_refs[slot.as_raw() as usize] += 1,
                Some(Immediate::LocalSlotPair { first, second }) => {
                    excluded[first.as_raw() as usize] = true;
                    excluded[second.as_raw() as usize] = true;
                }
                Some(Immediate::IterStart(metadata)) => {
                    for slot in metadata.local_slots() {
                        excluded[slot.as_raw() as usize] = true;
                    }
                }
                Some(Immediate::ProfiledData { .. }) if inst.op == Op::LanguageConstructCall => {
                    return false;
                }
                _ => {}
            }
        }

        // Scan 2: the references of each candidate, in program order, per block.
        let mut references: Vec<Vec<(u32, u32, Op)>> = vec![Vec::new(); slot_count];
        for (block_index, block) in function.blocks.iter().enumerate() {
            for (position, inst_id) in block.instructions.iter().enumerate() {
                count_work(1);
                let Some(inst) = function.instruction(*inst_id) else { continue };
                if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
                    let index = slot.as_raw() as usize;
                    if eligible[index] {
                        references[index].push((block_index as u32, position as u32, inst.op));
                    }
                }
            }
        }

        let mut lifetimes = Vec::new();
        for index in 0..slot_count {
            if !eligible[index] || excluded[index] || references[index].is_empty() {
                continue;
            }
            let refs = &references[index];
            // A reference outside every block (a neutralized instruction keeps its immediate)
            // keeps the slot out.
            if refs.len() as u32 != total_refs[index] || !is_straight_line(function, refs) {
                continue;
            }
            lifetimes.push(Lifetime {
                slot: LocalSlotId::from_raw(index as u32),
                block: refs[0].0,
                start: refs[0].1,
                end: refs[refs.len() - 1].1,
            });
        }
        if lifetimes.len() < 2 {
            return false;
        }
        lifetimes.sort_unstable_by_key(|lifetime| (lifetime.block, lifetime.start, lifetime.slot));

        let renames = assign_shared_slots(function, &lifetimes);
        if renames.iter().all(Option::is_none) {
            return false;
        }
        for inst in &mut function.instructions {
            if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
                if let Some(target) = renames[slot.as_raw() as usize] {
                    inst.immediate = Some(Immediate::LocalSlot(target));
                }
            }
        }
        // The rewrite is a pure renaming that runs last and exposes nothing to any other pass.
        // Reporting a change would make the driver run EVERY finalizer over the function again
        // (its fixed-point loop repeats the whole list), which cost an eighth of the skeleton's
        // codegen time for no effect.
        false
    }
}

/// One slot's single straight-line life inside one block.
struct Lifetime {
    slot: LocalSlotId,
    block: u32,
    /// Positions of the first and last reference in the block's instruction list.
    start: u32,
    end: u32,
}

/// Checks `store, push, loads*, pop, release|unset` (or the staged `push, store, loads*, pop,
/// release|unset`) inside one block, with only `nop` between the store and the push of the first
/// form, so no throwing instruction can run while the slot holds an unpublished value.
fn is_straight_line(function: &Function, refs: &[(u32, u32, Op)]) -> bool {
    if refs.len() < 4 {
        return false;
    }
    let block = refs[0].0;
    if refs.iter().any(|(candidate, _, _)| *candidate != block) {
        return false;
    }
    let ops = |index: usize| refs[index].2;
    let last = refs.len() - 1;
    if ops(last - 1) != Op::PopCallOperandOwner
        || !matches!(ops(last), Op::ReleaseLocalSlot | Op::UnsetLocal)
    {
        return false;
    }
    let middle = &refs[..last - 1];
    match middle[0].2 {
        // A rooted operand: stored, then published at once. Only inert instructions may sit
        // between the store and the publication of its record.
        Op::StoreLocal => {
            middle[1].2 == Op::PushCallOperandOwner
                && middle[2..].iter().all(|(_, _, op)| *op == Op::LoadLocal)
                && {
                    let instructions = &function.blocks[block as usize].instructions;
                    (middle[0].1 + 1..middle[1].1).all(|position| {
                        function
                            .instruction(instructions[position as usize])
                            .is_some_and(|inst| inst.op == Op::Nop)
                    })
                }
        }
        // A staged result: the empty slot is published first, the owned result moved in once.
        Op::PushCallOperandOwner => {
            middle[1..].iter().filter(|(_, _, op)| *op == Op::StoreLocal).count() == 1
                && middle[1..]
                    .iter()
                    .all(|(_, _, op)| matches!(op, Op::StoreLocal | Op::LoadLocal))
        }
        _ => false,
    }
}

/// One group of slots that may share storage: same kind and storage type.
struct Group {
    kind: LocalKind,
    ir_type: IrType,
    php_type: PhpType,
    /// Representative slots, in creation order; a lifetime takes the lowest-numbered free one.
    representatives: Vec<LocalSlotId>,
    /// Indices of representatives free in the current block (a min-heap on the index).
    free: BinaryHeap<Reverse<usize>>,
    /// Representatives busy in the current block as `(last position, index)`, earliest first.
    busy: BinaryHeap<Reverse<(u32, usize)>>,
    /// The block the `busy` and `free` sets describe.
    block: u32,
}

impl Group {
    /// Moves every representative whose lifetime ended before `start` back to the free set; a
    /// new block frees all of them, since every slot is empty at a block boundary.
    fn release_before(&mut self, block: u32, start: u32) {
        if self.block != block {
            self.block = block;
            while let Some(Reverse((_, index))) = self.busy.pop() {
                count_work(1);
                self.free.push(Reverse(index));
            }
            return;
        }
        while let Some(&Reverse((end, index))) = self.busy.peek() {
            if end >= start {
                break;
            }
            count_work(1);
            self.busy.pop();
            self.free.push(Reverse(index));
        }
    }
}

/// Interval colouring per group over lifetimes sorted by (block, start). The first slot of a
/// colour is the representative every later slot of that colour is renamed onto, and a lifetime
/// takes the lowest-numbered representative that is free, exactly as a first-fit scan of the
/// representatives would, but through two heaps so the work stays logarithmic per lifetime
/// however many temporaries are live together (a dumped container keeps thousands).
fn assign_shared_slots(function: &Function, lifetimes: &[Lifetime]) -> Vec<Option<LocalSlotId>> {
    let mut renames = vec![None; function.locals.len()];
    let mut groups: Vec<Group> = Vec::new();
    for lifetime in lifetimes {
        let Some(local) = function.locals.get(lifetime.slot.as_raw() as usize) else { continue };
        let found = groups.iter().position(|group| {
            count_work(1);
            group.kind == local.kind
                && group.ir_type == local.ir_type
                && group.php_type == local.php_type
        });
        let group = match found {
            Some(index) => &mut groups[index],
            None => {
                groups.push(Group {
                    kind: local.kind,
                    ir_type: local.ir_type,
                    php_type: local.php_type.clone(),
                    representatives: Vec::new(),
                    free: BinaryHeap::new(),
                    busy: BinaryHeap::new(),
                    block: u32::MAX,
                });
                groups.last_mut().expect("group was just pushed")
            }
        };
        group.release_before(lifetime.block, lifetime.start);
        count_work(1);
        let representative = match group.free.pop() {
            Some(Reverse(index)) => {
                renames[lifetime.slot.as_raw() as usize] = Some(group.representatives[index]);
                index
            }
            None => {
                group.representatives.push(lifetime.slot);
                group.representatives.len() - 1
            }
        };
        group.busy.push(Reverse((lifetime.end, representative)));
    }
    renames
}
