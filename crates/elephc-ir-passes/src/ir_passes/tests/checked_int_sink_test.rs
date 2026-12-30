//! Purpose:
//! Regression tests for checked integer arithmetic specialization at integer-only sinks.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Hand-built EIR covers casts, typed stores, ref cells, acquire/release scaffolding,
//!   checked opcodes, and conservative rejection of Mixed, terminator, and pinned uses.
//! - Return and typed-local boundaries leave the complete TypeError text on the producer.

use elephc_ir::{
    validate_function, Builder, DataPool, Function, Immediate, IntBoundary, IrHeapKind, IrType,
    LocalKind, Op, Ownership, Terminator, ValueId,
};
use crate::ir_passes::checked_int_sink::CheckedIntSink;
use crate::ir_passes::driver::IrPass;
use elephc_core::value_model::PhpType;

/// Runs checked-int sink specialization once with an unused literal pool.
fn specialize(function: &mut Function) -> bool {
    CheckedIntSink.run(function, &mut DataPool::default())
}

/// Emits one boxed checked binary operation with the canonical Mixed metadata.
fn emit_checked(
    builder: &mut Builder<'_>,
    op: Op,
    lhs: ValueId,
    rhs: ValueId,
) -> ValueId {
    builder
        .emit(
            op,
            vec![lhs, rhs],
            None,
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            Ownership::Owned,
        )
        .expect("checked arithmetic result")
}

/// Emits an explicit PHP integer cast of a boxed Mixed value.
fn emit_int_cast(builder: &mut Builder<'_>, value: ValueId) -> ValueId {
    builder
        .emit(
            Op::Cast,
            vec![value],
            Some(Immediate::CastTarget(IrType::I64)),
            IrType::I64,
            PhpType::Int,
            Ownership::NonHeap,
        )
        .expect("integer cast result")
}

/// Checked add/sub/mul followed only by an integer cast become scalar ToInt ops.
#[test]
fn specializes_all_checked_integer_opcodes_at_cast_sinks() {
    for (source_op, specialized_op) in [
        (Op::ICheckedAdd, Op::ICheckedAddToInt),
        (Op::ICheckedSub, Op::ICheckedSubToInt),
        (Op::ICheckedMul, Op::ICheckedMulToInt),
    ] {
        let mut function = Function::new("cast_sink".to_string(), IrType::I64, PhpType::Int);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", vec![]);
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let lhs = builder.emit_const_i64(7);
            let rhs = builder.emit_const_i64(2);
            let checked = emit_checked(&mut builder, source_op, lhs, rhs);
            let cast = emit_int_cast(&mut builder, checked);
            let _ = builder.emit(
                Op::Release,
                vec![checked],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: Some(cast) });
        }

        assert!(
            CheckedIntSink.is_applicable(&function),
            "{source_op:?} should reach an integer sink"
        );
        assert!(specialize(&mut function), "{source_op:?} should specialize");
        assert_eq!(function.instructions[2].op, specialized_op);
        assert_eq!(function.instructions[2].result_type, IrType::I64);
        assert_eq!(function.instructions[2].result_php_type, PhpType::Int);
        assert_eq!(function.instructions[2].result_ownership, Ownership::NonHeap);
        assert!(function.instructions[2].effects.is_pure());
        assert_eq!(function.instructions[3].op, Op::Nop, "cast is removed");
        assert_eq!(function.instructions[4].op, Op::Nop, "release is removed");
        assert!(
            validate_function(&function).is_ok(),
            "specialized IR invalid: {:?}",
            validate_function(&function)
        );
        assert!(!specialize(&mut function), "the rewrite is idempotent");
    }
}

