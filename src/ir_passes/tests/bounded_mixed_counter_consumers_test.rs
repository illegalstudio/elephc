//! Purpose:
//! Checks comparison dispatch before numeric storage replay retains an integer counter.
//!
//! Called from:
//! - The focused EIR pass library test harness.
//!
//! Key details:
//! - A proven integer range alone cannot authorize a different PHP comparison rule.

use std::collections::HashMap;
use crate::ir::{validate_function, Builder, CmpPredicate, DataPool, IrHeapKind, IrType,
    LocalKind, LocalSlotId, Op, Ownership};
use crate::types::PhpType;
use super::bounded_mixed_counter_test::counter;
use crate::ir_passes::bounded_mixed_counter::BoundedMixedCounter;
use crate::ir_passes::driver::IrPass;

/// Storage trials reject representation-sensitive partners while preserving ordinary comparisons.
#[test]
fn bounded_mixed_counter_storage_preserves_comparison_partners() {
    for (op, unsafe_partner) in [(Op::LooseEq, PhpType::Mixed), (Op::LooseNotEq, PhpType::Mixed),
        (Op::Spaceship, PhpType::Bool), (Op::StrictEq, PhpType::Pointer(None)),
        (Op::StrictNotEq, PhpType::Pointer(None))] {
        for (php, accepted) in [(unsafe_partner, false), (PhpType::Int, true)] {
            let mut function = counter(CmpPredicate::Slt, 1, 0, false);
            let entry = function.blocks[0].id;
            let body = function.blocks[2].id;
            let entry_term = function.blocks[0].terminator.take().unwrap();
            let body_term = function.blocks[2].terminator.take().unwrap();
            {
                let mut b = Builder::new(&mut function);
                b.position_at_end(entry);
                let ty = if php == PhpType::Mixed { IrType::Heap(IrHeapKind::Mixed) } else { IrType::I64 };
                let other = b.add_local(Some("other".into()), ty, php.clone(), LocalKind::PhpLocal);
                let zero = if php == PhpType::Bool { b.emit_const_bool(false) } else { b.emit_const_i64(0) };
                b.emit_store_local(other, zero);
                b.terminate(entry_term);
                b.position_at_end(body);
                let value = b.emit_load_local(LocalSlotId::from_raw(1), IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
                let partner = b.emit_load_local(other, ty, php.clone());
                let result_php = if op == Op::Spaceship { PhpType::Int } else { PhpType::Bool };
                b.emit(op, vec![value, partner], None, IrType::I64, result_php, Ownership::NonHeap);
                b.terminate(body_term);
            }
            assert!(validate_function(&function).is_ok(), "{:?}", validate_function(&function));
            let proven = crate::ir_passes::prove_integer_slots(&function, &mut DataPool::default(), &HashMap::new());
            assert_eq!(proven.slots.contains(&LocalSlotId::from_raw(1)), accepted, "{op:?} with {php:?}");
        }
    }
}

/// Appends an indexed write to the fixture's body, with the counter as key or stored value,
/// optionally through a generated temporary copy the way a compound update snapshots its key.
fn counter_with_write(counter_is_key: bool, through_temporary: bool) -> crate::ir::Function {
    let mut function = counter(CmpPredicate::Slt, 1, 0, false);
    let body = function.blocks[2].id;
    let body_term = function.blocks[2].terminator.take().unwrap();
    let mixed = IrType::Heap(IrHeapKind::Mixed);
    let mut b = Builder::new(&mut function);
    b.position_at_end(body);
    let array_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let ir_array = IrType::Heap(IrHeapKind::Array);
    let array = b.emit(Op::ArrayNew, vec![], Some(crate::ir::Immediate::Capacity(4)), ir_array,
        array_ty.clone(), Ownership::Owned).unwrap();
    let mut value = b.emit_load_local(LocalSlotId::from_raw(1), mixed, PhpType::Mixed);
    if through_temporary {
        let temporary = b.add_local(Some(crate::names::generated_local_name("__elephc_compound_1")),
            mixed, PhpType::Mixed, LocalKind::PhpLocal);
        b.emit_store_local(temporary, value);
        value = b.emit_load_local(temporary, mixed, PhpType::Mixed);
    }
    let constant = b.emit_const_i64(3);
    let operands = if counter_is_key { vec![array, value, constant] } else { vec![array, constant, value] };
    b.emit(Op::ArraySetMixedKey, operands, None, ir_array, array_ty, Ownership::Owned);
    b.terminate(body_term);
    function
}

/// A write key is a by-value read: the pass unboxes the counter, but never a stored counter.
#[test]
fn bounded_mixed_counter_accepts_array_write_keys_only() {
    for (counter_is_key, accepted) in [(true, true), (false, false)] {
        let mut function = counter_with_write(counter_is_key, false);
        assert!(validate_function(&function).is_ok(), "{:?}", validate_function(&function));
        let ran = BoundedMixedCounter::default().run(&mut function, &mut DataPool::default());
        assert_eq!(ran, accepted, "counter_is_key={counter_is_key}");
    }
}

/// The storage replay proves a counter together with the generated copy of its key.
#[test]
fn bounded_mixed_counter_storage_follows_generated_key_copies() {
    let function = counter_with_write(true, true);
    let proven = crate::ir_passes::prove_integer_slots(&function, &mut DataPool::default(), &HashMap::new());
    assert!(proven.slots.contains(&LocalSlotId::from_raw(1)), "{:?}", proven.slots);
    assert_eq!(proven.slots.len(), 2, "the temporary is typed with its counter");
}
