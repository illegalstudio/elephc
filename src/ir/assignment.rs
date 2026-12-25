//! Purpose:
//! Says which instructions assign or unset a frame slot, and keeps hidden "assigned" flags for
//! the locals lowering asks about.
//!
//! Called from:
//! - `crate::ir::Builder::emit_with_effects()`, which updates the flags as instructions appear.
//! - `crate::ir_lower::unassigned_reads`, which runs the same rule as a dataflow transfer.
//!
//! Key details:
//! - The rule errs towards "assigned": a flag set too early only gives the answer the raw slot
//!   would, while a missed assignment would read a real value as `null`.
//! - A by-reference argument reaches its call as a plain `load_local` the backend resolves back
//!   to the slot. Loads made to read a value are recorded, so every other load handed to a call
//!   counts as a write through the slot's address.

use std::collections::{HashMap, HashSet};

use super::{Function, Immediate, InstId, LocalSlotId, Op, RuntimeCallTarget, ValueDef};

/// What one instruction does to the assigned state of a frame slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotEffect {
    Assigns(LocalSlotId),
    Unsets(LocalSlotId),
}

/// Flags and value loads of the function being built.
#[derive(Debug, Default)]
pub(crate) struct AssignmentTracker {
    /// Hidden boolean slot of each tracked local, by PHP name: a name rebound after `unset()`
    /// gets a new slot and keeps its flag.
    flags: HashMap<String, LocalSlotId>,
    /// Slot and reference-cell loads that read a PHP value rather than expose the slot.
    value_loads: HashSet<InstId>,
}

impl AssignmentTracker {
    /// Replaces the tracked locals and forgets the loads of the previous lowering.
    pub(crate) fn begin(&mut self, flags: HashMap<String, LocalSlotId>) {
        self.flags = flags;
        self.value_loads.clear();
    }

    /// Returns the flag slot of a tracked PHP name.
    pub(crate) fn flag(&self, name: &str) -> Option<LocalSlotId> {
        self.flags.get(name).copied()
    }

    /// Records that `load` reads its slot's value.
    pub(crate) fn mark_value_load(&mut self, load: InstId) {
        self.value_loads.insert(load);
    }

    /// Forgets `inst`: a restored function reuses the ids of the instructions it discarded.
    pub(crate) fn forget(&mut self, inst: InstId) {
        self.value_loads.remove(&inst);
    }

    /// Returns whether `load` was recorded as reading its slot's value.
    pub(crate) fn is_value_load(&self, load: InstId) -> bool {
        self.value_loads.contains(&load)
    }

    /// Returns the flag writes `inst` calls for, as flag slot and new state.
    pub(crate) fn flag_updates(&self, function: &Function, inst: InstId) -> Vec<(LocalSlotId, bool)> {
        if self.flags.is_empty() {
            return Vec::new();
        }
        self.slot_effects(function, inst).into_iter().filter_map(|effect| {
            let (slot, assigned) = match effect {
                SlotEffect::Assigns(slot) => (slot, true),
                SlotEffect::Unsets(slot) => (slot, false),
            };
            let name = function.locals.get(slot.as_raw() as usize)?.name.as_deref()?;
            Some((*self.flags.get(name)?, assigned))
        }).collect()
    }

    /// Returns the slots `inst` assigns or unsets.
    ///
    /// An operation that names a slot and is not a read, a release or an `unset` assigns it,
    /// including the ones that bind the slot to a reference cell.
    pub(crate) fn slot_effects(&self, function: &Function, inst: InstId) -> Vec<SlotEffect> {
        let Some(instruction) = function.instruction(inst) else { return Vec::new() };
        let mut effects = Vec::new();
        match (instruction.op, &instruction.immediate) {
            // `str_append` consumes the slot's string; the store it must be followed by assigns.
            (Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue | Op::LoadLocalRefCellPtr
                | Op::ReleaseLocalSlot | Op::ReleaseRawLocalSlot | Op::StrAppend, _) => {}
            (Op::UnsetLocal | Op::ZeroLocalSlot, Some(Immediate::LocalSlot(slot))) => effects.push(SlotEffect::Unsets(*slot)),
            // Top-level code unsets a local by storing `null`, which a concrete slot cannot
            // represent. An assigned `null` reads the same either way.
            (Op::StoreLocal, Some(Immediate::LocalSlot(slot)))
                if instruction.operands.first().is_some_and(|value| is_null_constant(function, *value)) =>
                effects.push(SlotEffect::Unsets(*slot)),
            (_, Some(Immediate::LocalSlot(slot))) => effects.push(SlotEffect::Assigns(*slot)),
            (_, Some(Immediate::LocalSlotPair { first, second }
                | Immediate::PropertyRefCell { first, second, .. })) =>
                effects.extend([SlotEffect::Assigns(*first), SlotEffect::Assigns(*second)]),
            _ => {}
        }
        if passes_references(instruction.op, instruction.immediate.as_ref()) {
            effects.extend(instruction.operands.iter()
                .filter_map(|operand| self.exposed_slot(function, *operand)).map(SlotEffect::Assigns));
        }
        effects
    }

    /// Returns the slot whose address a load operand hands over, or `None` for a value read.
    pub(crate) fn exposed_slot(&self, function: &Function, operand: super::ValueId) -> Option<LocalSlotId> {
        let ValueDef::Instruction { inst, .. } = function.value(operand)?.def else { return None };
        let load = function.instruction(inst)?;
        match (load.op, &load.immediate) {
            (Op::LoadLocal | Op::LoadRefCell, Some(Immediate::LocalSlot(slot))) if !self.is_value_load(inst) => Some(*slot),
            _ => None,
        }
    }
}

/// Returns whether a value is the `null` literal, boxed or not.
fn is_null_constant(function: &Function, mut value: super::ValueId) -> bool {
    loop {
        let Some(ValueDef::Instruction { inst, .. }) = function.value(value).map(|value| value.def)
            else { return false };
        let Some(inst) = function.instruction(inst) else { return false };
        match (inst.op, inst.operands.first()) {
            (Op::ConstNull, _) => return true,
            (Op::MixedBox | Op::Acquire | Op::Move, Some(source)) => value = *source,
            _ => return false,
        }
    }
}

/// Returns whether an operation can write through an operand's storage address.
fn passes_references(op: Op, immediate: Option<&Immediate>) -> bool {
    match op {
        // Creating an empty container for a first write returns it; the store that follows
        // assigns the local.
        Op::RuntimeCall => !matches!(immediate, Some(Immediate::RuntimeCall(
            RuntimeCallTarget::AutoVivifyArray | RuntimeCallTarget::AutoVivifyHash))),
        Op::Call | Op::FunctionVariantCall | Op::MethodCall | Op::StaticMethodCall
        | Op::NullsafeMethodCall | Op::IteratorMethodCall | Op::EvalStaticMethodCall
        | Op::ClosureCall | Op::ExprCall | Op::CallableDescriptorInvoke | Op::PipeCall
        | Op::ExternCall | Op::SplRuntimeCall | Op::ObjectNew | Op::EvalObjectNew
        | Op::DynamicObjectNew | Op::DynamicObjectNewMixed | Op::ClosureCapture | Op::ClosureNew
        | Op::EvalFunctionCall | Op::EvalFunctionCallArray | Op::EvalLiteralCall => true,
        _ => false,
    }
}
