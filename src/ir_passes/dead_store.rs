//! Purpose:
//! CFG-aware dead store elimination over PHP local slots. Removes `store_local`
//! instructions whose stored value is never read on any path before the slot is
//! overwritten or the function exits.
//!
//! Called from:
//! - The fixed-point pass driver in `crate::ir_passes::driver`.
//!
//! Key details:
//! - Only non-refcounted (`!php_type_needs_lifetime_tracking`) `PhpLocal` slots
//!   that are exclusively accessed through plain `load_local`/`store_local` are
//!   eligible. Assignment lowering wraps refcounted slots with separate
//!   `acquire`/`release` instructions, so dropping a refcounted store in
//!   isolation would unbalance reference counts; scalar slots carry no such
//!   ownership ops and their scope-exit cleanup is a no-op, so removing a dead
//!   scalar store is refcount-neutral and behavior-preserving.
//! - This complements the peephole pass's per-block, value-equality store
//!   forwarding: this pass is liveness-based and crosses block boundaries, so it
//!   removes a store of a *different* value whose result is never observed.
//! - Stores are neutralized to `nop` rather than physically removed, keeping the
//!   instruction/value tables stable for the validator and later passes.
//! - Dynamic eval observes the PHP frame without explicit slot operands, so its
//!   functions keep all scalar stores.

use std::collections::{HashMap, HashSet};

use crate::ir::{
    DataPool, Function, Immediate, InstId, LocalKind, LocalSlotId, Op, Ownership, Value,
};

use super::cfg::successors;
use super::driver::IrPass;
use super::rewrite::neutralize_to_nop;

/// Liveness-based dead store elimination over scalar PHP local slots.
pub struct DeadStore;

impl IrPass for DeadStore {
    /// Returns the stable pass name used in driver diagnostics.
    fn name(&self) -> &'static str {
        "dead-store"
    }

    /// Neutralizes dead scalar `store_local` instructions and reports whether any
    /// store changed. The literal pool is unused because the pass never
    /// materializes new constants.
    fn run(&self, function: &mut Function, data: &mut DataPool) -> bool {
        let eligible = eligible_slots(function, data);
        if eligible.is_empty() {
            return false;
        }
        let dead = collect_dead_stores(function, &eligible);
        if dead.is_empty() {
            return false;
        }
        for inst_id in dead {
            if let Some(inst) = function.instruction_mut(inst_id) {
                neutralize_to_nop(inst);
            }
        }
        true
    }
}

/// Returns the set of local slots that are safe to reason about for dead store
/// elimination.
///
/// A slot qualifies when it is an ordinary `PhpLocal`, its storage type needs no
/// lifetime tracking (so no `acquire`/`release` ownership ops surround its
/// stores), and every instruction naming the slot is a plain `load_local` or
/// `store_local`. Any other slot-naming op (ref-cell promote/alias/release,
/// `unset_local`, `zero_local_slot`, static-local or global access, list unpack, …)
/// makes the slot ineligible because it could read or alias the slot in a way this
/// pass does not model.
fn eligible_slots(function: &Function, data: &DataPool) -> HashSet<LocalSlotId> {
    if super::local_scope::has_dynamic_eval(function) {
        return HashSet::new();
    }
    let mut eligible: HashSet<LocalSlotId> = function
        .locals
        .iter()
        .filter(|local| local.kind == LocalKind::PhpLocal)
        .filter(|local| !Ownership::php_type_needs_lifetime_tracking(&local.php_type))
        .map(|local| local.id)
        .collect();
    if eligible.is_empty() {
        return eligible;
    }

    for inst in &function.instructions {
        if matches!(inst.op, Op::LoadLocal | Op::StoreLocal) {
            continue;
        }
        for slot in immediate_slots(inst.immediate.as_ref()) {
            eligible.remove(&slot);
        }
    }
    if eligible.is_empty() {
        return eligible;
    }

    exclude_address_escaping_slots(function, &mut eligible);
    exclude_eval_literal_read_slots(function, data, &mut eligible);
    eligible
}

/// Drops slots read implicitly by literal `eval` calls from dead-store eligibility.
///
/// Direct eval AOT read-param lowering materializes those slot loads in codegen
/// rather than as explicit EIR `LoadLocal` instructions, so the liveness scan
/// cannot see them. Excluding the known read names keeps stores that feed the
/// eval fragment alive while leaving ordinary scalar locals eligible.
fn exclude_eval_literal_read_slots(
    function: &Function,
    data: &DataPool,
    eligible: &mut HashSet<LocalSlotId>,
) {
    for slot in eval_literal_read_slots(function, data) {
        eligible.remove(&slot);
    }
}

