//! Purpose:
//! Keeps a constructed object's existing guard through an immediate assignment handoff.
//!
//! Called from:
//! - Builder ownership finalization, after vacant private guard stores are proven.
//!
//! Key details:
//! - Only complete private protocols in the same block qualify.
//! - The destination's independent lease and old-value retirement stay unchanged.
//! - The construction guard remains published until the assignment guard would retire.

use super::{Builder, Immediate, LocalKind, LocalSlotId, Op, Ownership};
use std::collections::{HashMap, HashSet};

impl Builder<'_> {
    /// Reuses a construction root across a contiguous, nonthrowing guard handoff.
    pub(super) fn coalesce_constructed_object_guards(&mut self) {
        if !self.func.instructions.iter().any(|inst| inst.op == Op::ObjectNew) { return; }
        let mut uses = HashMap::<LocalSlotId, Vec<(usize, usize)>>::new();
        let mut escaped = HashSet::new();
        for (block, body) in self.func.blocks.iter().enumerate() {
            for id in &body.instructions {
                let index = id.as_raw() as usize;
                match self.func.instructions[index].immediate {
                    Some(Immediate::LocalSlot(slot)) => uses.entry(slot).or_default().push((block, index)),
                    Some(Immediate::LocalSlotPair { first, second })
                    | Some(Immediate::PropertyRefCell { first, second, .. }) => {
                        escaped.extend([first, second]);
                    }
                    Some(Immediate::IterStart(metadata)) => escaped.extend(metadata.local_slots()),
                    _ => {}
                }
            }
        }
        let mut changes = Vec::new();
        for (block, body) in self.func.blocks.iter().enumerate() {
            for window in body.instructions.windows(6) {
                let indices: [usize; 6] = std::array::from_fn(|index| window[index].as_raw() as usize);
                let instructions = indices.map(|index| &self.func.instructions[index]);
                if instructions.map(|inst| inst.op) != [
                    Op::StoreLocal, Op::PopCallOperandOwner, Op::UnsetLocal,
                    Op::Acquire, Op::StoreLocal, Op::PushCallOperandOwner,
                ] { continue; }
                if instructions[0].replaces_local_owner() || instructions[4].replaces_local_owner() {
                    continue;
                }
                let (Some(Immediate::LocalSlot(first)), Some(Immediate::LocalSlot(second))) =
                    (&instructions[0].immediate, &instructions[4].immediate) else { continue; };
                let (first, second) = (*first, *second);
                if first == second || escaped.contains(&first) || escaped.contains(&second) { continue; }
                let (Some(first_sites), Some(second_sites)) = (uses.get(&first), uses.get(&second)) else { continue; };
                if first_sites.len() != 4 || second_sites.len() != 4
                    || first_sites.iter().chain(second_sites).any(|(site, _)| *site != block)
                    || first_sites[1..] != [(block, indices[0]), (block, indices[1]), (block, indices[2])]
                    || second_sites[..2] != [(block, indices[4]), (block, indices[5])]
                { continue; }
                let first_push = &self.func.instructions[first_sites[0].1];
                let second_pop = &self.func.instructions[second_sites[2].1];
                let second_release = &self.func.instructions[second_sites[3].1];
                if first_push.op != Op::PushCallOperandOwner || second_pop.op != Op::PopCallOperandOwner
                    || second_release.op != Op::ReleaseLocalSlot
                { continue; }
                let a = &self.func.locals[first.as_raw() as usize];
                let b = &self.func.locals[second.as_raw() as usize];
                if a.kind != LocalKind::OwnedTemp || b.kind != LocalKind::HiddenTemp
                    || [a, b].iter().any(|local| local.ref_cell_owner.is_some() || local.is_reference_argument_owner)
                    || a.php_type != b.php_type || a.ir_type != b.ir_type
                    || !matches!(a.php_type, crate::types::PhpType::Object(_))
                { continue; }
                let [value] = instructions[0].operands.as_slice() else { continue; };
                if instructions[4].operands != [*value] || instructions[3].operands != [*value]
                    || instructions[3].immediate.is_some()
                    || self.value_defining_op(*value) != Some(Op::ObjectNew)
                    || self.value_ownership(*value) != Ownership::Owned
                    || self.value_php_type(*value) != a.php_type
                { continue; }
                changes.push((first, indices, second_sites[2].1, second_sites[3].1));
            }
        }
        for (slot, indices, pop, release) in changes {
            for index in [indices[1], indices[2], indices[4], indices[5]] {
                super::neutralize_instruction(&mut self.func.instructions[index]);
            }
            for index in [pop, release] {
                self.func.instructions[index].immediate = Some(Immediate::LocalSlot(slot));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Function, IrHeapKind, IrType, Terminator};
    use crate::types::PhpType;

    /// Builds a guarded construction followed by an assignment with its own destination lease.
    fn handoff(control: usize) -> Function {
        let ty = PhpType::Object("Guarded".into());
        let ir = IrType::Heap(IrHeapKind::Object);
        let mut function = Function::new("handoff".into(), IrType::Void, PhpType::Void);
        let first = function.add_local(Some("construction".into()), ir, ty.clone(), LocalKind::OwnedTemp);
        let second = function.add_local(Some("source".into()), ir, ty.clone(), LocalKind::HiddenTemp);
        let destination = function.add_local(Some("destination".into()), ir, ty.clone(), LocalKind::PhpLocal);
        let mut builder = Builder::new(&mut function);
        let block = builder.create_named_block("entry", Vec::new());
        builder.set_entry(block);
        builder.position_at_end(block);
        builder.emit(Op::PushCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(first)),
            IrType::Void, PhpType::Void, Ownership::NonHeap);
        let value = builder.emit(if control == 1 { Op::MethodCall } else { Op::ObjectNew },
            Vec::new(), None, ir, ty.clone(), Ownership::Owned).unwrap();
        builder.emit_store_local(first, value);
        builder.emit(Op::PopCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(first)),
            IrType::Void, PhpType::Void, Ownership::NonHeap);
        builder.emit(Op::UnsetLocal, Vec::new(), Some(Immediate::LocalSlot(first)),
            IrType::Void, PhpType::Void, Ownership::NonHeap);
        let retained = builder.emit(Op::Acquire, vec![value],
            if control == 2 { Some(Immediate::Bool(true)) } else { None },
            ir, ty.clone(), Ownership::Owned).unwrap();
        builder.emit_store_local(second, value);
        builder.emit(Op::PushCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(second)),
            IrType::Void, PhpType::Void, Ownership::NonHeap);
        builder.emit_store_local(destination, retained);
        if control == 3 { builder.emit_load_local(first, ir, ty.clone()); }
        if control == 4 { builder.emit_load_local(second, ir, ty.clone()); }
        if control == 5 {
            let end = builder.create_named_block("end", Vec::new());
            builder.terminate(Terminator::Br { target: end, args: Vec::new() });
            builder.position_at_end(end);
        }
        builder.emit(Op::PopCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(second)),
            IrType::Void, PhpType::Void, Ownership::NonHeap);
        builder.emit(Op::ReleaseLocalSlot, Vec::new(), Some(Immediate::LocalSlot(second)),
            IrType::Void, PhpType::Void, Ownership::NonHeap);
        if control == 6 { builder.func.locals[second.as_raw() as usize].is_reference_argument_owner = true; }
        if control == 7 { builder.set_value_ownership(value, Ownership::Borrowed); }
        builder.terminate(Terminator::Br { target: block, args: Vec::new() });
        builder.mark_vacant_object_guard_stores();
        if control == 8 {
            let store = builder.func.instructions.iter_mut().find(|inst| {
                inst.op == Op::StoreLocal && inst.immediate == Some(Immediate::LocalSlot(second))
            }).unwrap();
            store.effects = crate::ir::Effects::all();
        }
        builder.coalesce_constructed_object_guards();
        function
    }

    /// The source stays guarded through a throwing destination replacement without another retain.
    #[test]
    fn constructor_guard_remains_published_until_assignment_retirement() {
        let function = handoff(0);
        for op in [Op::PushCallOperandOwner, Op::PopCallOperandOwner, Op::ReleaseLocalSlot, Op::Acquire] {
            assert_eq!(function.instructions.iter().filter(|inst| inst.op == op).count(), 1, "{op:?}");
        }
        let root = &function.instructions.iter().find(|inst| inst.op == Op::PushCallOperandOwner).unwrap().immediate;
        for op in [Op::PopCallOperandOwner, Op::ReleaseLocalSlot] {
            assert_eq!(&function.instructions.iter().find(|inst| inst.op == op).unwrap().immediate, root);
        }
        assert_eq!(function.instructions.iter().filter(|inst| inst.op == Op::StoreLocal).count(), 2);
        assert!(!function.instructions.iter().any(|inst| inst.op == Op::UnsetLocal));
    }

    /// Incomplete, visible, split and independently pinned handoffs retain both guard records.
    #[test]
    fn constructor_guard_keeps_unproven_handoffs_separate() {
        for control in 1..9 {
            let function = handoff(control);
            assert_eq!(function.instructions.iter().filter(|inst| inst.op == Op::PushCallOperandOwner).count(), 2,
                "control {control}");
        }
    }
}
