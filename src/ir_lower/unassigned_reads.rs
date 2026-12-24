//! Purpose:
//! Makes a local read `null` on a path that never assigned it.
//!
//! Called from:
//! - `numeric_storage::lower_body` for the first lowering of a body and before each replay.
//! - `expr::local_values` through the reads this module selects.
//!
//! Key details:
//! - A concrete slot is zeroed at entry, by the prologue or by `clear_unassigned_scalars`, and
//!   zero is a real value of its type (`""` may be a null pointer, `0.0`, `false`). The slot must
//!   keep its type all the same: by-reference callees, aliases and copies were checked against
//!   it. So a hidden flag per local records whether it is assigned
//!   (`crate::ir::AssignmentTracker`), and only the reads that may come first test it.
//! - Definite assignment is computed on the lowered CFG. The facts lowering tracks as it goes
//!   describe the path lowered last, not every path into a loop exit or a skipped `&&` operand.
//! - A handler is entered from any point of its body, so it receives the state at its push.
//! - A read copied into a local whose address escapes, or handed to a consumer that relies on the
//!   checker's type, stays raw: a boxed value would widen that storage under it.
//! - An unassigned scalar reads as zero, which arithmetic, comparison and truthiness cannot tell
//!   from `null`, so a scalar read is guarded only for a use that can.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::codegen::null_local_proof::{null_store_reaches_load, pointer_slot_read_as_null};
use crate::ir::{BlockId, Function, Immediate, InstId, Instruction, LocalKind, LocalSlotId, Op,
    SlotEffect, Terminator, ValueDef, ValueId};
use crate::parser::ast::Stmt;
use crate::span::Span;
use crate::types::PhpType;
use super::context::{LoweringContext, LoweringSnapshot};

/// Storage type of each local whose address escapes, by name and binding ordinal.
type ExposedStorage = HashMap<(String, usize), PhpType>;

/// Lowers a body, then again with its possibly unassigned reads guarded when it has any.
///
/// If guarding still changed the type of a slot whose address escapes, the body is lowered as it
/// was without guards.
pub(super) fn lower_guarded(
    ctx: &mut LoweringContext<'_, '_>, body: &[Stmt], checkpoint: &LoweringSnapshot,
) {
    ctx.guarded_value_reads.clear();
    ctx.local_value_reads.clear();
    ctx.raw_value_sinks.clear();
    ctx.raw_returned_values.clear();
    ctx.checked_value_sinks.clear();
    ctx.unboxed_guard_reads.clear();
    begin_lowering(ctx);
    let assigned_on_entry = ctx.initialized_slots_snapshot();
    super::numeric_storage::lower_stmts(ctx, body);
    let guarded = guarded_reads(ctx, &assigned_on_entry);
    if guarded.is_empty() {
        return;
    }
    let raw = exposed_storage(ctx);
    ctx.guarded_value_reads = guarded;
    ctx.restore(checkpoint.clone());
    begin_lowering(ctx);
    super::numeric_storage::lower_stmts(ctx, body);
    let kept = exposed_storage(ctx);
    if raw.iter().any(|(binding, ty)| kept.get(binding).is_some_and(|kept| kept != ty)) {
        ctx.guarded_value_reads.clear();
        ctx.restore(checkpoint.clone());
        begin_lowering(ctx);
        super::numeric_storage::lower_stmts(ctx, body);
    }
}

/// Declares and clears one flag per guarded local at the start of a lowering.
pub(super) fn begin_lowering(ctx: &mut LoweringContext<'_, '_>) {
    let mut names: Vec<String> = ctx.guarded_value_reads.iter().map(|(name, _)| name.clone()).collect();
    names.sort();
    names.dedup();
    ctx.builder.assignments_mut().begin(HashMap::new());
    let mut flags = HashMap::new();
    for name in names {
        let flag = ctx.declare_hidden_temp(PhpType::Bool);
        let clear = super::stmt::emit_const_bool(ctx, false, None);
        ctx.store_local(&flag, clear, PhpType::Bool, None);
        flags.insert(name, ctx.local_slots[&flag]);
    }
    ctx.builder.assignments_mut().begin(flags);
}