/// Returns the local slots a literal `eval` call reads by name, without naming them as operands.
pub(super) fn eval_literal_read_slots(function: &Function, data: &DataPool) -> Vec<LocalSlotId> {
    let mut read = Vec::new();
    // Every slot carrying a name answers for it: names are not unique across slots, and the one
    // eval codegen reads is decided there, so protecting only one of them could drop the other's
    // store.
    let mut slots_by_name: HashMap<String, Vec<LocalSlotId>> = HashMap::new();
    for local in &function.locals {
        if let Some(name) = &local.name {
            slots_by_name.entry(name.clone()).or_default().push(local.id);
        }
    }
    if slots_by_name.is_empty() {
        return read;
    }

    for inst in &function.instructions {
        if inst.op != Op::EvalLiteralCall {
            continue;
        }
        let (data_id, strict_php) = match inst.immediate {
            Some(Immediate::Data(data_id)) => (data_id, false),
            Some(Immediate::ProfiledData {
                data: data_id,
                strict_php,
                ..
            }) => (data_id, strict_php),
            _ => continue,
        };
        let Some(fragment) = data.strings.get(data_id.as_raw() as usize) else {
            continue;
        };
        let plan = crate::eval_aot::plan_literal_fragment_with_static_calls(
            fragment,
            strict_php,
            |_, _| false,
        );
        for name in plan.reads() {
            if let Some(slots) = slots_by_name.get(name) {
                read.extend(slots.iter().copied());
            }
        }
    }
    read
}

/// Drops slots whose loaded value can be reinterpreted as the slot's address.
///
/// A by-reference call argument or closure capture aliases the underlying slot:
/// codegen resolves the argument value back to its defining `load_local` and
/// passes the slot's address, so the callee can read or mutate the slot through
/// the alias. That makes every store to the slot observable, which this pass's
/// forward `load_local`-only liveness cannot see. The judgement itself lives in
/// `super::by_ref_alias`, shared with `super::immutable_local_loads`, which needs
/// exactly the same exclusion for its own (otherwise unsound) immutability proof.
fn exclude_address_escaping_slots(function: &Function, eligible: &mut HashSet<LocalSlotId>) {
    for slot in super::by_ref_alias::address_escaping_slots(function) {
        eligible.remove(&slot);
    }
}

/// Returns the local slots named by an instruction immediate, covering both the
/// single-slot and slot-pair (ref-cell) immediate shapes.
fn immediate_slots(immediate: Option<&Immediate>) -> Vec<LocalSlotId> {
    match immediate {
        Some(Immediate::LocalSlot(slot)) => vec![*slot],
        Some(Immediate::LocalSlotPair { first, second })
        | Some(Immediate::PropertyRefCell { first, second, .. }) => vec![*first, *second],
        Some(Immediate::IterStart(metadata)) => metadata.local_slots().collect(),
        _ => Vec::new(),
    }
}

/// Returns the eligible local slot loaded or stored by an instruction, if any.
fn instruction_slot(
    function: &Function,
    inst_id: InstId,
    eligible: &HashSet<LocalSlotId>,
) -> Option<(Op, LocalSlotId)> {
    let inst = function.instruction(inst_id)?;
    let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
        return None;
    };
    if !eligible.contains(&slot) {
        return None;
    }
    match inst.op {
        Op::LoadLocal | Op::StoreLocal => Some((inst.op, slot)),
        _ => None,
    }
}

/// Whether an instruction can transfer control to a catch handler in this function.
///
/// The CFG walk sees terminator successors only, so a `may_throw` instruction inside a
/// `try` must conservatively make every eligible slot live at that point. Otherwise a
/// later store on the normal path can incorrectly make the value observed by the catch
/// handler look dead.
fn instruction_may_reach_a_handler(function: &Function, inst_id: InstId) -> bool {
    function
        .instruction(inst_id)
        .is_some_and(|inst| inst.effects.contains(crate::ir::Effects::MAY_THROW))
}

/// Returns whether this function installs a catch handler.
fn function_has_handler(function: &Function) -> bool {
    function
        .instructions
        .iter()
        .any(|inst| inst.op == Op::TryPushHandler)
}

