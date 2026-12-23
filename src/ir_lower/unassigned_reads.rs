//! Purpose:
//! Finds locals whose PHP value is read on a path that never assigned them.
//!
//! Called from:
//! - `numeric_storage::lower_body` after the first lowering of a body.
//!
//! Key details:
//! - PHP reads such a local as `null`. A concrete slot is zeroed by the prologue, and zero is a
//!   real value of its type (`""` may be a null pointer, `0.0`, `false`), so only boxed storage
//!   can answer. The caller replays the body with these locals `Mixed` from their first store.
//! - An unassigned scalar reads as zero, which arithmetic, comparison and truthiness cannot tell
//!   from `null`. Boxing one costs an allocation per store, so it needs a use that can.
//! - Definite assignment is computed on the lowered CFG. The facts lowering tracks as it goes
//!   describe the path lowered last, not every path into a loop exit or a skipped `&&` operand.
//! - A handler is entered from any point of its body, so it receives the state at its push.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::ir::{BlockId, Function, Immediate, InstId, Instruction, LocalKind, LocalSlotId, Op,
    RuntimeCallTarget, RuntimeFnId, Terminator, ValueId};
use crate::types::PhpType;
use super::context::LoweringContext;

/// Returns the storage epochs, by name, that a value read may observe before any assignment.
///
/// Loads that already yield `null` from boxed or tagged storage are left out. A store on another
/// path may have boxed the slot while this load still unboxes to the type its own path stored, so
/// the loaded type counts as well as the storage.
pub(super) fn bindings(
    ctx: &LoweringContext<'_, '_>,
    assigned_on_entry: &HashSet<LocalSlotId>,
) -> HashMap<String, HashSet<usize>> {
    let function = ctx.builder.function();
    let mut loads: HashSet<InstId> = ctx.local_value_loads.iter().copied()
        .filter(|id| loses_null(function, *id)
            && loaded_slot(function, *id).is_some_and(|slot| !assigned_on_entry.contains(&slot)))
        .collect();
    let mut bindings: HashMap<String, HashSet<usize>> = HashMap::new();
    if loads.is_empty() {
        return bindings;
    }
    retain_null_observing_scalars(function, &mut loads);
    let candidates = loads.iter().filter_map(|id| loaded_slot(function, *id)).collect();
    for slot in read_before_assignment(function, &candidates, &loads) {
        if let Some((name, ordinal)) = super::numeric_storage::binding(ctx, slot) {
            bindings.entry(name).or_default().insert(ordinal);
        }
    }
    bindings
}

/// Returns whether storage of this PHP type has no representation for `null`.
fn lacks_null(ty: &PhpType) -> bool {
    !matches!(ty.codegen_repr(),
        PhpType::Mixed | PhpType::TaggedScalar | PhpType::Void | PhpType::Never)
}

/// Returns whether a load of a PHP local reads or yields a type that cannot be `null`.
fn loses_null(function: &Function, id: InstId) -> bool {
    let Some(local) = loaded_slot(function, id)
        .and_then(|slot| function.locals.get(slot.as_raw() as usize)) else { return false };
    local.kind == LocalKind::PhpLocal
        && (lacks_null(&local.php_type)
            || function.instruction(id).is_some_and(|inst| lacks_null(&inst.result_php_type)))
}

/// Drops the scalar loads whose every use treats zero and `null` alike.
///
/// A use that only shows the difference in its output (printing, storing, returning) counts
/// unless the slot is assigned inside a loop: boxing every iteration to cover a loop that never
/// ran would slow each one that did. A direct test for `null` always counts.
fn retain_null_observing_scalars(function: &Function, loads: &mut HashSet<InstId>) {
    let scalar = |id: &InstId| function.instruction(*id).is_some_and(|inst|
        matches!(inst.result_php_type.codegen_repr(), PhpType::Int | PhpType::Float | PhpType::Bool));
    let values: HashMap<ValueId, InstId> = loads.iter().filter(|id| scalar(id))
        .filter_map(|id| Some((function.instruction(*id)?.result?, *id))).collect();
    if values.is_empty() {
        return;
    }
    let looped = super::numeric_storage::slots_stored_in_cycles(function);
    let mut observing = HashSet::new();
    for block in &function.blocks {
        for inst in block.instructions.iter().filter_map(|id| function.instruction(*id)) {
            let observation = null_observation(inst);
            for id in inst.operands.iter().filter_map(|operand| values.get(operand)) {
                let in_loop = loaded_slot(function, *id).is_some_and(|slot| looped.contains(&slot));
                if observation == NullObservation::Tested
                    || (observation == NullObservation::Shown && !in_loop)
                {
                    observing.insert(*id);
                }
            }
        }
        if let Some(Terminator::Return { value: Some(value) }) = &block.terminator {
            if let Some(id) = values.get(value) {
                if loaded_slot(function, *id).is_some_and(|slot| !looped.contains(&slot)) {
                    observing.insert(*id);
                }
            }
        }
    }
    loads.retain(|id| !scalar(id) || observing.contains(id));
}

/// How an instruction's result depends on an operand being `null` rather than zero.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NullObservation {
    /// Zero and `null` give the same result.
    None,
    /// The value is printed, stored or passed on, so `null` would be visible later.
    Shown,
    /// The instruction asks for the value's type or presence.
    Tested,
}