/// Emits one checked multiply observed only by `boundary` (carrying `immediate`), then returns
/// the boundary result.
fn boundary_function(boundary: Op, immediate: Immediate) -> Function {
    let mut function = Function::new("boundary_sink".to_string(), IrType::I64, PhpType::Int);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        let checked = emit_checked(&mut builder, Op::ICheckedMul, lhs, rhs);
        let narrowed = builder
            .emit(
                boundary, vec![checked], Some(immediate),
                IrType::I64, PhpType::Int, Ownership::NonHeap,
            )
            .expect("boundary result");
        let _ = builder.emit(
            Op::Release, vec![checked], None, IrType::Void, PhpType::Void, Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: Some(narrowed) });
    }
    function
}

/// A typed local's narrowing is a boundary sink: the producer keeps its complete message and
/// its strictness, coercive or `strict_types`.
#[test]
fn specializes_typed_local_narrowing_with_its_complete_message() {
    for strict in [false, true] {
        let mut data = DataPool::default();
        let message = data.intern_string("Typed local $value expects int");
        let boundary = IntBoundary { message, strict };
        let mut function =
            boundary_function(Op::TypedLocalCheckedToInt, Immediate::IntBoundary(boundary));
        assert!(validate_function(&function).is_ok());
        assert!(CheckedIntSink.is_applicable(&function));
        assert!(CheckedIntSink.run(&mut function, &mut data));
        assert_eq!(function.instructions[2].op, Op::ICheckedMulToInt);
        assert_eq!(function.instructions[2].immediate, Some(Immediate::IntBoundary(boundary)));
        assert!(function.instructions[2].effects.intersects(elephc_ir::Effects::MAY_THROW));
        assert_eq!(function.instructions[3].op, Op::Nop, "narrowing is removed");
        assert_eq!(function.instructions[4].op, Op::Nop, "release is removed");
        assert!(validate_function(&function).is_ok(), "{:?}", validate_function(&function));
        assert!(!CheckedIntSink.run(&mut function, &mut data), "the rewrite is idempotent");
    }
}

/// A typed-local narrowing marked to release its owned box loses the marker once fused: the
/// specialized producer allocates no box, and throws the bare message.
#[test]
fn specializes_marked_typed_local_narrowing_without_its_release_marker() {
    let mut data = DataPool::default();
    let marked = format!("{}Typed local $value expects int", elephc_ir::RETURN_INT_RELEASE_ON_REFUSAL);
    let marked = data.intern_string(&marked);
    let boundary = Immediate::IntBoundary(IntBoundary { message: marked, strict: false });
    let mut function = boundary_function(Op::TypedLocalCheckedToInt, boundary);
    assert!(CheckedIntSink.run(&mut function, &mut data));
    let Some(Immediate::IntBoundary(IntBoundary { message, strict: false })) =
        function.instructions[2].immediate
    else {
        panic!("typed local boundary");
    };
    assert_eq!(data.strings[message.as_raw() as usize], "Typed local $value expects int");
    assert!(validate_function(&function).is_ok(), "{:?}", validate_function(&function));
}

/// A sunk return boundary stores the complete message its overflow throws, marker removed,
/// and stays coercive: an overflowed float in the int range binds as the return boundary does.
#[test]
fn specializes_return_boundary_with_the_complete_float_returned_message() {
    let mut data = DataPool::default();
    let prefix = format!(
        "{}f(): Return value must be of type int, ",
        elephc_ir::RETURN_INT_RELEASE_ON_REFUSAL
    );
    let prefix = data.intern_string(&prefix);
    let mut function = boundary_function(Op::ReturnBoundaryMixedToInt, Immediate::Data(prefix));
    assert!(CheckedIntSink.run(&mut function, &mut data));
    assert_eq!(function.instructions[2].op, Op::ICheckedMulToInt);
    let Some(Immediate::IntBoundary(IntBoundary { message, strict: false })) =
        function.instructions[2].immediate
    else {
        panic!("coercive boundary");
    };
    assert_eq!(
        data.strings[message.as_raw() as usize],
        "f(): Return value must be of type int, float returned"
    );
    assert!(validate_function(&function).is_ok(), "{:?}", validate_function(&function));
}

