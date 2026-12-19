//! Purpose:
//! Removes the per-iteration key binding of an array or hash `foreach` whose key local is never
//! read anywhere in the function.
//!
//! Called from:
//! - The fixed-point pass driver in `crate::ir_passes::driver`, both the native and the WASM set.
//!
//! Key details:
//! - Lowering always binds `foreach ($a as $k => $v)` by reading the key (a Mixed cell: one
//!   allocation on the WASM and native hash iterators alike), retaining it, releasing the slot's
//!   previous occupant, storing it, and dropping the read's own reference. When nothing ever
//!   loads the slot, the read, the retain, the store and the drop are unobservable, so they are
//!   neutralized to `nop`. The release of the previous occupant is kept: it may run a destructor
//!   (`$k = new D;` before the loop), and once it ran the slot is zero, so later iterations
//!   release nothing.
//! - The proof is entirely about the slot: every instruction naming it must be a plain
//!   `store_local` or `release_local_slot`. A `load_local` (including `compact`, by-value closure
//!   captures and `get_defined_vars`, which lower to loads), a ref-cell promotion, a by-reference
//!   capture, an `unset`, a global alias or any other slot-naming op keeps the slot. Functions
//!   with dynamic eval, and slots a literal eval fragment reads by name, are left alone because
//!   those reads name no slot operand.
//! - Only keys read from a statically known array (`Heap(Array)`) or hash (`Heap(Hash)`) source
//!   are removed. An object iterator's `key()` is user code and a dynamic iterable may be one.
//! - Every release of the slot stays, so whatever it held before the loop dies at the first
//!   binding as in php, and the epilogue still releases whatever the slot holds.
//! - A parameter slot is never touched: its entry value is the caller's, not a binding this
//!   function made.

use std::collections::{HashMap, HashSet};

use crate::ir::{
    DataPool, Function, Immediate, InstId, IrHeapKind, IrType, LocalKind, LocalSlotId, Op,
    ValueId,
};
use crate::types::PhpType;

use super::driver::IrPass;
use super::rewrite::{defining_instruction, neutralize_to_nop};

/// Dead foreach key binding elimination.
pub struct ForeachKeyElision;

impl IrPass for ForeachKeyElision {
    /// Returns the stable pass name used in driver diagnostics.
    fn name(&self) -> &'static str {
        "foreach-key-elision"
    }

    /// Only functions that read a key at all can contain a candidate.
    fn is_applicable(&self, function: &Function) -> bool {
        function
            .instructions
            .iter()
            .any(|inst| inst.op == Op::IterCurrentKey)
    }

    /// Neutralizes every key binding group whose slot is never observably read and reports
    /// whether any group was removed.
    fn run(&self, function: &mut Function, data: &mut DataPool) -> bool {
        if super::local_scope::has_dynamic_eval(function) {
            return false;
        }
        let uses = ValueUses::collect(function);
        let groups = collect_key_groups(function, &uses);
        if groups.is_empty() {
            return false;
        }
        let eval_reads: HashSet<LocalSlotId> = eval_read_slots(function, data).into_iter().collect();
        let mut changed = false;
        for group in groups {
            if eval_reads.contains(&group.slot)
                || !slot_can_lose_its_key(function, group.slot)
                || group.temps.iter().any(|&temp| !temp_is_write_only(function, temp))
            {
                continue;
            }
            let Some(pins) = displaced_occupant_pins(function, &uses, group.slot) else {
                continue;
            };
            let mut removed: Vec<InstId> = group.insts.into_iter().chain(pins).collect();
            removed.extend(emptied_root_instructions(function, &removed));
            for inst_id in removed {
                if let Some(inst) = function.instruction_mut(inst_id) {
                    neutralize_to_nop(inst);
                    changed = true;
                }
            }
        }
        changed
    }
}

/// One `iter_current_key` binding: the key read, every acquire, release and store of the key
/// or a copy of it, the PHP local that receives it, and the hidden roots that hold it meanwhile.
struct KeyGroup {
    slot: LocalSlotId,
    temps: Vec<LocalSlotId>,
    insts: Vec<InstId>,
}

/// Every instruction that uses each value, plus the values a terminator uses.
struct ValueUses {
    by_value: HashMap<ValueId, Vec<InstId>>,
    in_terminators: HashSet<ValueId>,
}

