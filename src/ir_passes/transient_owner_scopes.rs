//! Purpose:
//! Recognizes complete block-local owner scopes used to protect one temporary value.
//!
//! Called from:
//! - Numeric and loop representation passes that may erase a proven scalar temporary.
//!
//! Key details:
//! - A scope is accepted only when one private slot has exactly one store, push, pop and retirement.
//! - The same slot may host independent complete scopes in mutually exclusive blocks.
//! - Cross-block lifetimes, incomplete scopes and otherwise-addressed slots fail closed.

use std::collections::HashSet;

use crate::ir::{
    BlockId, Function, Immediate, InstId, LocalKind, LocalSlotId, Op, ValueDef, ValueId,
};

/// One complete temporary owner publication and retirement in a single basic block.
#[derive(Clone)]
pub(super) struct TransientOwnerScope {
    pub(super) block: BlockId,
    pub(super) slot: LocalSlotId,
    pub(super) store: InstId,
    operations: [InstId; 4],
}

impl TransientOwnerScope {
    /// Iterates over the store, publication, detachment and retirement instructions.
    pub(super) fn operations(&self) -> impl Iterator<Item = InstId> + '_ {
        self.operations.iter().copied()
    }

    /// Returns the transparent owner-copy chain from this scope's stored value to `source`.
    pub(super) fn forwarding_chain_to(
        &self,
        function: &Function,
        source: ValueId,
    ) -> Option<Vec<InstId>> {
        let mut value = *function.instruction(self.store)?.operands.first()?;
        let mut chain = Vec::new();
        for _ in 0..8 {
            if value == source {
                return Some(chain);
            }
            let ValueDef::Instruction { block, inst, .. } = function.value(value)?.def else {
                return None;
            };
            let producer = function.instruction(inst)?;
            if block != self.block
                || !matches!(
                    producer.op,
                    Op::Acquire | Op::Move | Op::Borrow | Op::EnsureOwned | Op::MixedClone
                )
                || producer.immediate.is_some()
                || producer.operands.len() != 1
            {
                return None;
            }
            chain.push(inst);
            value = producer.operands[0];
        }
        None
    }

    /// Returns the forwarding chain only when none of its temporary results escape this scope.
    pub(super) fn exclusive_forwarding_chain_to(
        &self,
        function: &Function,
        source: ValueId,
    ) -> Option<Vec<InstId>> {
        let chain = self.forwarding_chain_to(function, source)?;
        let mut allowed = self.operations.iter().copied().collect::<HashSet<_>>();
        allowed.extend(chain.iter().copied());
        for id in &chain {
            let result = function.instruction(*id)?.result?;
            if function.instructions.iter().enumerate().any(|(raw, instruction)| {
                instruction.operands.contains(&result)
                    && !allowed.contains(&InstId::from_raw(raw as u32))
            }) || function
                .blocks
                .iter()
                .filter_map(|block| block.terminator.as_ref())
                .any(|terminator| terminator.used_values().contains(&result))
            {
                return None;
            }
        }
        Some(chain)
    }
}

/// Collects every complete private owner scope in the function.
pub(super) fn collect(function: &Function) -> Vec<TransientOwnerScope> {
    collect_with_retirement(function, Op::ReleaseLocalSlot)
}

/// Finds move-only pins that give the stored owner back to SSA on success.
pub(super) fn pins(function: &Function) -> Vec<TransientOwnerScope> {
    collect_with_retirement(function, Op::UnsetLocal)
}

/// Collects scopes with exactly the requested retirement protocol.
fn collect_with_retirement(function: &Function, retirement: Op) -> Vec<TransientOwnerScope> {
    if !function.locals.iter().any(|local| owner_slot(local.kind)) {
        return Vec::new();
    }
    let mut mentions = vec![ScopeMentions::default(); function.locals.len()];
    let mut touched = Vec::new();
    let mut scopes = Vec::new();
    for block in &function.blocks {
        for &id in &block.instructions {
            let Some(inst) = function.instruction(id) else { continue };
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else { continue };
            let index = slot.as_raw() as usize;
            if !function.locals.get(index).is_some_and(|local| owner_slot(local.kind)) {
                continue;
            }
            if mentions[index].ids[0].is_none() {
                touched.push(slot);
            }
            mentions[index].push(id);
        }
        for slot in touched.drain(..) {
            let scope = std::mem::take(&mut mentions[slot.as_raw() as usize]);
            scopes.extend(scope.complete(function, block.id, slot, retirement));
        }
    }
    // Keep the previous slot-then-block order for consumers that examine overlapping scopes.
    scopes.sort_unstable_by_key(|scope| (scope.slot.as_raw(), scope.block.as_raw()));
    scopes
}

/// Returns the complete private owner scope whose publication store is `store`.
pub(super) fn for_store(function: &Function, store: InstId) -> Option<TransientOwnerScope> {
    let instruction = function.instruction(store)?;
    let Some(Immediate::LocalSlot(slot)) = instruction.immediate else {
        return None;
    };
    let block = function
        .blocks
        .iter()
        .find(|block| block.instructions.contains(&store))?
        .id;
    let scope = scope_for_block_slot(function, block, slot)?;
    (scope.store == store).then_some(scope)
}

/// Validates the complete operation inventory of one private owner slot.
fn scope_for_block_slot(
    function: &Function,
    block: BlockId,
    slot: LocalSlotId,
) -> Option<TransientOwnerScope> {
    let local = function.locals.get(slot.as_raw() as usize)?;
    if !owner_slot(local.kind) {
        return None;
    }
    let mut mentions = ScopeMentions::default();
    for &id in &function.block(block)?.instructions {
        let inst = function.instruction(id)?;
        if inst.immediate == Some(Immediate::LocalSlot(slot)) {
            mentions.push(id);
        }
    }
    mentions.complete(function, block, slot, Op::ReleaseLocalSlot)
}

/// Only temporary frame slots are private to the ownership protocol.
fn owner_slot(kind: LocalKind) -> bool {
    matches!(kind, LocalKind::HiddenTemp | LocalKind::OwnedTemp)
}

/// Tracks the entire inventory, including extra mentions that invalidate a scope.
#[derive(Clone, Copy, Default)]
struct ScopeMentions {
    ids: [Option<InstId>; 4],
    overflow: bool,
}

impl ScopeMentions {
    /// Records a slot mention in block order.
    fn push(&mut self, id: InstId) {
        if let Some(slot) = self.ids.iter_mut().find(|entry| entry.is_none()) {
            *slot = Some(id);
        } else {
            self.overflow = true;
        }
    }

    /// Accepts exactly one publication, registration, detachment and retirement.
    fn complete(
        self,
        function: &Function,
        block: BlockId,
        slot: LocalSlotId,
        retirement: Op,
    ) -> Option<TransientOwnerScope> {
        let [Some(first), Some(second), Some(pop), Some(release)] = self.ids else {
            return None;
        };
        if self.overflow
            || function.instruction(pop)?.op != Op::PopCallOperandOwner
            || function.instruction(release)?.op != retirement
            || (retirement == Op::UnsetLocal
                && function.locals.get(slot.as_raw() as usize)?.kind != LocalKind::OwnedTemp)
        {
            return None;
        }
        let store = match (function.instruction(first)?.op, function.instruction(second)?.op) {
            (Op::StoreLocal, Op::PushCallOperandOwner) => first,
            (Op::PushCallOperandOwner, Op::StoreLocal) => second,
            _ => return None,
        };
        Some(TransientOwnerScope { block, slot, store, operations: [first, second, pop, release] })
    }
}
