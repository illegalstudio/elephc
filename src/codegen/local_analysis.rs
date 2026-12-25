//! Purpose:
//! Precomputes local-slot facts consumed repeatedly by EIR assembly lowering.
//! Tracks explicit stores, ref-cell representation changes, and owned parameter slots.
//!
//! Called from:
//! - `crate::codegen::context::FunctionContext::new()`.
//!
//! Key details:
//! - Ref-cell state is a forward may-analysis, so later promotions never affect earlier ops.
//! - Runtime exception handlers conservatively seed every potentially promoted slot because
//!   their incoming edges are implicit rather than represented by EIR terminators.
//! - `UnsetLocal` returns a promoted slot to raw local storage on subsequent paths.
//! - Closure, iterator, alias, and explicit binding operations all update representation state.
//! - `CatchBind` produces an owned SSA value; its following storage opcode determines
//!   which local lifecycle, if any, participates in cleanup (issue #448).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::ir::{
    BlockId, Function, Immediate, InstId, LocalSlotId, Op, Terminator, ValueDef, ValueId,
};
use crate::types::PhpType;

mod ref_cell_payloads;

/// Cached local-slot facts for one EIR function.
pub(super) struct LocalSlotAnalysis {
    stored_slots: HashSet<LocalSlotId>,
    ever_ref_cell_slots: HashSet<LocalSlotId>,
    dynamic_ref_cell_slots: HashSet<LocalSlotId>,
    ref_cell_slots_before_inst: HashSet<(InstId, LocalSlotId)>,
    release_ops_with_possible_ref_cell: HashSet<InstId>,
    owned_parameter_slots: HashSet<LocalSlotId>,
    stable_ref_cell_payload_types: HashMap<LocalSlotId, PhpType>,
    ref_cell_payload_types_before_inst: HashMap<(InstId, LocalSlotId), PhpType>,
}

impl LocalSlotAnalysis {
    /// Computes all local-slot facts with one instruction scan plus CFG propagation.
    pub(super) fn new(function: &Function) -> Self {
        let initially_ref_cell_slots = initially_ref_cell_slots(function);
        let mut stored_slots = HashSet::new();
        let mut ever_ref_cell_slots = initially_ref_cell_slots.clone();
        for inst in &function.instructions {
            // `StoreRefCell` can become a raw owning store after a path-local `unset()` changes
            // a dynamic slot's representation. `ZeroLocalSlot` also counts as a store because it
            // carries the same OWNERSHIP claim.
            // It is emitted only by the abandon of a local binding, which releases the slot's
            // occupant immediately before it — so the frame must own that occupant, exactly as
            // it must for a slot an ordinary `StoreLocal` overwrites. Reading it as a non-store
            // dropped the prologue retain on a by-value parameter the abandon then released
            // (`function f($a, int $n) { unset($a); … }` over-released the CALLER's box, and the
            // returned string came back as heap-debug poison bytes).
            if matches!(inst.op, Op::StoreLocal | Op::StoreRefCell | Op::ZeroLocalSlot) {
                if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
                    stored_slots.insert(slot);
                }
            }
            // Promotion reads the raw occupant before publishing its cell pointer. A first-use
            // output (for example preg_match's captures) has no ordinary StoreLocal, but its raw
            // slot must still be initialized by the prologue before that read can acquire it.
            if inst.op == Op::PromoteLocalRefCell {
                let first = match inst.immediate {
                    Some(Immediate::LocalSlotPair { first, .. })
                    | Some(Immediate::PropertyRefCell { first, .. }) => Some(first),
                    _ => None,
                };
                if let Some(first) = first {
                    stored_slots.insert(first);
                }
            }
            // `IterStart` writes a successful getIterator Mixed cell into this
            // slot from the backend, so prologue zero-init and epilogue
            // cleanup must treat it as a stored owner.
            if inst.op == Op::IterStart {
                if let Some(Immediate::IterStart(metadata)) = inst.immediate.as_ref() {
                    if let Some(slot) = metadata.owner() {
                        stored_slots.insert(slot);
                    }
                }
            }
            if let Some(slot) =
                ref_cell_target_slot(function, inst.op, inst.immediate.as_ref(), &inst.operands)
            {
                ever_ref_cell_slots.insert(slot);
            }
        }

