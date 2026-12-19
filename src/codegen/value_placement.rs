//! Purpose:
//! Maps EIR SSA values needing backing storage to stable stack slots.
//!
//! Called from:
//! - `crate::codegen` function and instruction lowering helpers.
//!
//! Key details:
//! - Scalar constants with recipes or registers need no backing slots.
//! - Other non-void values retain slots, including runtime ownership markers.

use std::collections::HashMap;

use crate::ir::{Function, Immediate, IrType, Op, Ownership, ValueDef, ValueId};
use crate::types::PhpType;
use crate::ir_passes::Allocation;

/// Backing stack slots and dynamic return-ownership markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValuePlacement {
    pub slot_of: HashMap<ValueId, usize>,
    pub runtime_return_ownership_slot_of: HashMap<ValueId, usize>,
    pub total_slot_bytes: usize,
}

impl ValuePlacement {
    /// Returns the frame-pointer-relative byte offset for a value if it has a slot.
    pub fn slot(&self, value: ValueId) -> Option<usize> {
        self.slot_of.get(&value).copied()
    }

    /// Returns the spill slot for a dynamic PHP-call return ownership marker.
    pub fn runtime_return_ownership_slot(&self, value: ValueId) -> Option<usize> {
        self.runtime_return_ownership_slot_of.get(&value).copied()
    }
}

/// Returns true when a value receives a path-specific runtime ownership marker.
fn publishes_runtime_ownership_status(func: &Function, value: ValueId) -> bool {
    let Some(value) = func.value(value) else {
        return false;
    };
    let ValueDef::Instruction { inst, .. } = value.def else {
        return false;
    };
    let Some(instruction) = func.instruction(inst) else {
        return false;
    };
    if matches!(instruction.op, Op::Call | Op::FunctionVariantCall) {
        return true;
    }
    // `(string) $mixed` written in the source carries ExplicitCastTarget and publishes the same
    // runtime marker through the shared string-cast lowering.
    if instruction.op != Op::Cast
        || !matches!(
            instruction.immediate,
            Some(Immediate::CastTarget(IrType::Str) | Immediate::ExplicitCastTarget(IrType::Str))
        )
    {
        return false;
    }
    let Some(source) = instruction.operands.first().copied() else {
        return false;
    };
    func.value(source).is_some_and(|source| {
        match source.php_type.codegen_repr() {
            PhpType::Mixed | PhpType::Union(_) => true,
            PhpType::Object(class) => class.trim_start_matches('\\').is_empty(),
            _ => false,
        }
    })
}

/// Allocates backing slots, omitting constants handled by the allocation recipe table.
pub fn allocate(func: &Function, allocation: &Allocation) -> ValuePlacement {
    let mut slot_of = HashMap::new();
    let mut runtime_return_ownership_slot_of = HashMap::new();
    let mut offset = 0usize;
    for (index, value) in func.values.iter().enumerate() {
        let value_id = ValueId::from_raw(index as u32);
        let bytes = bytes_for(value.ir_type);
        if bytes == 0 || allocation.is_constant(value_id) {
            continue;
        }
        offset += bytes;
        slot_of.insert(value_id, offset);
        if value.ownership == Ownership::MaybeOwned
            && publishes_runtime_ownership_status(func, value_id)
        {
            offset += 8;
            runtime_return_ownership_slot_of.insert(value_id, offset);
        }
    }
    ValuePlacement {
        slot_of,
        runtime_return_ownership_slot_of,
        total_slot_bytes: align_to_16(offset),
    }
}

/// Returns the slot size for one EIR storage type.
pub fn bytes_for(ty: IrType) -> usize {
    match ty {
        IrType::I64 | IrType::F64 | IrType::Heap(_) => 8,
        IrType::Str | IrType::TaggedScalar => 16,
        IrType::Void => 0,
    }
}

