//! Purpose:
//! Removes guard-only leases for local reads that final frame storage proves borrowed.
//!
//! Called from:
//! - Owned operand lowering records candidates; function ownership finalization resolves them.
//!
//! Key details:
//! - Actual owning conversions, reference-bound locals and explicit lifetime pins remain intact.
//! - A retained result used outside its parking store is never removed.
//! - Only a complete store/push/pop/release protocol may disappear, including with IR opt off.

use super::{Builder, Immediate, LocalKind, LocalSlotId, Op, Ownership, ValueDef, ValueId};

impl Builder<'_> {
    /// Records a speculative guard lease without committing to its final frame representation.
    pub(crate) fn record_provisional_operand_owner(
        &mut self, source: ValueId, retained: ValueId, slot: LocalSlotId,
    ) {
        if source != retained {
            self.provisional_operand_owners.insert(slot, (source, retained));
        }
    }

    /// Keeps a lease whose consumer must survive replacement of its lending local.
    pub(crate) fn preserve_operand_owner(&mut self, slot: LocalSlotId) {
        self.provisional_operand_owners.remove(&slot);
    }

    /// Erases a complete guard-only protocol only when its source has no independent owner.
    pub(super) fn prune_provisional_operand_owners(&mut self) {
        let candidates = std::mem::take(&mut self.provisional_operand_owners);
        if candidates.is_empty() { return; }
        let uses = self.func.value_use_counts();
        let by_ref_parameters: std::collections::HashSet<_> = self.func.params.iter()
            .filter(|param| param.by_ref).map(|param| param.name.clone()).collect();
        let mut slot_uses = std::collections::HashMap::<LocalSlotId, Vec<usize>>::new();
        let mut promoted = std::collections::HashSet::new();
        for (index, inst) in self.func.instructions.iter().enumerate() {
            if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
                slot_uses.entry(slot).or_default().push(index);
                if matches!(inst.op, Op::PromoteLocalRefCell | Op::AliasLocalRefCell | Op::LoadLocalRefCellPtr) {
                    promoted.insert(slot);
                }
            }
        }
        for (slot, (source, retained)) in candidates {
            if uses.get(&retained).copied() != Some(1) { continue; }
            let Some(value) = self.func.value(source) else { continue; };
            if value.ownership == Ownership::Owned { continue; }
            let ValueDef::Instruction { inst: load_id, .. } = value.def else { continue; };
            let load = &self.func.instructions[load_id.as_raw() as usize];
            if !matches!(load.op, Op::LoadLocal | Op::LoadStaticLocal) { continue; }
            let Some(Immediate::LocalSlot(source_slot)) = load.immediate else { continue; };
            let local = &self.func.locals[source_slot.as_raw() as usize];
            if local.kind != LocalKind::PhpLocal
                || super::local_load_coercion_owns_result(&local.php_type, &value.php_type)
                || local.ref_cell_owner.is_some()
                || local.name.as_ref().is_some_and(|name| by_ref_parameters.contains(name))
            { continue; }
            if promoted.contains(&source_slot) { continue; }
            let Some(retain_value) = self.func.value(retained) else { continue; };
            let ValueDef::Instruction { inst: retain_id, .. } = retain_value.def else { continue; };
            let retain = &self.func.instructions[retain_id.as_raw() as usize];
            if retain.op != Op::Acquire || retain.immediate.is_some() || retain.operands != [source] {
                continue;
            }
            let mut protocol = Vec::new();
            let mut counts = [0; 4];
            let mut valid = true;
            let Some(indices) = slot_uses.get(&slot) else { continue; };
            for &index in indices {
                let inst = &self.func.instructions[index];
                let part = match inst.op {
                    Op::StoreLocal if inst.operands == [retained] => 0,
                    Op::PushCallOperandOwner => 1,
                    Op::PopCallOperandOwner => 2,
                    Op::ReleaseLocalSlot => 3,
                    _ => { valid = false; break; }
                };
                counts[part] += 1;
                protocol.push(index);
            }
            if !valid || counts != [1, 1, 1, 1] { continue; }
            for index in protocol.into_iter().chain(std::iter::once(retain_id.as_raw() as usize)) {
                super::neutralize_instruction(&mut self.func.instructions[index]);
            }
            self.func.locals[slot.as_raw() as usize].kind = LocalKind::BorrowedTemp;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Function, IrHeapKind, IrType, Terminator};
    use crate::types::PhpType;

    /// Builds the speculative owner protocol with one independently selectable refusal condition.
    fn fixture(control: usize) -> Function {
        let ty = PhpType::Object("Leaf".into());
        let ir = IrType::Heap(IrHeapKind::Object);
        let mut function = Function::new("provisional_owner".into(), IrType::Void, PhpType::Void);
        let source_slot = function.add_local(Some("value".into()), ir, ty.clone(), LocalKind::PhpLocal);
        let owner_slot = function.add_local(Some("owner".into()), ir, ty.clone(), LocalKind::OwnedTemp);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let source = builder.emit_load_local(source_slot, ir, ty.clone());
        let retained = builder.emit(Op::Acquire, vec![source],
            (control == 3).then_some(Immediate::Bool(true)), ir, ty.clone(), Ownership::Owned).unwrap();
        builder.emit_store_local(owner_slot, retained);
        for op in [Op::PushCallOperandOwner, Op::PopCallOperandOwner, Op::ReleaseLocalSlot] {
            builder.emit(op, Vec::new(), Some(Immediate::LocalSlot(owner_slot)),
                IrType::Void, PhpType::Void, Ownership::NonHeap);
        }
        if control == 1 {
            builder.widen_local_storage_type(source_slot, PhpType::Mixed);
        }
        if control == 2 {
            builder.emit(Op::PromoteLocalRefCell, Vec::new(), Some(Immediate::LocalSlot(source_slot)),
                IrType::Void, PhpType::Void, Ownership::NonHeap);
        }
        if control == 4 {
            builder.emit(Op::Release, vec![retained], None,
                IrType::Void, PhpType::Void, Ownership::NonHeap);
        }
        if control == 5 {
            builder.emit_load_local(owner_slot, ir, ty);
        }
        if control == 6 {
            builder.set_value_ownership(source, Ownership::Owned);
        }
        if control == 8 {
            builder.func.locals[source_slot.as_raw() as usize].kind = LocalKind::StaticLocal;
        }
        builder.terminate(Terminator::Return { value: None });
        builder.record_provisional_operand_owner(source, retained, owner_slot);
        if control == 7 {
            builder.preserve_operand_owner(owner_slot);
        }
        builder.prune_borrowed_local_load_guard_ops();
        function
    }

    /// A final borrowed read removes the entire speculative lease, also without optimizer passes.
    #[test]
    fn provisional_operand_owner_removes_only_complete_borrowed_guard() {
        let function = fixture(0);
        for op in [Op::Acquire, Op::StoreLocal, Op::PushCallOperandOwner,
            Op::PopCallOperandOwner, Op::ReleaseLocalSlot] {
            assert!(!function.instructions.iter().any(|inst| inst.op == op), "{op:?}");
        }
        assert!(function.instructions.iter().any(|inst| inst.op == Op::LoadLocal));
        assert_eq!(function.locals[1].kind, LocalKind::BorrowedTemp);
    }

    /// Owning unboxes, references, lifetime pins and observable parked values preserve their lease.
    #[test]
    fn provisional_operand_owner_preserves_independent_ownership_and_visible_guards() {
        for control in 1..=8 {
            let function = fixture(control);
            assert!(function.instructions.iter().any(|inst| inst.op == Op::Acquire), "control {control}");
            assert!(function.instructions.iter().any(|inst| inst.op == Op::PushCallOperandOwner),
                "control {control}");
        }
    }
}