        let (release_ops_with_possible_ref_cell, ref_cell_slots_before_inst) =
            analyze_release_local_slot_states(
                function,
                &initially_ref_cell_slots,
                &ever_ref_cell_slots,
            );
        let definite_ref_cell_slots_before_inst =
            analyze_definite_ref_cell_states(function, &initially_ref_cell_slots);
        let owned_parameter_slots = owned_parameter_slots(
            function,
            &stored_slots,
            &ever_ref_cell_slots,
        );
        let dynamic_ref_cell_slots = dynamic_ref_cell_slots(function, &ever_ref_cell_slots);
        let stable_ref_cell_payload_types = ref_cell_payloads::stable_payload_types(
            function,
            &definite_ref_cell_slots_before_inst,
        );
        let ref_cell_payload_types_before_inst = ref_cell_payloads::payload_types_before_inst(
            function, &ref_cell_slots_before_inst, &ever_ref_cell_slots, &stable_ref_cell_payload_types,
        );
        Self {
            stored_slots,
            ever_ref_cell_slots,
            dynamic_ref_cell_slots,
            ref_cell_slots_before_inst,
            release_ops_with_possible_ref_cell,
            owned_parameter_slots,
            stable_ref_cell_payload_types,
            ref_cell_payload_types_before_inst,
        }
    }

    /// Returns whether this slot receives an owned value via `StoreLocal`.
    pub(super) fn has_store(&self, slot: LocalSlotId) -> bool {
        self.stored_slots.contains(&slot)
    }

    /// Returns whether any instruction can rewrite this slot to a ref-cell pointer.
    pub(super) fn ever_stores_ref_cell_pointer(&self, slot: LocalSlotId) -> bool {
        self.ever_ref_cell_slots.contains(&slot)
    }

    /// Iterates every slot that can hold a ref-cell pointer on at least one path.
    pub(super) fn ref_cell_slots(&self) -> impl Iterator<Item = LocalSlotId> + '_ {
        self.ever_ref_cell_slots.iter().copied()
    }

    /// Returns whether cleanup must inspect this slot's runtime representation flag.
    pub(super) fn has_dynamic_ref_cell_state(&self, slot: LocalSlotId) -> bool {
        self.dynamic_ref_cell_slots.contains(&slot)
    }

    /// Returns whether a deferred raw-slot release may execute after ref-cell promotion.
    pub(super) fn release_may_observe_ref_cell(&self, inst: InstId) -> bool {
        self.release_ops_with_possible_ref_cell.contains(&inst)
    }

    /// Returns whether a slot may already be represented by a cell at one instruction.
    pub(super) fn inst_may_observe_ref_cell(&self, inst: InstId, slot: LocalSlotId) -> bool {
        self.ref_cell_slots_before_inst.contains(&(inst, slot))
    }

    /// Returns whether the frame owns this by-value parameter for its whole lifetime.
    pub(super) fn owns_parameter_slot(&self, slot: LocalSlotId) -> bool {
        self.owned_parameter_slots.contains(&slot)
    }

    /// Returns the stable physical payload type shared by every reference binding of this slot.
    pub(super) fn stable_ref_cell_payload_type(&self, slot: LocalSlotId) -> Option<&PhpType> {
        self.stable_ref_cell_payload_types.get(&slot)
    }

    /// Returns a physical payload proven at one instruction after a heterogeneous rebinding.
    pub(super) fn ref_cell_payload_type_before_inst(&self, inst: InstId, slot: LocalSlotId) -> Option<&PhpType> {
        self.ref_cell_payload_types_before_inst.get(&(inst, slot))
    }
}

/// Storage layouts of one function's by-reference arguments, analyzed once for all its calls.
pub(crate) struct ReferenceArgumentStorage<'f> {
    function: &'f Function,
    analysis: LocalSlotAnalysis,
}

impl<'f> ReferenceArgumentStorage<'f> {
    /// Runs the whole-function slot analysis that every `is_boxed` query reads.
    pub(crate) fn new(function: &'f Function) -> Self {
        Self { function, analysis: LocalSlotAnalysis::new(function) }
    }

    /// Returns whether the storage a by-reference argument addresses at `inst` holds a boxed
    /// `Mixed`.
    ///
    /// A slot's own type is not enough: a reference parameter's cell keeps its declared layout
    /// even when the frame slot widened. A slot that is a cell on some paths only is boxed if
    /// either representation is, matching `FunctionContext::ref_cell_payload_type`.
    pub(crate) fn is_boxed(&self, inst: InstId, slot: LocalSlotId) -> bool {
        let is_boxed = |ty: &PhpType| ty.codegen_repr() == PhpType::Mixed;
        let raw_is_boxed = self
            .function
            .locals
            .get(slot.as_raw() as usize)
            .is_some_and(|local| is_boxed(&local.php_type));
        if !self.analysis.inst_may_observe_ref_cell(inst, slot) {
            return raw_is_boxed;
        }
        let cell_is_boxed = self
            .analysis
            .ref_cell_payload_type_before_inst(inst, slot)
            .or_else(|| self.analysis.stable_ref_cell_payload_type(slot))
            .map_or(raw_is_boxed, is_boxed);
        cell_is_boxed || (raw_is_boxed && self.analysis.has_dynamic_ref_cell_state(slot))
    }
}

/// Returns by-reference parameter slots, whose incoming representation is already a cell pointer.
fn initially_ref_cell_slots(function: &Function) -> HashSet<LocalSlotId> {
    function
        .params
        .iter()
        .enumerate()
        .filter(|(_, param)| param.by_ref)
        .filter_map(|(index, _)| {
            let slot = LocalSlotId::from_raw(index as u32);
            function.locals.get(index).map(|_| slot)
        })
        .collect()
}