/// Boolean casts share I64 storage but are normalization operations, not integer sinks.
#[test]
fn boolean_cast_is_not_an_integer_sink() {
    for op in [Op::ICheckedAdd, Op::ICheckedSub, Op::ICheckedMul] {
        let mut function = Function::new("bool_sink".to_string(), IrType::I64, PhpType::Bool);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", vec![]);
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let lhs = builder.emit_const_i64(7);
            let rhs = builder.emit_const_i64(2);
            let checked = emit_checked(&mut builder, op, lhs, rhs);
            let boolean = builder.emit(
                Op::Cast, vec![checked], Some(Immediate::CastTarget(IrType::I64)),
                IrType::I64, PhpType::Bool, Ownership::NonHeap,
            ).expect("boolean cast");
            builder.terminate(Terminator::Return { value: Some(boolean) });
        }
        assert!(validate_function(&function).is_ok());
        assert!(!CheckedIntSink.is_applicable(&function));
        assert!(!specialize(&mut function));
        assert_eq!(function.instructions[2].op, op);
        assert_eq!(function.instructions[3].op, Op::Cast);
        assert!(validate_function(&function).is_ok());
    }
}

/// Acquire/release scaffolding around a checked value is removed before an integer store.
#[test]
fn specializes_typed_local_store_through_acquire_release() {
    let mut function = Function::new("store_sink".to_string(), IrType::Void, PhpType::Void);
    let (checked, acquired);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let slot = builder.add_local(
            Some("result".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
        acquired = builder
            .emit(
                Op::Acquire,
                vec![checked],
                None,
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::Owned,
            )
            .expect("acquired result");
        builder.emit_store_local(slot, acquired);
        let _ = builder.emit(
            Op::Release,
            vec![checked],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: None });
    }

    assert!(specialize(&mut function));
    assert_eq!(function.instructions[2].op, Op::ICheckedAddToInt);
    assert_eq!(function.instructions[3].op, Op::Nop, "acquire is removed");
    assert_eq!(function.instructions[4].operands, vec![checked]);
    assert_eq!(function.instructions[5].op, Op::Nop, "release is removed");
    assert_ne!(checked, acquired, "fixture exercised a real acquire result");
    assert!(
        validate_function(&function).is_ok(),
        "specialized store IR invalid: {:?}",
        validate_function(&function)
    );
}