/// Clears at entry the `int`, `float`, `bool` and pointer slots some path loads before assigning them.
///
/// The prologue clears the slots it has to release, not these: a read left raw because its uses
/// treat zero and `null` alike would see whatever the frame held before.
pub(super) fn clear_unassigned_scalars(
    ctx: &mut LoweringContext<'_, '_>, assigned_on_entry: &HashSet<LocalSlotId>,
) {
    let function = ctx.builder.function();
    let loads: HashSet<InstId> = ctx.local_value_reads.keys().copied()
        .filter(|id| ctx.builder.assignments().is_value_load(*id)
            && loaded_slot(function, *id).is_some_and(|slot| !assigned_on_entry.contains(&slot)
                && matches!(ctx.builder.local_php_type(slot).codegen_repr(),
                    PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Pointer(_)))).collect();
    if loads.is_empty() {
        return;
    }
    let candidates = loads.iter().filter_map(|id| loaded_slot(function, *id)).collect();
    let mut slots: Vec<LocalSlotId> = loads_before_assignment(ctx, &candidates, &loads).into_iter()
        .filter_map(|id| loaded_slot(function, id)).collect();
    slots.sort_by_key(|slot| slot.as_raw());
    slots.dedup();
    for slot in slots {
        ctx.builder.zero_slot_at_entry(slot);
    }
}

/// Returns the value reads that some path reaches before the local is assigned.
fn guarded_reads(
    ctx: &LoweringContext<'_, '_>, assigned_on_entry: &HashSet<LocalSlotId>,
) -> HashSet<(String, Span)> {
    let function = ctx.builder.function();
    let mut loads: HashSet<InstId> = ctx.local_value_reads.keys().copied()
        .filter(|id| ctx.builder.assignments().is_value_load(*id)
            && loses_null(function, *id)
            && loaded_slot(function, *id).is_some_and(|slot| !assigned_on_entry.contains(&slot)))
        .collect();
    if loads.is_empty() {
        return HashSet::new();
    }
    let returns_null = !lacks_null(&ctx.return_php_type);
    retain_null_observing_scalars(function, &mut loads, returns_null);
    let candidates = loads.iter().filter_map(|id| loaded_slot(function, *id)).collect();
    let copied = loads_kept_raw(ctx);
    let exposed = exposed_slots(ctx);
    loads_before_assignment(ctx, &candidates, &loads).into_iter()
        .filter(|id| !reads_stored_null(function, *id, &exposed))
        .filter_map(|id| Some((id, ctx.local_value_reads.get(&id)?)))
        .filter(|(id, read)| !copied.contains(id) || ctx.unboxed_guard_reads.contains(read))
        .map(|(_, read)| read.clone()).collect()
}

/// Returns the frame slots of PHP locals that a reference, a call or an iterator can address,
/// whether it takes the local itself or one of its elements.
fn exposed_slots(ctx: &LoweringContext<'_, '_>) -> HashSet<LocalSlotId> {
    let function = ctx.builder.function();
    let tracker = ctx.builder.assignments();
    let mut exposed = HashSet::new();
    for id in function.blocks.iter().flat_map(|block| &block.instructions) {
        let Some(inst) = function.instruction(*id) else { continue };
        if inst.op != Op::StoreLocal {
            exposed.extend(tracker.slot_effects(function, *id).into_iter().filter_map(|effect| match effect {
                SlotEffect::Assigns(slot) => Some(slot),
                SlotEffect::Unsets(_) => None,
            }));
        }
        match inst.op {
            Op::AcquireRefCell | Op::BindRefCellPtr => exposed.extend(inst.operands.iter()
                .filter_map(|operand| tracker.exposed_slot(function, *operand))),
            _ => {}
        }
    }
    exposed.extend(element_reference_sources(function).into_iter()
        .filter_map(|array| copied_slot(function, array)));
    exposed.retain(|slot| function.locals.get(slot.as_raw() as usize)
        .is_some_and(|local| local.kind == LocalKind::PhpLocal));
    exposed
}