/// Returns the local slot promoted or bound by one ref-cell-producing instruction.
fn ref_cell_target_slot(
    function: &Function,
    op: Op,
    immediate: Option<&Immediate>,
    operands: &[ValueId],
) -> Option<LocalSlotId> {
    match (op, immediate) {
        (
            Op::PromoteLocalRefCell | Op::AliasLocalRefCell | Op::BindRefCellPtr | Op::AdoptRefCellPtr,
            Some(Immediate::LocalSlotPair { first, .. }),
        ) => Some(*first),
        (
            Op::PromoteLocalRefCell,
            Some(Immediate::PropertyRefCell { first, .. }),
        ) => Some(*first),
        (
            Op::BindRefCellPtr | Op::IterCurrentValueRef,
            Some(Immediate::LocalSlot(slot)),
        ) => Some(*slot),
        (Op::ClosureCapture, Some(Immediate::I64(1))) => operands
            .first()
            .copied()
            .and_then(|value| loaded_local_slot(function, value)),
        _ => None,
    }
}

/// Resolves a local-load SSA value back to its frame slot.
fn loaded_local_slot(function: &Function, value: ValueId) -> Option<LocalSlotId> {
    let value = function.value(value)?;
    let ValueDef::Instruction { inst, .. } = value.def else {
        return None;
    };
    let inst = function.instruction(inst)?;
    match (inst.op, inst.immediate.as_ref()) {
        (Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue, Some(Immediate::LocalSlot(slot))) => Some(*slot),
        _ => None,
    }
}

/// Computes release instructions whose slot may already contain a ref-cell pointer.
fn analyze_release_local_slot_states(
    function: &Function,
    initially_ref_cell_slots: &HashSet<LocalSlotId>,
    ever_ref_cell_slots: &HashSet<LocalSlotId>,
) -> (HashSet<InstId>, HashSet<(InstId, LocalSlotId)>) {
    if function.blocks.is_empty() {
        return (HashSet::new(), HashSet::new());
    }
    let mut block_inputs = vec![None::<HashSet<LocalSlotId>>; function.blocks.len()];
    let mut block_outputs = vec![None::<HashSet<LocalSlotId>>; function.blocks.len()];
    let entry_index = function.entry.as_raw() as usize;
    if entry_index >= function.blocks.len() {
        return (HashSet::new(), HashSet::new());
    }
    block_inputs[entry_index] = Some(initially_ref_cell_slots.clone());
    let mut worklist = VecDeque::from([function.entry]);
    for handler in exception_handler_blocks(function) {
        let handler_index = handler.as_raw() as usize;
        if handler_index >= block_inputs.len() {
            continue;
        }
        block_inputs[handler_index] = Some(ever_ref_cell_slots.clone());
        if handler != function.entry {
            worklist.push_back(handler);
        }
    }
    while let Some(block_id) = worklist.pop_front() {
        let block_index = block_id.as_raw() as usize;
        let Some(mut state) = block_inputs[block_index].clone() else {
            continue;
        };
        let block = &function.blocks[block_index];
        for inst_id in &block.instructions {
            apply_ref_cell_transfer(function, *inst_id, &mut state);
        }
        if block_outputs[block_index].as_ref() == Some(&state) {
            continue;
        }
        block_outputs[block_index] = Some(state.clone());
        let Some(terminator) = block.terminator.as_ref() else {
            continue;
        };
        for successor in terminator_successors(terminator) {
            let successor_index = successor.as_raw() as usize;
            if successor_index >= block_inputs.len() {
                continue;
            }
            let changed = if let Some(input) = &mut block_inputs[successor_index] {
                let old_len = input.len();
                input.extend(state.iter().copied());
                input.len() != old_len
            } else {
                block_inputs[successor_index] = Some(state.clone());
                true
            };
            if changed {
                worklist.push_back(successor);
            }
        }
    }

    let mut releases = HashSet::new();
    let mut ref_cell_slots_before_inst = HashSet::new();
    for block in &function.blocks {
        let Some(mut state) = block_inputs[block.id.as_raw() as usize].clone() else {
            continue;
        };
        for inst_id in &block.instructions {
            ref_cell_slots_before_inst.extend(state.iter().map(|slot| (*inst_id, *slot)));
            let Some(inst) = function.instruction(*inst_id) else {
                continue;
            };
            if inst.op == Op::ReleaseLocalSlot {
                if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
                    if state.contains(&slot) {
                        releases.insert(*inst_id);
                    }
                }
            }
            apply_ref_cell_transfer(function, *inst_id, &mut state);
        }
    }
    (releases, ref_cell_slots_before_inst)
}