/// A ref-cell store whose carried alias type is Int is an integer-only sink.
#[test]
fn specializes_integer_ref_cell_store() {
    let mut function = Function::new("ref_cell_sink".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let slot = builder.add_local(
            Some("result".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        let checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
        let _ = builder.emit(
            Op::StoreRefCell,
            vec![checked],
            Some(Immediate::LocalSlot(slot)),
            IrType::Void,
            PhpType::Int,
            Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: None });
    }

    assert!(specialize(&mut function));
    assert_eq!(function.instructions[2].op, Op::ICheckedAddToInt);
    assert!(
        validate_function(&function).is_ok(),
        "specialized ref-cell IR invalid: {:?}",
        validate_function(&function)
    );
}

/// Several explicit integer casts may safely share one specialized producer.
#[test]
fn specializes_one_producer_with_multiple_integer_sinks() {
    let mut function = Function::new("multiple_sinks".to_string(), IrType::Void, PhpType::Void);
    let (checked, first_slot, second_slot);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        first_slot = builder.add_local(
            Some("first".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        second_slot = builder.add_local(
            Some("second".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
        let first = emit_int_cast(&mut builder, checked);
        let second = emit_int_cast(&mut builder, checked);
        builder.emit_store_local(first_slot, first);
        builder.emit_store_local(second_slot, second);
        let _ = builder.emit(
            Op::Release,
            vec![checked],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: None });
    }

    assert!(specialize(&mut function));
    assert_eq!(function.instructions[2].op, Op::ICheckedAddToInt);
    assert_eq!(function.instructions[3].op, Op::Nop);
    assert_eq!(function.instructions[4].op, Op::Nop);
    assert_eq!(function.instructions[5].operands, vec![checked]);
    assert_eq!(function.instructions[6].operands, vec![checked]);
    assert_eq!(function.instructions[7].op, Op::Nop);
    assert!(
        validate_function(&function).is_ok(),
        "multiple-sink IR invalid: {:?}",
        validate_function(&function)
    );
}

/// Direct output observes the overflow-promoted Mixed type and therefore keeps boxing.
#[test]
fn rejects_mixed_output_observer() {
    let mut function = Function::new("mixed_output".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        let checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
        let _ = builder.emit(
            Op::EchoValue,
            vec![checked],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        let _ = builder.emit(
            Op::Release,
            vec![checked],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: None });
    }

    assert!(
        !CheckedIntSink.is_applicable(&function),
        "a mixed-only observer should skip the sink pass"
    );
    assert!(!specialize(&mut function));
    assert_eq!(function.instructions[2].op, Op::ICheckedAdd);
    assert!(
        validate_function(&function).is_ok(),
        "mixed output fixture invalid: {:?}",
        validate_function(&function)
    );
}

/// A Mixed slot no reader observes as a box is narrowed to `int` along with its producer.
///
/// The per-producer phase cannot reach this: the store only counts as an integer sink once
/// the slot is `I64`, and the slot is `mixed` only because this producer writes it. Proving
/// the slot and the producer together is what removes the per-write allocation behind `$i++`.
#[test]
fn narrows_mixed_local_store_without_boxed_readers() {
    let mut function = Function::new("mixed_store".to_string(), IrType::Void, PhpType::Void);
    let slot;
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        slot = builder.add_local(
            Some("result".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        let checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
        let acquired = builder
            .emit(
                Op::Acquire,
                vec![checked],
                None,
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::Owned,
            )
            .expect("acquired result");
        builder.emit_store_local(slot, acquired);
        builder.terminate(Terminator::Return { value: None });
    }

    assert!(specialize(&mut function));
    assert_eq!(function.instructions[2].op, Op::ICheckedAddToInt);
    assert_eq!(function.instructions[3].op, Op::Nop);
    let narrowed = &function.locals[slot.as_raw() as usize];
    assert_eq!(narrowed.ir_type, IrType::I64);
    assert_eq!(narrowed.php_type, PhpType::Int);
    assert!(
        validate_function(&function).is_ok(),
        "narrowed store fixture invalid: {:?}",
        validate_function(&function)
    );
}

/// Builds numeric slot retirement with an optional read before its replacement store.
fn retiring_integer_slot(observe_retired: bool) -> Function {
    let mut function = Function::new("retiring_integer".to_string(), IrType::Void, PhpType::Void);
    let mut builder = Builder::new(&mut function);
    let entry = builder.create_named_block("entry", vec![]);
    builder.set_entry(entry);
    builder.position_at_end(entry);
    let slot = builder.add_local(
        Some("counter".to_string()), IrType::Heap(IrHeapKind::Mixed),
        PhpType::Mixed, LocalKind::PhpLocal,
    );
    let initial = builder.emit_const_i64(0);
    builder.emit_store_local(slot, initial);
    let lhs = builder.emit_load_local(slot, IrType::I64, PhpType::Int);
    let rhs = builder.emit_const_i64(1);
    let checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
    let acquired = builder.emit(
        Op::Acquire, vec![checked], None, IrType::Heap(IrHeapKind::Mixed),
        PhpType::Mixed, Ownership::Owned,
    ).expect("acquired numeric result");
    builder.emit(
        Op::ReleaseLocalSlot, vec![], Some(Immediate::LocalSlot(slot)),
        IrType::Void, PhpType::Void, Ownership::NonHeap,
    );
    if observe_retired {
        let retired = builder.emit_load_local(slot, IrType::I64, PhpType::Int);
        builder.emit(
            Op::EchoValue, vec![retired], None, IrType::Void, PhpType::Void, Ownership::NonHeap,
        );
    }
    builder.emit_store_local(slot, acquired);
    builder.emit(
        Op::Release, vec![checked], None, IrType::Void, PhpType::Void, Ownership::NonHeap,
    );
    builder.terminate(Terminator::Return { value: None });
    function
}

/// Numeric retirement immediately before overwrite does not prevent allocation-free counters.
#[test]
fn narrows_integer_slot_with_atomic_retirement_before_overwrite() {
    let mut function = retiring_integer_slot(false);
    assert!(validate_function(&function).is_ok());
    assert!(specialize(&mut function));
    assert_eq!(function.locals[0].php_type, PhpType::Int);
    assert!(function.instructions.iter().any(|inst| inst.op == Op::ICheckedAddToInt));
    assert!(!function.instructions.iter().any(|inst| inst.op == Op::ReleaseLocalSlot));
    assert!(validate_function(&function).is_ok());
}

/// Reading a retired slot before overwriting it forbids removing the observable clear.
#[test]
fn rejects_integer_slot_with_observable_retirement() {
    let mut function = retiring_integer_slot(true);
    assert!(validate_function(&function).is_ok());
    assert!(!specialize(&mut function));
    assert_eq!(function.locals[0].php_type, PhpType::Mixed);
    assert!(function.instructions.iter().any(|inst| inst.op == Op::ReleaseLocalSlot));
    assert!(validate_function(&function).is_ok());
}

/// Builds an integer slot whose binding ENDS with a retirement, optionally read again later.
///
/// This is the shape a straight-line re-bind or `unset` kill leaves on the old slot: its
/// occupant is retired and the name moves to a fresh slot. `read_after_end` adds a read of the
/// retired slot in a successor block, which no real re-bind emits.
fn ending_integer_slot(read_after_end: bool) -> Function {
    let mut function = Function::new("ending_integer".to_string(), IrType::Void, PhpType::Void);
    let mut builder = Builder::new(&mut function);
    let entry = builder.create_named_block("entry", vec![]);
    let after = builder.create_named_block("after", vec![]);
    builder.set_entry(entry);
    builder.position_at_end(entry);
    let slot = builder.add_local(
        Some("counter".to_string()), IrType::Heap(IrHeapKind::Mixed),
        PhpType::Mixed, LocalKind::PhpLocal,
    );
    let initial = builder.emit_const_i64(0);
    builder.emit_store_local(slot, initial);
    let lhs = builder.emit_load_local(slot, IrType::I64, PhpType::Int);
    let rhs = builder.emit_const_i64(1);
    let checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
    let acquired = builder.emit(
        Op::Acquire, vec![checked], None, IrType::Heap(IrHeapKind::Mixed),
        PhpType::Mixed, Ownership::Owned,
    ).expect("acquired numeric result");
    builder.emit_store_local(slot, acquired);
    builder.emit(
        Op::Release, vec![checked], None, IrType::Void, PhpType::Void, Ownership::NonHeap,
    );
    builder.emit(
        Op::ReleaseLocalSlot, vec![], Some(Immediate::LocalSlot(slot)),
        IrType::Void, PhpType::Void, Ownership::NonHeap,
    );
    builder.terminate(Terminator::Br { target: after, args: vec![] });
    builder.position_at_end(after);
    if read_after_end {
        let retired = builder.emit_load_local(slot, IrType::I64, PhpType::Int);
        builder.emit(
            Op::EchoValue, vec![retired], None, IrType::Void, PhpType::Void, Ownership::NonHeap,
        );
    }
    builder.terminate(Terminator::Return { value: None });
    function
}

/// A retirement that ends the binding, with no later access on any path, narrows with the slot.
///
/// A reused loop counter's first binding ends this way, and keeping it boxed would keep the
/// whole first loop on boxed arithmetic.
#[test]
fn narrows_integer_slot_whose_binding_ends_with_a_retirement() {
    let mut function = ending_integer_slot(false);
    assert!(validate_function(&function).is_ok());
    assert!(specialize(&mut function));
    assert_eq!(function.locals[0].php_type, PhpType::Int);
    assert!(function.instructions.iter().any(|inst| inst.op == Op::ICheckedAddToInt));
    assert!(!function.instructions.iter().any(|inst| inst.op == Op::ReleaseLocalSlot));
    assert!(validate_function(&function).is_ok());
}

/// A read the ending retirement can still reach keeps the observable clear and the boxed slot.
#[test]
fn rejects_ending_retirement_with_a_reachable_read() {
    let mut function = ending_integer_slot(true);
    assert!(validate_function(&function).is_ok());
    assert!(!specialize(&mut function));
    assert_eq!(function.locals[0].php_type, PhpType::Mixed);
    assert!(function.instructions.iter().any(|inst| inst.op == Op::ReleaseLocalSlot));
    assert!(validate_function(&function).is_ok());
}

/// A Mixed slot whose boxed value still escapes keeps its boxed frame storage.
///
/// This is the boundary the narrowing must not cross: a reader that observes the cell itself
/// — rather than an already-`int` load — can still see PHP's overflow-to-float promotion.
#[test]
fn rejects_mixed_local_store_observed_by_a_boxed_reader() {
    let mut function =
        Function::new("mixed_escape".to_string(), IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
    let slot;
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        slot = builder.add_local(
            Some("result".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        let checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
        let acquired = builder
            .emit(
                Op::Acquire,
                vec![checked],
                None,
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::Owned,
            )
            .expect("acquired result");
        builder.emit_store_local(slot, acquired);
        let loaded =
            builder.emit_load_local(slot, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
        builder.terminate(Terminator::Return {
            value: Some(loaded),
        });
    }

    assert!(!specialize(&mut function));
    assert_eq!(function.instructions[2].op, Op::ICheckedAdd);
    assert_eq!(function.instructions[3].op, Op::Acquire);
    let untouched = &function.locals[slot.as_raw() as usize];
    assert_eq!(untouched.ir_type, IrType::Heap(IrHeapKind::Mixed));
    assert!(
        validate_function(&function).is_ok(),
        "mixed escape fixture invalid: {:?}",
        validate_function(&function)
    );
}

/// Returning the dynamic result can expose overflow promotion and therefore rejects the rewrite.
#[test]
fn rejects_checked_value_used_by_terminator() {
    let mut function = Function::new(
        "mixed_return".to_string(),
        IrType::Heap(IrHeapKind::Mixed),
        PhpType::Mixed,
    );
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        let checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
        builder.terminate(Terminator::Return {
            value: Some(checked),
        });
    }

    assert!(!specialize(&mut function));
    assert_eq!(function.instructions[2].op, Op::ICheckedAdd);
    assert!(
        validate_function(&function).is_ok(),
        "mixed return fixture invalid: {:?}",
        validate_function(&function)
    );
}

/// An acquire carrying lifetime-pin metadata is never erased by sink specialization.
#[test]
fn rejects_lifetime_pinned_acquire() {
    let mut function = Function::new("pinned".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let lhs = builder.emit_const_i64(7);
        let rhs = builder.emit_const_i64(2);
        let checked = emit_checked(&mut builder, Op::ICheckedAdd, lhs, rhs);
        let _ = builder.emit(
            Op::Acquire,
            vec![checked],
            Some(Immediate::Bool(true)),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            Ownership::Owned,
        );
        let _ = emit_int_cast(&mut builder, checked);
        builder.terminate(Terminator::Return { value: None });
    }

    assert!(!specialize(&mut function));
    assert_eq!(function.instructions[2].op, Op::ICheckedAdd);
    assert_eq!(function.instructions[3].op, Op::Acquire);
    assert!(
        validate_function(&function).is_ok(),
        "lifetime-pin fixture invalid: {:?}",
        validate_function(&function)
    );
}