/// Returns the containers whose elements are addressed, by `&$a[0]` or a by-reference `foreach`.
fn element_reference_sources(function: &Function) -> Vec<ValueId> {
    let mut sources = Vec::new();
    for id in function.blocks.iter().flat_map(|block| &block.instructions) {
        let Some(inst) = function.instruction(*id) else { continue };
        let Some(first) = inst.operands.first() else { continue };
        match inst.op {
            Op::ArrayElemAddr | Op::LoadArrayElemRefCell | Op::LoadArrayElemRefCellExisting =>
                sources.push(*first),
            Op::IterCurrentValueRef => sources.extend(defining_instruction(function, *first)
                .and_then(|start| start.operands.first()).copied()),
            _ => {}
        }
    }
    sources
}

/// Returns the current storage type of every exposed local.
fn exposed_storage(ctx: &LoweringContext<'_, '_>) -> ExposedStorage {
    exposed_slots(ctx).into_iter().filter_map(|slot| {
        let binding = super::numeric_storage::binding(ctx, slot)?;
        Some((binding, ctx.builder.local_php_type(slot).codegen_repr()))
    }).collect()
}

/// Storage a value can be copied into: a frame slot, or a container still being built.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Destination {
    Slot(LocalSlotId),
    Container(ValueId),
}

/// Returns the loads whose value reaches an exposed slot or a raw sink unchanged, through any
/// number of other slots and as an element of any container.
///
/// Boxing one of them would change the slot's type, the element type of the array it holds, or
/// the operand type a consumer relies on.
fn loads_kept_raw(ctx: &LoweringContext<'_, '_>) -> HashSet<InstId> {
    let function = ctx.builder.function();
    let mut stores: HashMap<Destination, Vec<ValueId>> = HashMap::new();
    for id in function.blocks.iter().flat_map(|block| &block.instructions) {
        let Some(inst) = function.instruction(*id) else { continue };
        match (inst.op, &inst.immediate) {
            (Op::StoreLocal, Some(Immediate::LocalSlot(slot))) =>
                stores.entry(Destination::Slot(*slot)).or_default().extend(inst.operands.first()),
            (Op::ArrayPush | Op::ArrayPushReserved | Op::ArraySet | Op::ArraySetMixedKey | Op::HashSet
                | Op::HashSetValue | Op::HashAppend | Op::MixedArrayAppend, _) =>
            {
                let Some((container, written)) = inst.operands.split_first() else { continue };
                stores.entry(destination(function, *container)).or_default().extend(written);
            }
            _ => {}
        }
    }
    // The returned load alone: what was stored in the local before it still sees its own `null`.
    let mut loads: HashSet<InstId> = ctx.raw_returned_values.iter()
        .filter_map(|value| function.value(copy_origin(function, *value)))
        .filter_map(|value| match value.def { ValueDef::Instruction { inst, .. } => Some(inst), _ => None })
        .collect();
    let exposed = exposed_slots(ctx).into_iter().map(Destination::Slot).collect();
    let sinks = ctx.raw_value_sinks.iter().copied().chain(element_reference_sources(function));
    loads.extend(loads_reaching(function, &stores, exposed, sinks));
    // A callback was checked against the element types: only a read it saw as `mixed` may be boxed.
    let checked = loads_reaching(function, &stores, Vec::new(), ctx.checked_value_sinks.iter().copied());
    loads.extend(checked.into_iter().filter(|id| !ctx.local_value_reads.get(id).is_some_and(|(name, span)| {
        ctx.local_value_read_types.get(&(ctx.loop_storage_scope.clone(), *span, name.clone()))
            == Some(&PhpType::Mixed)
    })));
    loads
}

