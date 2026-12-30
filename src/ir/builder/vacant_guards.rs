//! Purpose:
//! Marks private object-guard stores whose previous value is provably empty.
//!
//! Called from:
//! - Builder ownership finalization, after provisional operand roots are resolved.
//!
//! Key details:
//! - A complete single-block guard protocol clears its slot on every normal block exit.
//! - Unwinding drains published guard slots; the frame initializes them to null.
//! - Retains, guard publication and final retirement remain unchanged.

use super::{Builder, Immediate, LocalKind, LocalSlotId, Op, Ownership};
use std::collections::{HashMap, HashSet};

impl Builder<'_> {
    /// Applies private guard proofs after lowering has finalized producer ownership metadata.
    pub(crate) fn finalize_private_object_guards(&mut self) {
        self.mark_vacant_object_guard_stores();
        self.coalesce_constructed_object_guards();
    }

    /// Skips retirement of an empty predecessor without removing any live ownership protocol.
    pub(super) fn mark_vacant_object_guard_stores(&mut self) {
        if !self.func.locals.iter().any(|local| {
            matches!(local.kind, LocalKind::HiddenTemp | LocalKind::OwnedTemp)
                && matches!(local.php_type, crate::types::PhpType::Object(_))
        }) { return; }
        let mut uses = HashMap::<LocalSlotId, Vec<(usize, usize)>>::new();
        let mut escaped = HashSet::new();
        for (block_index, block) in self.func.blocks.iter().enumerate() {
            for id in &block.instructions {
                let index = id.as_raw() as usize;
                match self.func.instructions[index].immediate {
                    Some(Immediate::LocalSlot(slot)) => uses.entry(slot).or_default().push((block_index, index)),
                    Some(Immediate::LocalSlotPair { first, second })
                    | Some(Immediate::PropertyRefCell { first, second, .. }) => {
                        escaped.extend([first, second]);
                    }
                    Some(Immediate::IterStart(metadata)) => escaped.extend(metadata.local_slots()),
                    _ => {}
                }
            }
        }
        for (slot, sites) in uses {
            let local = &self.func.locals[slot.as_raw() as usize];
            if !matches!(local.kind, LocalKind::HiddenTemp | LocalKind::OwnedTemp) || local.ref_cell_owner.is_some()
                || local.is_reference_argument_owner || escaped.contains(&slot)
                || self.func.no_epilogue_cleanup_slots.contains(&slot)
                || !matches!(local.php_type, crate::types::PhpType::Object(_))
                || sites.len() != 4 || sites.iter().any(|(block, _)| *block != sites[0].0)
            { continue; }
            let ops = sites.iter().map(|(_, index)| self.func.instructions[*index].op).collect::<Vec<_>>();
            let store = match ops.as_slice() {
                [Op::StoreLocal, Op::PushCallOperandOwner, Op::PopCallOperandOwner, Op::ReleaseLocalSlot] => sites[0].1,
                [Op::PushCallOperandOwner, Op::StoreLocal, Op::PopCallOperandOwner, Op::UnsetLocal] => sites[1].1,
                _ => continue,
            };
            let inst = &self.func.instructions[store];
            let Some(value) = inst.operands.first().and_then(|id| self.func.value(*id)) else { continue; };
            if inst.operands.len() != 1 || value.php_type != local.php_type
                || value.ir_type != local.ir_type || value.ownership != Ownership::Owned
            { continue; }
            self.func.instructions[store].effects = Op::StoreLocal.default_effects();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Effects, Function, IrHeapKind, IrType, Terminator};
    use crate::types::PhpType;

    /// Constructs a repeated guard block with independently selectable invalidating uses.
    fn guarded_store(control: usize, prepublished: bool) -> Function {
        let ty = PhpType::Object("Guarded".into());
        let ir = IrType::Heap(IrHeapKind::Object);
        let mut function = Function::new("guard".into(), IrType::Void, PhpType::Void);
        let kind = if control == 1 { LocalKind::PhpLocal }
            else if prepublished { LocalKind::OwnedTemp } else { LocalKind::HiddenTemp };
        let slot = function.add_local(Some("guard".into()), ir, ty.clone(), kind);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit(Op::ObjectNew, Vec::new(), None, ir, ty.clone(), Ownership::Owned).unwrap();
        if prepublished {
            builder.emit(Op::PushCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(slot)),
                IrType::Void, PhpType::Void, Ownership::NonHeap);
        }
        builder.emit_store_local(slot, value);
        let store = builder.func.instructions.len() - 1;
        builder.func.instructions[store].effects = Effects::all();
        if !prepublished {
            builder.emit(Op::PushCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(slot)),
                IrType::Void, PhpType::Void, Ownership::NonHeap);
        }
        if control == 2 { builder.emit_load_local(slot, ir, ty); }
        if control == 3 {
            let end = builder.create_named_block("end", Vec::new());
            builder.terminate(Terminator::Br { target: end, args: Vec::new() });
            builder.position_at_end(end);
        }
        builder.emit(Op::PopCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(slot)),
            IrType::Void, PhpType::Void, Ownership::NonHeap);
        if control != 4 {
            builder.emit(if prepublished { Op::UnsetLocal } else { Op::ReleaseLocalSlot },
                Vec::new(), Some(Immediate::LocalSlot(slot)), IrType::Void, PhpType::Void, Ownership::NonHeap);
        }
        if control == 5 { builder.func.locals[slot.as_raw() as usize].is_reference_argument_owner = true; }
        if control == 6 { builder.func.locals[slot.as_raw() as usize].php_type = PhpType::Mixed; }
        if control == 7 { builder.set_value_ownership(value, Ownership::Borrowed); }
        if control == 8 { builder.func.no_epilogue_cleanup_slots.insert(slot); }
        builder.terminate(Terminator::Br { target: entry, args: Vec::new() });
        builder.mark_vacant_object_guard_stores();
        function
    }

    /// A complete private guard remains published and retired while its empty store cannot release.
    #[test]
    fn vacant_guards_preserve_the_complete_loop_owner_protocol() {
        for prepublished in [false, true] {
            let function = guarded_store(0, prepublished);
            let store = function.instructions.iter().find(|inst| inst.op == Op::StoreLocal).unwrap();
            assert!(!store.replaces_local_owner());
            for op in [Op::PushCallOperandOwner, Op::PopCallOperandOwner,
                if prepublished { Op::UnsetLocal } else { Op::ReleaseLocalSlot }] {
                assert_eq!(function.instructions.iter().filter(|inst| inst.op == op).count(), 1);
            }
        }
    }

    /// Visible, exposed, split, incomplete, converted and borrowed stores keep conservative release.
    #[test]
    fn vacant_guards_reject_every_incomplete_or_exposed_owner() {
        for control in 1..9 {
            for prepublished in [false, true] {
                let function = guarded_store(control, prepublished);
                assert!(function.instructions.iter().find(|inst| inst.op == Op::StoreLocal)
                    .unwrap().replaces_local_owner(), "control {control}, staged {prepublished}");
            }
        }
    }
}