impl ValueUses {
    /// Indexes the operand uses of every instruction and terminator.
    fn collect(function: &Function) -> Self {
        let mut by_value: HashMap<ValueId, Vec<InstId>> = HashMap::new();
        for (index, inst) in function.instructions.iter().enumerate() {
            if inst.op == Op::Nop {
                continue;
            }
            for &operand in &inst.operands {
                by_value.entry(operand).or_default().push(InstId::from_raw(index as u32));
            }
        }
        let mut in_terminators = HashSet::new();
        for block in &function.blocks {
            if let Some(terminator) = &block.terminator {
                in_terminators.extend(terminator.used_values());
            }
        }
        Self { by_value, in_terminators }
    }

    /// The instructions using `value`, or `None` when a terminator also uses it.
    fn of(&self, value: ValueId) -> Option<&[InstId]> {
        if self.in_terminators.contains(&value) {
            return None;
        }
        Some(self.by_value.get(&value).map(Vec::as_slice).unwrap_or(&[]))
    }
}

/// Finds every key read of a statically known array or hash whose value, and every copy of it,
/// only flows into acquires, releases and stores: one PHP local and any number of hidden roots.
///
/// Lowering publishes a key in stages (a hidden root holds the fetched key while the value
/// binding is published, then a lifetime pin is stored into the key local), so the group is
/// the forward closure of the read rather than a fixed instruction window.
fn collect_key_groups(function: &Function, uses: &ValueUses) -> Vec<KeyGroup> {
    let mut groups = Vec::new();
    for (index, inst) in function.instructions.iter().enumerate() {
        if inst.op != Op::IterCurrentKey || !iterator_source_is_array_or_hash(function, inst) {
            continue;
        }
        let Some(key) = inst.result else {
            continue;
        };
        if let Some(group) = key_group(function, uses, InstId::from_raw(index as u32), key) {
            groups.push(group);
        }
    }
    groups
}