/// Returns the instructions whose value reaches one of `pending` or `sinks` unchanged, through
/// the slots and containers `stores` lists the written values of.
fn loads_reaching(
    function: &Function, stores: &HashMap<Destination, Vec<ValueId>>,
    mut pending: Vec<Destination>, sinks: impl Iterator<Item = ValueId>,
) -> HashSet<InstId> {
    let mut loads = HashSet::new();
    for value in sinks {
        let origin = copy_origin(function, value);
        if let Some(ValueDef::Instruction { inst, .. }) = function.value(origin).map(|value| value.def) {
            loads.insert(inst);
            pending.push(destination(function, origin));
        }
    }
    let mut seen: HashSet<Destination> = pending.iter().copied().collect();
    while let Some(target) = pending.pop() {
        for value in stores.get(&target).into_iter().flatten() {
            let origin = copy_origin(function, *value);
            if let Some(ValueDef::Instruction { inst, .. }) = function.value(origin).map(|value| value.def) {
                loads.insert(inst);
            }
            let source = destination(function, origin);
            if seen.insert(source) {
                pending.push(source);
            }
        }
    }
    loads
}

/// Returns the slot a value was loaded from, or the value itself when it was built in place.
fn destination(function: &Function, value: ValueId) -> Destination {
    let origin = copy_origin(function, value);
    copied_slot(function, origin).map_or(Destination::Container(origin), Destination::Slot)
}

/// Returns the slot whose loaded value `value` still is.
fn copied_slot(function: &Function, value: ValueId) -> Option<LocalSlotId> {
    match function.value(copy_origin(function, value))?.def {
        ValueDef::Instruction { inst, .. } => loaded_slot(function, inst),
        _ => None,
    }
}

/// Returns the instruction that defines a value.
fn defining_instruction(function: &Function, value: ValueId) -> Option<&Instruction> {
    match function.value(value)?.def {
        ValueDef::Instruction { inst, .. } => function.instruction(inst),
        _ => None,
    }
}

/// Follows ownership, boxing and conversion wrappers back to the value they pass on.
fn copy_origin(function: &Function, mut value: ValueId) -> ValueId {
    while let Some(inst) = defining_instruction(function, value) {
        let passes_on = matches!(inst.op, Op::Acquire | Op::EnsureOwned | Op::Move | Op::Borrow
            | Op::MixedClone | Op::MixedBox | Op::MixedUnbox | Op::Cast | Op::StrPersist
            | Op::ArrayEnsureUnique | Op::HashEnsureUnique | Op::ArrayToMixed | Op::HashToMixed
            | Op::ArrayToHash);
        match inst.operands.first() {
            Some(source) if passes_on => value = *source,
            _ => break,
        }
    }
    value
}

/// Returns whether storage of this PHP type has no representation for `null`.
///
/// A raw pointer counts as having one, address 0, so its reads are never guarded: an extern
/// parameter or a packed field access needs the address itself, not a boxed value. `isset()` and
/// `=== null` only test the address when the local's type includes `null`.
fn lacks_null(ty: &PhpType) -> bool {
    !matches!(ty.codegen_repr(),
        PhpType::Mixed | PhpType::TaggedScalar | PhpType::Void | PhpType::Never | PhpType::Pointer(_))
}

/// Returns whether a load of a PHP local reads or yields a type that cannot be `null`.
fn loses_null(function: &Function, id: InstId) -> bool {
    let Some(local) = loaded_slot(function, id)
        .and_then(|slot| function.locals.get(slot.as_raw() as usize)) else { return false };
    local.kind == LocalKind::PhpLocal
        && (lacks_null(&local.php_type)
            || function.instruction(id).is_some_and(|inst| lacks_null(&inst.result_php_type)))
}

/// Returns whether a load is already typed `null` and every path to it stored `null`: the backend
/// answers it from the same proof, without a flag.
fn reads_stored_null(function: &Function, id: InstId, exposed: &HashSet<LocalSlotId>) -> bool {
    let (Some(inst), Some(slot)) = (function.instruction(id), loaded_slot(function, id)) else { return false };
    inst.op == Op::LoadLocal
        && function.locals.get(slot.as_raw() as usize).is_some_and(|local|
            pointer_slot_read_as_null(&local.php_type, &inst.result_php_type))
        && null_store_reaches_load(function, id, slot, exposed.contains(&slot))
}