/// Computes per-block slot live-in sets via backward dataflow to a fixed point.
///
/// A slot is live entering a block when it may be read before the next store on
/// some path. Block live-out is the union of successor live-in sets; the backward
/// walk over a block then gens a slot at each `load_local` and kills it at each
/// `store_local`. The CFG is small, so repeated full sweeps converge without an
/// explicit worklist. Throwing instructions inside a handled function also make
/// every eligible slot live because the handler can observe the current value.
fn compute_slot_live_in(
    function: &Function,
    eligible: &HashSet<LocalSlotId>,
) -> HashMap<crate::ir::BlockId, HashSet<LocalSlotId>> {
    let mut live_in: HashMap<crate::ir::BlockId, HashSet<LocalSlotId>> = function
        .blocks
        .iter()
        .map(|block| (block.id, HashSet::new()))
        .collect();

    let handled = function_has_handler(function);
    let mut changed = true;
    while changed {
        changed = false;
        for block in function.blocks.iter().rev() {
            let mut live = block_live_out(block, &live_in, eligible, handled);
            for &inst_id in block.instructions.iter().rev() {
                if handled && instruction_may_reach_a_handler(function, inst_id) {
                    live.extend(eligible.iter().copied());
                    continue;
                }
                match instruction_slot(function, inst_id, eligible) {
                    Some((Op::StoreLocal, slot)) => {
                        live.remove(&slot);
                    }
                    Some((Op::LoadLocal, slot)) => {
                        live.insert(slot);
                    }
                    _ => {}
                }
            }
            if live != live_in[&block.id] {
                live_in.insert(block.id, live);
                changed = true;
            }
        }
    }
    live_in
}

/// Returns the slots live on exit from a block.
///
/// This is normally the union of successor live-in sets. A literal `throw` inside a
/// handled function also makes every eligible slot live because the terminator's catch
/// edge is implicit and therefore absent from [`successors`].
fn block_live_out(
    block: &crate::ir::BasicBlock,
    live_in: &HashMap<crate::ir::BlockId, HashSet<LocalSlotId>>,
    eligible: &HashSet<LocalSlotId>,
    handled: bool,
) -> HashSet<LocalSlotId> {
    let mut live = HashSet::new();
    if let Some(term) = block.terminator.as_ref() {
        if handled && matches!(term, crate::ir::Terminator::Throw { .. }) {
            live.extend(eligible.iter().copied());
        }
        for succ in successors(term) {
            if let Some(succ_live) = live_in.get(&succ) {
                live.extend(succ_live.iter().copied());
            }
        }
    }
    live
}

/// Finds every `store_local` whose stored value is dead: the slot is not live
/// immediately after the store, so the value is overwritten or the function
/// exits before any read.
fn collect_dead_stores(function: &Function, eligible: &HashSet<LocalSlotId>) -> Vec<InstId> {
    let live_in = compute_slot_live_in(function, eligible);
    let handled = function_has_handler(function);
    let mut dead = Vec::new();
    for block in &function.blocks {
        let mut live = block_live_out(block, &live_in, eligible, handled);
        for &inst_id in block.instructions.iter().rev() {
            // The same rule the live-in fixpoint used. Applying it in only one
            // of the two walks would leave them describing different programs.
            if handled && instruction_may_reach_a_handler(function, inst_id) {
                live.extend(eligible.iter().copied());
                continue;
            }
            match instruction_slot(function, inst_id, eligible) {
                Some((Op::StoreLocal, slot)) => {
                    if !live.contains(&slot) && store_value_is_non_heap(function, inst_id) {
                        dead.push(inst_id);
                    }
                    // The store fully overwrites the slot, so any earlier store
                    // to it (with no intervening read) is dead too.
                    live.remove(&slot);
                }
                Some((Op::LoadLocal, slot)) => {
                    live.insert(slot);
                }
                _ => {}
            }
        }
    }
    dead
}

/// Returns true when a `store_local`'s value operand has non-heap ownership.
///
/// Eligible slots are already restricted to non-lifetime-tracked storage, so the
/// stored value is expected to be a scalar; this guards against an unexpected
/// owning value reaching a scalar slot, which would make dropping the store
/// leak the value.
fn store_value_is_non_heap(function: &Function, inst_id: InstId) -> bool {
    let Some(inst) = function.instruction(inst_id) else {
        return false;
    };
    let Some(&value) = inst.operands.first() else {
        return false;
    };
    function
        .value(value)
        .map(|v: &Value| v.ownership == Ownership::NonHeap)
        .unwrap_or(false)
}