/// Classifies one instruction; an unlisted operation is taken to show the value.
fn null_observation(inst: &Instruction) -> NullObservation {
    match inst.op {
        Op::IsNull | Op::TypePredicate | Op::LanguageConstructCall | Op::StrictEq
        | Op::StrictNotEq | Op::MixedBox => NullObservation::Tested,
        Op::RuntimeCall if matches!(inst.immediate, Some(Immediate::RuntimeCall(
            RuntimeCallTarget::Function(RuntimeFnId::Gettype | RuntimeFnId::VarDump)))) =>
            NullObservation::Tested,
        Op::IAdd | Op::ISub | Op::IMul | Op::IOverflows | Op::ICheckedAdd | Op::ICheckedSub
        | Op::ICheckedMul | Op::ICheckedAddToInt | Op::ICheckedSubToInt | Op::ICheckedMulToInt
        | Op::ICheckedNumericChainToInt | Op::ICheckedPow | Op::IDiv | Op::ISDiv | Op::ISMod
        | Op::IPow | Op::INeg | Op::IBitAnd | Op::IBitOr | Op::IBitXor | Op::IBitNot | Op::IShl
        | Op::IShrA | Op::FAdd | Op::FSub | Op::FMul | Op::FDiv | Op::FPow | Op::FNeg
        | Op::MixedNumericBinop | Op::ICmp | Op::FCmp | Op::IsTruthy | Op::IToF | Op::FToI =>
            NullObservation::None,
        _ => NullObservation::Shown,
    }
}

/// Returns the slot a `load_local` reads, or `None` for any other instruction.
fn loaded_slot(function: &Function, id: InstId) -> Option<LocalSlotId> {
    let inst = function.instruction(id)?;
    match (inst.op, &inst.immediate) {
        (Op::LoadLocal, Some(Immediate::LocalSlot(slot))) => Some(*slot),
        _ => None,
    }
}

/// Returns the candidate slots some recorded load reaches without an assignment on every path.
fn read_before_assignment(
    function: &Function,
    candidates: &HashSet<LocalSlotId>,
    loads: &HashSet<InstId>,
) -> HashSet<LocalSlotId> {
    // `None` is an unvisited block; a visited one holds the slots assigned on every edge so far.
    let mut inputs: Vec<Option<HashSet<LocalSlotId>>> = vec![None; function.blocks.len()];
    inputs[function.entry.as_raw() as usize] = Some(HashSet::new());
    let mut worklist = VecDeque::from([function.entry]);
    while let Some(id) = worklist.pop_front() {
        let block = &function.blocks[id.as_raw() as usize];
        let mut state = inputs[id.as_raw() as usize].clone().expect("a queued block has an input");
        for &inst in &block.instructions {
            if let Some(handler) = pushed_handler(function, inst) {
                meet(&mut inputs, &mut worklist, handler, &state);
            }
            transfer(function, inst, candidates, &mut state);
        }
        for successor in block.terminator.as_ref().map(crate::ir_passes::successors).unwrap_or_default() {
            meet(&mut inputs, &mut worklist, successor, &state);
        }
    }
    let mut unassigned = HashSet::new();
    for block in &function.blocks {
        let Some(mut state) = inputs[block.id.as_raw() as usize].clone() else { continue };
        for &inst in &block.instructions {
            if loads.contains(&inst) {
                unassigned.extend(loaded_slot(function, inst)
                    .filter(|slot| candidates.contains(slot) && !state.contains(slot)));
            }
            transfer(function, inst, candidates, &mut state);
        }
    }
    unassigned
}

/// Intersects `state` into a block's input and queues the block when that input shrank.
fn meet(
    inputs: &mut [Option<HashSet<LocalSlotId>>],
    worklist: &mut VecDeque<BlockId>,
    target: BlockId,
    state: &HashSet<LocalSlotId>,
) {
    let Some(input) = inputs.get_mut(target.as_raw() as usize) else { return };
    let changed = match input {
        Some(input) => {
            let before = input.len();
            input.retain(|slot| state.contains(slot));
            input.len() != before
        }
        None => {
            *input = Some(state.clone());
            true
        }
    };
    if changed {
        worklist.push_back(target);
    }
}

/// Returns the catch-dispatch block a `try_push_handler` installs.
fn pushed_handler(function: &Function, id: InstId) -> Option<BlockId> {
    let inst = function.instruction(id)?;
    match (inst.op, &inst.immediate) {
        (Op::TryPushHandler, Some(Immediate::I64(token))) => {
            u32::try_from(*token).ok().map(BlockId::from_raw)
        }
        _ => None,
    }
}

/// Applies one instruction to the assigned set.
///
/// Every operation that names a slot without only reading or releasing it is taken as an
/// assignment, including the ones that bind the slot to a reference cell.
fn transfer(
    function: &Function,
    id: InstId,
    candidates: &HashSet<LocalSlotId>,
    state: &mut HashSet<LocalSlotId>,
) {
    let Some(inst) = function.instruction(id) else { return };
    match (inst.op, &inst.immediate) {
        (Op::LoadLocal | Op::ReleaseLocalSlot, _) => {}
        (Op::UnsetLocal, Some(Immediate::LocalSlot(slot))) => {
            state.remove(slot);
        }
        (_, Some(Immediate::LocalSlot(slot))) => {
            state.extend(candidates.get(slot));
        }
        (_, Some(Immediate::LocalSlotPair { first, second })) => {
            state.extend(candidates.get(first));
            state.extend(candidates.get(second));
        }
        _ => {}
    }
}