/// Rounds a byte count up to the next 16-byte stack-alignment boundary.
fn align_to_16(bytes: usize) -> usize {
    (bytes + 15) & !15
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for Phase 04 EIR value placement.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - These tests verify the stack-slot contract before instruction lowering uses it.

    use crate::ir_passes::Allocation;
    use crate::ir::{
        Builder, DataId, Function, Immediate, IrHeapKind, IrType, LocalSlotId, Op, Ownership,
    };
    use crate::types::PhpType;

    use super::{allocate, bytes_for};

    /// Verifies one integer value gets one 8-byte slot and a 16-byte aligned frame area.
    #[test]
    fn allocates_one_i64_value_slot() {
        let mut function = Function::new("test".to_string(), IrType::I64, PhpType::Int);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(7);

        let placement = allocate(&function, &Allocation::all_spilled());

        assert_eq!(placement.slot(value), Some(8));
        assert_eq!(placement.total_slot_bytes, 16);
    }

    /// Verifies string values reserve both pointer and length words in placement.
    #[test]
    fn allocates_string_value_as_two_words() {
        let mut function = Function::new("test".to_string(), IrType::Str, PhpType::Str);
        let data_id = crate::ir::DataId::from_raw(0);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_str(data_id);

        let placement = allocate(&function, &Allocation::all_spilled());

        assert_eq!(placement.slot(value), Some(16));
        assert_eq!(placement.total_slot_bytes, 16);
    }

    /// Verifies void storage does not consume a spill slot.
    #[test]
    fn void_values_have_no_slot_size() {
        assert_eq!(bytes_for(IrType::Void), 0);
    }

    /// Verifies iterator handles keep an ordinary opaque-handle spill slot.
    #[test]
    fn allocates_iter_start_value_as_iterator_state() {
        let mut function = Function::new("test".to_string(), IrType::I64, PhpType::Int);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let array = builder
            .emit(
                Op::ArrayNew,
                Vec::new(),
                None,
                IrType::Heap(IrHeapKind::Array),
                PhpType::Array(Box::new(PhpType::Int)),
                Ownership::Owned,
            )
            .expect("array_new produces a value");
        let iterator = builder
            .emit(
                Op::IterStart,
                vec![array],
                Some(Immediate::IterStart(crate::ir::IterStartMetadata::new(
                    LocalSlotId::from_raw(0),
                    false,
                    None,
                    None,
                ))),
                IrType::Heap(IrHeapKind::Iterable),
                PhpType::Iterable,
                Ownership::MaybeOwned,
            )
            .expect("iter_start produces a value");

        let placement = allocate(&function, &Allocation::all_spilled());

        assert_eq!(placement.slot(array), Some(8));
        assert_eq!(placement.slot(iterator), Some(16));
        assert_eq!(placement.total_slot_bytes, 16);
    }

    /// Verifies only ambiguous direct PHP-call results reserve a marker spill slot.
    #[test]
    fn allocates_runtime_ownership_slot_for_maybe_owned_call_result() {
        let mut function = Function::new(
            "test".to_string(),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
        );
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let result = builder
            .emit(
                Op::Call,
                Vec::new(),
                Some(crate::ir::Immediate::Data(DataId::from_raw(0))),
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::MaybeOwned,
            )
            .expect("call produces a value");

        let placement = allocate(&function, &Allocation::all_spilled());

        assert_eq!(placement.slot(result), Some(8));
        assert_eq!(placement.runtime_return_ownership_slot(result), Some(16));
        assert_eq!(placement.total_slot_bytes, 16);
    }

    /// Verifies a Mixed-to-string cast reserves a spill for its per-tag ownership marker.
    #[test]
    fn allocates_runtime_ownership_slot_for_mixed_string_cast() {
        let mut function = Function::new("test".to_string(), IrType::Str, PhpType::Str);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let source = builder
            .emit(
                Op::LoadGlobal,
                Vec::new(),
                Some(Immediate::GlobalName(DataId::from_raw(0))),
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::Borrowed,
            )
            .expect("load_global produces a value");
        let result = builder
            .emit(
                Op::Cast,
                vec![source],
                Some(Immediate::CastTarget(IrType::Str)),
                IrType::Str,
                PhpType::Str,
                Ownership::MaybeOwned,
            )
            .expect("cast produces a value");

        let placement = allocate(&function, &Allocation::all_spilled());

        assert_eq!(placement.runtime_return_ownership_slot(result), Some(32));
    }

    /// Only an erased object cast publishes the formatter's dynamic string ownership marker.
    #[test]
    fn erased_object_string_cast_reserves_ownership_without_changing_concrete_calls() {
        for class in ["", "ConcreteStringable"] {
            let mut function = Function::new("cast".into(), IrType::Str, PhpType::Str);
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", vec![]);
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let source_type = PhpType::Object(class.into());
            let source = builder.emit(Op::LoadGlobal, vec![],
                Some(Immediate::GlobalName(DataId::from_raw(0))),
                IrType::from_php(&source_type), source_type, Ownership::Borrowed).unwrap();
            let result = builder.emit(Op::Cast, vec![source],
                Some(Immediate::CastTarget(IrType::Str)),
                IrType::Str, PhpType::Str, Ownership::MaybeOwned).unwrap();
            let placement = allocate(&function, &Allocation::all_spilled());
            assert_eq!(placement.runtime_return_ownership_slot(result),
                if class.is_empty() { Some(32) } else { None }, "{class}");
        }
    }
}