/// Finds instruction inputs where every reachable CFG path already stores a ref-cell pointer.
fn analyze_definite_ref_cell_states(
    function: &Function,
    initially_ref_cell_slots: &HashSet<LocalSlotId>,
) -> HashSet<(InstId, LocalSlotId)> {
    if function.blocks.is_empty() {
        return HashSet::new();
    }
    let entry_index = function.entry.as_raw() as usize;
    if entry_index >= function.blocks.len() {
        return HashSet::new();
    }

    let mut block_inputs = vec![None::<HashSet<LocalSlotId>>; function.blocks.len()];
    let mut block_outputs = vec![None::<HashSet<LocalSlotId>>; function.blocks.len()];
    block_inputs[entry_index] = Some(initially_ref_cell_slots.clone());
    let mut worklist = VecDeque::from([function.entry]);
    for handler in exception_handler_blocks(function) {
        let handler_index = handler.as_raw() as usize;
        if handler_index >= block_inputs.len() {
            continue;
        }
        block_inputs[handler_index] = Some(initially_ref_cell_slots.clone());
        if handler != function.entry {
            worklist.push_back(handler);
        }
    }

    while let Some(block_id) = worklist.pop_front() {
        let block_index = block_id.as_raw() as usize;
        let Some(mut state) = block_inputs[block_index].clone() else {
            continue;
        };
        let block = &function.blocks[block_index];
        for inst_id in &block.instructions {
            apply_ref_cell_transfer(function, *inst_id, &mut state);
        }
        if block_outputs[block_index].as_ref() == Some(&state) {
            continue;
        }
        block_outputs[block_index] = Some(state.clone());
        let Some(terminator) = block.terminator.as_ref() else {
            continue;
        };
        for successor in terminator_successors(terminator) {
            let successor_index = successor.as_raw() as usize;
            if successor_index >= block_inputs.len() {
                continue;
            }
            let changed = if let Some(input) = &mut block_inputs[successor_index] {
                let previous = input.clone();
                input.retain(|slot| state.contains(slot));
                *input != previous
            } else {
                block_inputs[successor_index] = Some(state.clone());
                true
            };
            if changed {
                worklist.push_back(successor);
            }
        }
    }

    let mut definite_ref_cell_slots_before_inst = HashSet::new();
    for block in &function.blocks {
        let Some(mut state) = block_inputs[block.id.as_raw() as usize].clone() else {
            continue;
        };
        for inst_id in &block.instructions {
            definite_ref_cell_slots_before_inst
                .extend(state.iter().map(|slot| (*inst_id, *slot)));
            apply_ref_cell_transfer(function, *inst_id, &mut state);
        }
    }
    definite_ref_cell_slots_before_inst
}

/// Returns blocks entered through runtime exception-handler edges that are absent
/// from ordinary EIR terminators.
fn exception_handler_blocks(function: &Function) -> HashSet<BlockId> {
    function
        .instructions
        .iter()
        .filter_map(|inst| {
            if inst.op != Op::TryPushHandler {
                return None;
            }
            let Some(Immediate::I64(raw)) = inst.immediate else {
                return None;
            };
            u32::try_from(raw).ok().map(BlockId::from_raw)
        })
        .collect()
}

/// Applies one instruction's local representation change to the forward state.
fn apply_ref_cell_transfer(
    function: &Function,
    inst_id: InstId,
    state: &mut HashSet<LocalSlotId>,
) {
    let Some(inst) = function.instruction(inst_id) else {
        return;
    };
    if inst.op == Op::AliasLocalRefCell {
        if let Some(Immediate::LocalSlotPair { first, second }) = inst.immediate {
            // Alias lowering guarantees the source is promoted on the runtime
            // raw path before the target receives the shared cell pointer.
            state.insert(first);
            state.insert(second);
            return;
        }
    }
    if let Some(slot) =
        ref_cell_target_slot(function, inst.op, inst.immediate.as_ref(), &inst.operands)
    {
        state.insert(slot);
        return;
    }
    if inst.op == Op::UnsetLocal {
        if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
            state.remove(&slot);
        }
    }
}

/// Returns all CFG successors named by one terminator.
pub(super) fn terminator_successors(terminator: &Terminator) -> Vec<BlockId> {
    match terminator {
        Terminator::Br { target, .. } => vec![*target],
        Terminator::CondBr {
            then_target,
            else_target,
            ..
        } => vec![*then_target, *else_target],
        Terminator::Switch { cases, default, .. } => {
            let mut successors = cases.iter().map(|case| case.target).collect::<Vec<_>>();
            successors.push(*default);
            successors
        }
        Terminator::GeneratorSuspend { resume, .. } => vec![*resume],
        Terminator::Return { .. }
        | Terminator::Throw { .. }
        | Terminator::Fatal { .. }
        | Terminator::Unreachable => Vec::new(),
    }
}

/// Returns parameter slots that can own incoming or subsequently stored raw values.
fn owned_parameter_slots(
    function: &Function,
    stored_slots: &HashSet<LocalSlotId>,
    ever_ref_cell_slots: &HashSet<LocalSlotId>,
) -> HashSet<LocalSlotId> {
    // Eval can replace caller-visible parameters without an explicit EIR StoreLocal.
    let eval_can_replace_locals = function.locals.iter().any(|local| {
        matches!(local.kind, crate::ir::LocalKind::EvalScope | crate::ir::LocalKind::EvalGlobalScope)
    });
    function
        .params
        .iter()
        .enumerate()
        .filter_map(|(index, param)| {
            let slot = LocalSlotId::from_raw(index as u32);
            let local = function.locals.get(index)?;
            let local_ty = local.php_type.codegen_repr();
            if !local_type_needs_cleanup(&local_ty) {
                return None;
            }
            if param.by_ref {
                // An incoming cell is borrowed. Once `unset()` detaches it, however, a later
                // store can make this same frame slot own a raw value on only some CFG paths.
                // The representation flag guards cleanup on paths that still hold the cell.
                return ((stored_slots.contains(&slot) || eval_can_replace_locals)
                    && by_ref_parameter_can_detach(function, slot))
                    .then_some(slot);
            }
            let prologue_boxes_owned_mixed = local_ty == PhpType::Mixed
                && param.php_type.codegen_repr() != PhpType::Mixed;
            (stored_slots.contains(&slot)
                || ever_ref_cell_slots.contains(&slot)
                || prologue_boxes_owned_mixed
                || (eval_can_replace_locals && local.kind == crate::ir::LocalKind::PhpLocal))
                .then_some(slot)
        })
        .collect()
}