/// Follows `key` through acquires, releases and stores; `None` when any use is something else.
fn key_group(function: &Function, uses: &ValueUses, read: InstId, key: ValueId) -> Option<KeyGroup> {
    let mut insts = vec![read];
    let mut slot = None;
    let mut temps = Vec::new();
    let mut pending = vec![key];
    let mut seen = HashSet::new();
    while let Some(value) = pending.pop() {
        if !seen.insert(value) {
            continue;
        }
        for &user_id in uses.of(value)? {
            let user = function.instruction(user_id)?;
            match user.op {
                Op::Acquire => pending.push(user.result?),
                Op::Release => {}
                Op::StoreLocal => {
                    let Some(Immediate::LocalSlot(target)) = user.immediate else {
                        return None;
                    };
                    match function.locals.get(target.as_raw() as usize)?.kind {
                        LocalKind::HiddenTemp => temps.push(target),
                        LocalKind::PhpLocal if slot.is_none_or(|known| known == target) => {
                            slot = Some(target)
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            }
            if !insts.contains(&user_id) {
                insts.push(user_id);
            }
        }
    }
    Some(KeyGroup { slot: slot?, temps, insts })
}
/// Whether the iterator read by `key_read` walks a statically known array or hash.
fn iterator_source_is_array_or_hash(function: &Function, key_read: &crate::ir::Instruction) -> bool {
    let Some(&iterator) = key_read.operands.first() else {
        return false;
    };
    let Some(start) = defining_instruction(function, iterator) else {
        return false;
    };
    if start.op != Op::IterStart {
        return false;
    }
    let Some(&source) = start.operands.first() else {
        return false;
    };
    matches!(
        function.value(source).map(|value| value.ir_type),
        Some(IrType::Heap(IrHeapKind::Array | IrHeapKind::Hash))
    )
}

/// Whether the slot is an ordinary Mixed PHP local that this function (not its caller) bound.
fn slot_can_lose_its_key(function: &Function, slot: LocalSlotId) -> bool {
    let Some(local) = function.locals.get(slot.as_raw() as usize) else {
        return false;
    };
    if local.kind != LocalKind::PhpLocal || local.php_type.codegen_repr() != PhpType::Mixed {
        return false;
    }
    !function
        .params
        .iter()
        .any(|param| local.name.as_deref() == Some(param.name.as_str()))
}

/// The pins of `slot`'s displaced occupant, or `None` when something observes what the slot
/// holds. Every instruction naming the slot must be a store, a slot release, or a load whose
/// result only becomes a lifetime pin in a hidden root: lowering pins the occupant a binding
/// displaces until the replacement is published.
///
/// Once the key is no longer stored those pins are removed too. They load the slot with the
/// type it had at the loop entry, which after the first `release_local_slot` no longer matches
/// what the slot holds; and the occupant they kept alive still dies at that release, which
/// follows the value binding's publication as before.
fn displaced_occupant_pins(
    function: &Function,
    uses: &ValueUses,
    slot: LocalSlotId,
) -> Option<Vec<InstId>> {
    let mut pins = Vec::new();
    for (index, inst) in function.instructions.iter().enumerate() {
        if !names_slot(inst, slot)
            || matches!(inst.op, Op::StoreLocal | Op::ReleaseLocalSlot | Op::Nop)
        {
            continue;
        }
        if inst.op != Op::LoadLocal {
            return None;
        }
        pins.push(InstId::from_raw(index as u32));
        collect_pin_chain(function, uses, inst.result?, &mut pins)?;
    }
    Some(pins)
}

/// Appends every user of `value` when each one only acquires it into hidden roots or releases
/// it; `None` otherwise.
fn collect_pin_chain(
    function: &Function,
    uses: &ValueUses,
    value: ValueId,
    pins: &mut Vec<InstId>,
) -> Option<()> {
    for &user_id in uses.of(value)? {
        let user = function.instruction(user_id)?;
        match user.op {
            Op::Release => {}
            Op::Acquire => collect_pin_chain(function, uses, user.result?, pins)?,
            Op::StoreLocal => {
                let Some(Immediate::LocalSlot(target)) = user.immediate else {
                    return None;
                };
                let local = function.locals.get(target.as_raw() as usize)?;
                if local.kind != LocalKind::HiddenTemp || !temp_is_write_only(function, target) {
                    return None;
                }
            }
            _ => return None,
        }
        pins.push(user_id);
    }
    Some(())
}

/// Every remaining instruction naming a hidden root whose stores are all in `removed`.
///
/// Such a root never holds anything once the group is gone, and the frame only zeroes slots
/// that are stored, so its releases would read an uninitialized slot. Its owner-stack pushes
/// and pops go with them; they only ever pair with each other.
fn emptied_root_instructions(function: &Function, removed: &[InstId]) -> Vec<InstId> {
    let removed_set: HashSet<InstId> = removed.iter().copied().collect();
    let mut roots = HashSet::new();
    for &id in removed {
        let Some(inst) = function.instruction(id) else {
            continue;
        };
        let Some(Immediate::LocalSlot(target)) = inst.immediate else {
            continue;
        };
        let hidden = function
            .locals
            .get(target.as_raw() as usize)
            .is_some_and(|local| local.kind == LocalKind::HiddenTemp);
        if inst.op == Op::StoreLocal && hidden {
            roots.insert(target);
        }
    }
    roots.retain(|&root| {
        function.instructions.iter().enumerate().all(|(index, inst)| {
            inst.op != Op::StoreLocal
                || !names_slot(inst, root)
                || removed_set.contains(&InstId::from_raw(index as u32))
        })
    });
    function
        .instructions
        .iter()
        .enumerate()
        .filter(|(index, inst)| {
            inst.op != Op::Nop
                && roots.iter().any(|&root| names_slot(inst, root))
                && !removed_set.contains(&InstId::from_raw(*index as u32))
        })
        .map(|(index, _)| InstId::from_raw(index as u32))
        .collect()
}

/// Whether a hidden root is only stored, released and registered for exceptional cleanup.
fn temp_is_write_only(function: &Function, temp: LocalSlotId) -> bool {
    function.instructions.iter().all(|inst| {
        !names_slot(inst, temp)
            || matches!(
                inst.op,
                Op::StoreLocal
                    | Op::ReleaseLocalSlot
                    | Op::PushCallOperandOwner
                    | Op::PopCallOperandOwner
                    | Op::Nop
            )
    })
}

/// Whether the instruction names `slot` in its immediate.
fn names_slot(inst: &crate::ir::Instruction, slot: LocalSlotId) -> bool {
    match inst.immediate.as_ref() {
        Some(Immediate::LocalSlot(named)) => *named == slot,
        Some(Immediate::LocalSlotPair { first, second }) => *first == slot || *second == slot,
        Some(Immediate::IterStart(metadata)) => metadata.local_slots().any(|named| named == slot),
        _ => false,
    }
}

/// Slots a literal `eval` fragment reads by name without naming them as operands.
fn eval_read_slots(function: &Function, data: &DataPool) -> Vec<LocalSlotId> {
    super::dead_store::eval_literal_read_slots(function, data)
}