/// Drops the scalar loads whose every use treats zero and `null` alike.
///
/// `returns_null` says whether the function's return storage can carry a `null`.
fn retain_null_observing_scalars(function: &Function, loads: &mut HashSet<InstId>, returns_null: bool) {
    let scalar = |id: &InstId| function.instruction(*id).is_some_and(|inst|
        matches!(inst.result_php_type.codegen_repr(), PhpType::Int | PhpType::Float | PhpType::Bool));
    let values: HashMap<ValueId, InstId> = loads.iter().filter(|id| scalar(id))
        .filter_map(|id| Some((function.instruction(*id)?.result?, *id))).collect();
    if values.is_empty() {
        return;
    }
    let mut observing: HashSet<InstId> = HashSet::new();
    for block in &function.blocks {
        for inst in block.instructions.iter().filter_map(|id| function.instruction(*id)) {
            if observes_null(inst) {
                observing.extend(inst.operands.iter().filter_map(|operand| values.get(operand)));
            }
        }
        if let (true, Some(Terminator::Return { value: Some(value) })) = (returns_null, &block.terminator) {
            observing.extend(values.get(value));
        }
    }
    loads.retain(|id| !scalar(id) || observing.contains(id));
}

/// Returns whether an instruction can tell a `null` operand from zero.
fn observes_null(inst: &Instruction) -> bool {
    !matches!(inst.op, Op::IAdd | Op::ISub | Op::IMul | Op::IOverflows | Op::ICheckedAdd
        | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedAddToInt | Op::ICheckedSubToInt
        | Op::ICheckedMulToInt | Op::ICheckedNumericChainToInt | Op::ICheckedPow | Op::IDiv
        | Op::ISDiv | Op::ISMod | Op::IPow | Op::INeg | Op::IBitAnd | Op::IBitOr | Op::IBitXor
        | Op::IBitNot | Op::IShl | Op::IShrA | Op::FAdd | Op::FSub | Op::FMul | Op::FDiv
        | Op::FPow | Op::FNeg | Op::MixedNumericBinop | Op::ICmp | Op::FCmp | Op::IsTruthy
        | Op::IToF | Op::FToI)
}

/// Returns the slot a direct or reference-cell load reads, or `None` for any other instruction.
fn loaded_slot(function: &Function, id: InstId) -> Option<LocalSlotId> {
    let inst = function.instruction(id)?;
    match (inst.op, &inst.immediate) {
        (Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue, Some(Immediate::LocalSlot(slot))) => Some(*slot),
        _ => None,
    }
}

/// Returns the recorded loads some path reaches without assigning their slot.
fn loads_before_assignment(
    ctx: &LoweringContext<'_, '_>,
    candidates: &HashSet<LocalSlotId>,
    loads: &HashSet<InstId>,
) -> HashSet<InstId> {
    let function = ctx.builder.function();
    let transfer = |inst: InstId, state: &mut HashSet<LocalSlotId>| {
        for effect in ctx.builder.assignments().slot_effects(function, inst) {
            match effect {
                SlotEffect::Assigns(slot) => state.extend(candidates.get(&slot)),
                SlotEffect::Unsets(slot) => { state.remove(&slot); }
            }
        }
    };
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
            transfer(inst, &mut state);
        }
        for successor in block.terminator.as_ref().map(crate::ir_passes::successors).unwrap_or_default() {
            meet(&mut inputs, &mut worklist, successor, &state);
        }
    }
    let mut unassigned = HashSet::new();
    for block in &function.blocks {
        let Some(mut state) = inputs[block.id.as_raw() as usize].clone() else { continue };
        for &inst in &block.instructions {
            if loads.contains(&inst)
                && loaded_slot(function, inst).is_some_and(|slot| !state.contains(&slot))
            {
                unassigned.insert(inst);
            }
            transfer(inst, &mut state);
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
