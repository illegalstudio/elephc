//! Purpose:
//! Tests the transfer of owned object temporaries into their destination local.
//!
//! Called from:
//! - The library test harness through `ir_passes::tests`.
//!
//! Key details:
//! - Extra uses, lifetime pins, uncertain ownership and intervening work fail closed.
//! - The lowered-program case goes through the driver so unregistering the pass fails it.

use std::path::Path;

use crate::codegen::platform::Target;
use crate::ir::{
    validate_function, Builder, DataPool, Function, Immediate, IrHeapKind, IrType, LocalKind, Op,
    Ownership, Terminator, ValueDef, ValueId,
};
use crate::ir_passes::driver::{optimize_module, IrPass};
use crate::ir_passes::owned_temporary_transfer::OwnedTemporaryTransfer;
use crate::types::PhpType;

/// The shapes that differ from the transferable one in a single respect.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Publish,
    RetireThenPublish,
    ExtraUse,
    Pin,
    Borrowed,
    WorkInBetween,
    ReleaseBeforeStore,
}

/// Builds `acquire source; store; release source` with the variation `shape` selects.
fn fixture(shape: Shape) -> Function {
    let ty = PhpType::Object("Item".to_string());
    let heap = IrType::Heap(IrHeapKind::Object);
    let mut function = Function::new("transfer".to_string(), IrType::Void, PhpType::Void);
    let mut builder = Builder::new(&mut function);
    let entry = builder.create_named_block("entry", vec![]);
    builder.set_entry(entry);
    builder.position_at_end(entry);
    let slot = builder.add_local(Some("o".to_string()), heap, ty.clone(), LocalKind::PhpLocal);
    let ownership = if shape == Shape::Borrowed { Ownership::MaybeOwned } else { Ownership::Owned };
    let object = |builder: &mut Builder<'_>, op, operands, immediate, ownership| -> ValueId {
        builder.emit(op, operands, immediate, heap, ty.clone(), ownership).expect("object result")
    };
    let void = |builder: &mut Builder<'_>, op, operands, immediate| {
        builder.emit(op, operands, immediate, IrType::Void, PhpType::Void, Ownership::NonHeap);
    };
    let source = object(&mut builder, Op::ObjectNew, vec![], None, ownership);
    let pin = (shape == Shape::Pin).then_some(Immediate::Bool(true));
    let copy = object(&mut builder, Op::Acquire, vec![source], pin, Ownership::Owned);
    if shape == Shape::ExtraUse {
        let other = object(&mut builder, Op::Borrow, vec![source], None, Ownership::MaybeOwned);
        void(&mut builder, Op::EchoValue, vec![other], None);
    }
    if shape == Shape::WorkInBetween {
        let number = builder.emit_const_i64(1);
        void(&mut builder, Op::EchoValue, vec![number], None);
    }
    if shape == Shape::ReleaseBeforeStore {
        void(&mut builder, Op::Release, vec![source], None);
    }
    if shape == Shape::RetireThenPublish {
        void(&mut builder, Op::ReleaseLocalSlot, vec![], Some(Immediate::LocalSlot(slot)));
    }
    void(&mut builder, Op::StoreLocal, vec![copy], Some(Immediate::LocalSlot(slot)));
    if shape != Shape::ReleaseBeforeStore {
        void(&mut builder, Op::Release, vec![source], None);
    }
    builder.terminate(Terminator::Return { value: None });
    function
}

/// Only an owned temporary with nothing but its publication before its release is moved.
#[test]
fn owned_temporary_transfer_moves_only_the_publish_shape() {
    for shape in [
        Shape::Publish,
        Shape::RetireThenPublish,
        Shape::ExtraUse,
        Shape::Pin,
        Shape::Borrowed,
        Shape::WorkInBetween,
        Shape::ReleaseBeforeStore,
    ] {
        let mut function = fixture(shape);
        let changed = OwnedTemporaryTransfer.run(&mut function, &mut DataPool::default());
        let expected = matches!(shape, Shape::Publish | Shape::RetireThenPublish);
        assert_eq!(changed, expected, "{shape:?}");
        let retained = function.instructions.iter().any(|inst| inst.op == Op::Acquire);
        assert_eq!(retained, !expected, "{shape:?}");
        validate_function(&function).unwrap();
    }
}

/// An element read into a local keeps the reference the read produced, on every target.
#[test]
fn owned_temporary_transfer_runs_for_element_reads_on_all_targets() {
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = crate::ir_lower::tests::lower_source_at_for_target(r#"<?php
class Item { public int $hits = 1; }
function pick(int $rounds): int {
    $all = [new Item(), new Item()];
    $sum = 0;
    for ($i = 0; $i < $rounds; $i++) { $current = $all[$i % 2]; $sum += $current->hits; }
    return $sum;
}
echo pick($argc);
"#, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap());
        optimize_module(&mut module);
        let function = module.functions.iter().find(|function| function.name == "pick").unwrap();
        let retained_elements = function.instructions.iter().filter(|inst| {
            inst.op == Op::Acquire && inst.operands.first().is_some_and(|&source| {
                matches!(function.value(source).map(|value| value.def),
                    Some(ValueDef::Instruction { inst, .. })
                        if function.instruction(inst).is_some_and(|read| read.op == Op::ArrayGet))
            })
        }).count();
        assert_eq!(retained_elements, 0, "{target}: the element read's owner must move");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}