/// Returns whether a local representation has an implemented frame cleanup path.
fn local_type_needs_cleanup(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Str | PhpType::Callable) || ty.is_refcounted()
}

/// Returns slots whose raw-value/ref-cell representation can change at runtime.
fn dynamic_ref_cell_slots(
    function: &Function,
    ever_ref_cell_slots: &HashSet<LocalSlotId>,
) -> HashSet<LocalSlotId> {
    function
        .locals
        .iter()
        .filter(|local| ever_ref_cell_slots.contains(&local.id))
        .filter(|local| {
            matches!(
                local.kind,
                crate::ir::LocalKind::PhpLocal
                    | crate::ir::LocalKind::HiddenTemp
                    | crate::ir::LocalKind::OwnedTemp
                    | crate::ir::LocalKind::ClosureCapture
                    | crate::ir::LocalKind::NamedArgTemp
                    | crate::ir::LocalKind::IteratorState
                    | crate::ir::LocalKind::GeneratorState
            )
        })
        .filter(|local| {
            function
                .params
                .get(local.id.as_raw() as usize)
                .is_none_or(|param| {
                    !param.by_ref || by_ref_parameter_can_detach(function, local.id)
                })
        })
        .map(|local| local.id)
        .collect()
}

/// Returns whether `unset()` can change an incoming reference slot into raw local storage.
fn by_ref_parameter_can_detach(function: &Function, slot: LocalSlotId) -> bool {
    function.locals.iter().any(|local| local.kind == crate::ir::LocalKind::EvalScope)
        || function.instructions.iter().any(|inst| {
        inst.op == Op::UnsetLocal && inst.immediate == Some(Immediate::LocalSlot(slot))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::generate_user_asm_from_ir;
    use crate::codegen::platform::{Arch, Platform, Target};
    use crate::ir::{Builder, FunctionParam, IrType, LocalKind, Module, Ownership};
    use crate::parser::ast::TypeExpr;
    use crate::types::FunctionSig;

    /// Eval replacement owns every visible parameter because a by-ref binding can detach.
    #[test]
    fn eval_scope_makes_visible_by_value_parameters_owned() {
        for by_ref in [false, true] {
            let mut function = Function::new("eval_parameter".to_string(), IrType::Void, PhpType::Void);
            function.params.push(FunctionParam {
                name: "value".to_string(), ir_type: IrType::Str, php_type: PhpType::Str,
                by_ref, variadic: false,
            });
            let slot = function.add_local(Some("value".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
            function.add_local(Some("scope".to_string()), IrType::I64, PhpType::Int, LocalKind::EvalScope);
            let analysis = LocalSlotAnalysis::new(&function);
            assert!(!analysis.has_store(slot));
            assert!(analysis.owns_parameter_slot(slot));
        }
    }

    /// Verifies a later promotion does not flow backward into an earlier deferred release.
    #[test]
    fn later_promotion_does_not_suppress_earlier_release() {
        let mut function =
            Function::new("later_promotion".to_string(), IrType::Void, PhpType::Void);
        let slot = function.add_local(
            Some("x".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let owner = function.add_local(
            None,
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::RefCell,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.emit(
                Op::ReleaseLocalSlot,
                Vec::new(),
                Some(Immediate::LocalSlot(slot)),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot,
                    second: owner,
                }),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }

        let analysis = LocalSlotAnalysis::new(&function);
        assert!(!analysis.release_may_observe_ref_cell(InstId::from_raw(0)));
        assert!(!analysis.inst_may_observe_ref_cell(InstId::from_raw(0), slot));
        assert!(analysis.has_dynamic_ref_cell_state(slot));
    }

    /// Verifies a promotion on a predecessor path protects the cell pointer from raw cleanup.
    #[test]
    fn prior_promotion_suppresses_later_release() {
        let mut function =
            Function::new("prior_promotion".to_string(), IrType::Void, PhpType::Void);
        let slot = function.add_local(
            Some("x".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let owner = function.add_local(
            None,
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::RefCell,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot,
                    second: owner,
                }),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.emit(
                Op::ReleaseLocalSlot,
                Vec::new(),
                Some(Immediate::LocalSlot(slot)),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }

        let analysis = LocalSlotAnalysis::new(&function);
        assert!(analysis.release_may_observe_ref_cell(InstId::from_raw(1)));
        assert!(analysis.inst_may_observe_ref_cell(InstId::from_raw(1), slot));
    }

    /// A merge is not definitely promoted when one predecessor still carries raw storage.
    #[test]
    fn partial_predecessor_promotion_is_not_definite_at_merge() {
        let mut function = Function::new(
            "partial_predecessor_promotion".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        let slot = function.add_local(
            Some("x".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let owner = function.add_local(
            None,
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::RefCell,
        );
        let merge;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            let promoted = builder.create_named_block("promoted", Vec::new());
            let raw = builder.create_named_block("raw", Vec::new());
            merge = builder.create_named_block("merge", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let cond = builder.emit_const_bool(true);
            builder.terminate(Terminator::CondBr {
                cond,
                then_target: promoted,
                then_args: Vec::new(),
                else_target: raw,
                else_args: Vec::new(),
            });
            builder.position_at_end(promoted);
            builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot,
                    second: owner,
                }),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Br {
                target: merge,
                args: Vec::new(),
            });
            builder.position_at_end(raw);
            builder.terminate(Terminator::Br {
                target: merge,
                args: Vec::new(),
            });
            builder.position_at_end(merge);
            builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot,
                    second: owner,
                }),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.emit(
                Op::ReleaseLocalSlot,
                Vec::new(),
                Some(Immediate::LocalSlot(slot)),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }

        let merge_instructions = &function.block(merge).expect("merge block exists").instructions;
        let definite =
            analyze_definite_ref_cell_states(&function, &initially_ref_cell_slots(&function));
        assert!(!definite.contains(&(merge_instructions[0], slot)));
        assert!(definite.contains(&(merge_instructions[1], slot)));
    }

    /// Verifies runtime exception-handler edges conservatively preserve ref-cell
    /// representation established before the protected region.
    #[test]
    fn exception_handler_observes_preexisting_ref_cell_aliases() {
        let mut function =
            Function::new("catch_ref_cell".to_string(), IrType::Void, PhpType::Void);
        let value_slot = function.add_local(
            Some("value".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Object),
            PhpType::Object("LogicException".to_string()),
            LocalKind::PhpLocal,
        );
        let owner_slot = function.add_local(
            None,
            IrType::Heap(crate::ir::IrHeapKind::Object),
            PhpType::Object("LogicException".to_string()),
            LocalKind::RefCell,
        );
        let alias_slot = function.add_local(
            Some("target".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Object),
            PhpType::Object("LogicException".to_string()),
            LocalKind::PhpLocal,
        );
        let handler_load;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            let handler = builder.create_named_block("catch", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: value_slot,
                    second: owner_slot,
                }),
                IrType::Void,
                PhpType::Object("LogicException".to_string()),
                Ownership::NonHeap,
            );
            builder.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: alias_slot,
                    second: value_slot,
                }),
                IrType::Void,
                PhpType::Object("LogicException".to_string()),
                Ownership::NonHeap,
            );
            builder.emit(
                Op::TryPushHandler,
                Vec::new(),
                Some(Immediate::I64(handler.as_raw() as i64)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Unreachable);

            builder.position_at_end(handler);
            handler_load = builder.emit(
                Op::LoadRefCell,
                Vec::new(),
                Some(Immediate::LocalSlot(alias_slot)),
                IrType::Heap(crate::ir::IrHeapKind::Object),
                PhpType::Object("LogicException".to_string()),
                Ownership::MaybeOwned,
            );
            builder.terminate(Terminator::Return { value: None });
        }

        let analysis = LocalSlotAnalysis::new(&function);
        let handler_load = handler_load.expect("load_ref_cell produces an SSA result");
        let load_inst = match function.value(handler_load).expect("load result exists").def {
            ValueDef::Instruction { inst, .. } => inst,
            ValueDef::BlockParam { .. } => panic!("load result cannot be a block parameter"),
        };
        assert!(analysis.inst_may_observe_ref_cell(load_inst, alias_slot));
        assert!(analysis.has_dynamic_ref_cell_state(alias_slot));
    }

    /// Verifies a widened scalar parameter stays owned even if optimization removes its stores.
    #[test]
    fn widened_parameter_owns_prologue_mixed_box_without_remaining_store() {
        let mut function = Function::new(
            "widened_parameter".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        function.params.push(FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let slot = function.add_local(
            Some("value".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );

        let analysis = LocalSlotAnalysis::new(&function);
        assert!(analysis.owns_parameter_slot(slot));
    }

    /// Verifies incoming by-reference cells remain borrowed and need no raw-value state flag.
    #[test]
    fn by_ref_parameter_is_not_treated_as_dynamic_owned_storage() {
        let mut function = Function::new(
            "by_ref_parameter".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        function.params.push(FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::Heap(crate::ir::IrHeapKind::Mixed),
            php_type: PhpType::Mixed,
            by_ref: true,
            variadic: false,
        });
        let slot = function.add_local(
            Some("value".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );

        let analysis = LocalSlotAnalysis::new(&function);
        assert!(analysis.ever_stores_ref_cell_pointer(slot));
        assert!(!analysis.has_dynamic_ref_cell_state(slot));
        assert!(!analysis.owns_parameter_slot(slot));
        assert_eq!(analysis.stable_ref_cell_payload_type(slot), Some(&PhpType::Mixed));
    }

    /// Concrete incoming reference cells retain their raw payload ABI.
    #[test]
    fn concrete_by_ref_parameter_is_not_treated_as_mixed_payload_storage() {
        let mut function = Function::new(
            "concrete_by_ref_parameter".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        function.params.push(FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::Heap(crate::ir::IrHeapKind::Object),
            php_type: PhpType::Object("ReferenceValue".to_string()),
            by_ref: true,
            variadic: false,
        });
        let slot = function.add_local(
            Some("value".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Object),
            PhpType::Object("ReferenceValue".to_string()),
            LocalKind::PhpLocal,
        );

        let analysis = LocalSlotAnalysis::new(&function);
        assert_eq!(
            analysis.stable_ref_cell_payload_type(slot),
            Some(&PhpType::Object("ReferenceValue".to_string()))
        );
    }

    /// Boxed object-reference parameters keep their uniform Mixed payload ABI.
    #[test]
    fn boxed_object_by_ref_parameter_keeps_mixed_payload_storage() {
        let mut function = Function::new(
            "boxed_object_by_ref_parameter".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        function.params.push(FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::Heap(crate::ir::IrHeapKind::Mixed),
            php_type: PhpType::Mixed,
            by_ref: true,
            variadic: false,
        });
        function.signature = Some(FunctionSig {
            params: vec![("value".to_string(), PhpType::Mixed)],
            param_type_exprs: vec![Some(TypeExpr::Named(
                crate::names::Name::unqualified("ReferenceValue"),
            ))],
            param_attributes: vec![Vec::new()],
            defaults: vec![None],
            return_type: PhpType::Void,
            declared_return: false,
            by_ref_return: false,
            ref_params: vec![true],
            declared_params: vec![true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        });
        let slot = function.add_local(
            Some("value".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );

        let analysis = LocalSlotAnalysis::new(&function);
        assert_eq!(
            analysis.stable_ref_cell_payload_type(slot),
            Some(&PhpType::Mixed)
        );
    }

    /// Rebinding an incoming Mixed reference adopts the external cell's payload ABI.
    #[test]
    fn rebound_mixed_by_ref_parameter_is_not_treated_as_stable_mixed_payload_storage() {
        let mut function = Function::new(
            "rebound_mixed_by_ref_parameter".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        function.params.push(FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::Heap(crate::ir::IrHeapKind::Mixed),
            php_type: PhpType::Mixed,
            by_ref: true,
            variadic: false,
        });
        let slot = function.add_local(
            Some("value".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let source = function.add_local(
            Some("source".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Object),
            PhpType::Object("ReferenceValue".to_string()),
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot,
                    second: source,
                }),
                IrType::Void,
                PhpType::Object("ReferenceValue".to_string()),
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }

        let analysis = LocalSlotAnalysis::new(&function);
        assert_eq!(analysis.stable_ref_cell_payload_type(slot), None);
    }

    /// A concrete alias keeps its cell ABI after eval widens the target's frame slot to Mixed.
    #[test]
    fn widened_local_alias_preserves_concrete_ref_cell_payload_type() {
        let mut function = Function::new(
            "widened_local_alias".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        let target = function.add_local(
            Some("target".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let source = function.add_local(
            Some("source".to_string()),
            IrType::Str,
            PhpType::Str,
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: target,
                    second: source,
                }),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }

        let analysis = LocalSlotAnalysis::new(&function);
        assert_eq!(analysis.stable_ref_cell_payload_type(target), Some(&PhpType::Str));
    }

    /// A promotion follows the target slot ABI even when its hidden owner widened independently.
    #[test]
    fn promoted_callable_uses_target_payload_type_instead_of_owner_storage() {
        let mut function = Function::new(
            "promoted_callable".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        let target = function.add_local(
            Some("callback".to_string()),
            IrType::I64,
            PhpType::Callable,
            LocalKind::PhpLocal,
        );
        let owner = function.add_local(
            Some("callback#ref".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::RefCell,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: target,
                    second: owner,
                }),
                IrType::Void,
                PhpType::Callable,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }

        let analysis = LocalSlotAnalysis::new(&function);
        assert_eq!(
            analysis.stable_ref_cell_payload_type(target),
            Some(&PhpType::Callable)
        );
    }

    /// An idempotent promotion does not override a transferred cell's concrete payload ABI.
    #[test]
    fn adopted_string_alias_ignores_idempotent_promotion_owner_type() {
        let mut function = Function::new(
            "adopted_string_alias".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        let target = function.add_local(
            Some("target".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let source = function.add_local(
            Some("source".to_string()),
            IrType::Str,
            PhpType::Str,
            LocalKind::PhpLocal,
        );
        let owner = function.add_local(
            Some("source#ref".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::RefCell,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let cell = builder.emit_const_i64(0);
            builder.emit(
                Op::AdoptRefCellPtr,
                vec![cell],
                Some(Immediate::LocalSlotPair {
                    first: source,
                    second: owner,
                }),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: source,
                    second: owner,
                }),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            builder.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: target,
                    second: source,
                }),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }

        let analysis = LocalSlotAnalysis::new(&function);
        assert_eq!(analysis.stable_ref_cell_payload_type(source), Some(&PhpType::Str));
        assert_eq!(analysis.stable_ref_cell_payload_type(target), Some(&PhpType::Str));
    }

    /// Verifies AArch64 cleanup guards skip raw release when the runtime slot is a cell.
    #[test]
    fn dynamic_release_emits_aarch64_representation_guard() {
        let asm = dynamic_release_asm(Target::new(Platform::Linux, Arch::AArch64));

        assert!(asm.contains("cbnz x0, .L_eir_main_raw_local_cleanup_done"), "{asm}");
    }

    /// Verifies x86_64 cleanup guards skip raw release when the runtime slot is a cell.
    #[test]
    fn dynamic_release_emits_x86_64_representation_guard() {
        let asm = dynamic_release_asm(Target::new(Platform::Linux, Arch::X86_64));

        assert!(asm.contains("test rax, rax"), "{asm}");
        assert!(asm.contains("jne .L_eir_main_raw_local_cleanup_done"), "{asm}");
    }

    /// Builds a conditional promotion followed by deferred cleanup for one target.
    fn dynamic_release_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        let slot = function.add_local(
            Some("value".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let owner = function.add_local(
            None,
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::RefCell,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            let promoted = builder.create_named_block("promoted", Vec::new());
            let raw = builder.create_named_block("raw", Vec::new());
            let merge = builder.create_named_block("merge", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let cond = builder.emit_const_bool(true);
            builder.terminate(Terminator::CondBr {
                cond,
                then_target: promoted,
                then_args: Vec::new(),
                else_target: raw,
                else_args: Vec::new(),
            });
            builder.position_at_end(promoted);
            builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot,
                    second: owner,
                }),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Br {
                target: merge,
                args: Vec::new(),
            });
            builder.position_at_end(raw);
            builder.terminate(Terminator::Br {
                target: merge,
                args: Vec::new(),
            });
            builder.position_at_end(merge);
            builder.emit(
                Op::ReleaseLocalSlot,
                Vec::new(),
                Some(Immediate::LocalSlot(slot)),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);

        generate_user_asm_from_ir(&module, false, false)
            .expect("dynamic ReleaseLocalSlot fixture should lower")
    }

    /// `IterStart` owner slots count as stored so prologue zero-init covers them.
    #[test]
    fn iter_start_owner_slot_counts_as_a_store() {
        let mut function =
            Function::new("iter_owner".to_string(), IrType::Void, PhpType::Void);
        let owner = function.add_local(
            Some("iter_owner".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::OwnedTemp,
        );
        let state = function.add_local(
            Some("iter_state".to_string()),
            IrType::Heap(crate::ir::IrHeapKind::Iterable),
            PhpType::Iterable,
            LocalKind::IteratorState,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let source = builder
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    None,
                    IrType::Heap(crate::ir::IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .expect("array_new produces a value");
            builder
                .emit(
                    Op::IterStart,
                    vec![source],
                    Some(Immediate::IterStart(crate::ir::IterStartMetadata::new(
                        state,
                        false,
                        Some(owner),
                        None,
                    ))),
                    IrType::Heap(crate::ir::IrHeapKind::Iterable),
                    PhpType::Iterable,
                    Ownership::MaybeOwned,
                )
                .expect("iter_start produces a value");
            builder.terminate(Terminator::Return { value: None });
        }
        let analysis = LocalSlotAnalysis::new(&function);
        assert!(analysis.has_store(owner));
    }
}

#[cfg(test)]
mod promotion_initialization_tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// First-use capture outputs need raw-slot initialization before their first promotion.
    #[test]
    fn fresh_capture_promotions_count_as_stores_on_every_target() {
        let source = "<?php preg_match('/a/', 'a', $single); preg_match_all('/b/', 'bb', $many);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower::tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(name).unwrap(),
            );
            let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
            let analysis = LocalSlotAnalysis::new(main);
            for output in ["single", "many"] {
                let slot = main.locals.iter().find(|local| local.name.as_deref() == Some(output)).unwrap();
                assert!(main.instructions.iter().any(|inst| inst.op == Op::PromoteLocalRefCell
                    && matches!(inst.immediate, Some(Immediate::LocalSlotPair { first, .. }) if first == slot.id)),
                    "{name}: {output} must promote its first output binding");
                assert!(analysis.has_store(slot.id), "{name}: {output} raw payload needs prologue zero initialization");
            }
            crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        }
    }

    /// A local only a skipped branch assigned needs a zeroed boxed slot before its promotion.
    ///
    /// The slot must be boxed for the whole frame: the statements after the branch are copied
    /// into its arms, so the arm that assigned the local shares the slot with the one that did not.
    #[test]
    fn conditionally_assigned_reference_sources_are_boxed_on_every_target() {
        let source = "<?php if ($argc > 5) { $x = 1; } $r = &$x; $r = 2; echo $x;";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower::tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(name).unwrap(),
            );
            let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
            let slot = main.locals.iter().find(|local| local.name.as_deref() == Some("x")).unwrap();
            assert_eq!(slot.php_type.codegen_repr(), PhpType::Mixed, "{name}: $x must be able to hold null");
            assert!(LocalSlotAnalysis::new(main).has_store(slot.id), "{name}: $x needs prologue zero initialization");
            let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            assert!(asm.contains("promote_assigned_local"), "{name}: promotion must box the missing value");
        }
    }
}
