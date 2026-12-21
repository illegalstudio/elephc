//! Purpose:
//! Checks which operands of a Mixed `+`, `-` or `*` are lent to the operator entry on the stack.
//!
//! Called from:
//! - Focused arithmetic lowering unit tests.
//!
//! Key details:
//! - Ints, bools and null share I64 storage but must keep their own runtime tags, since the
//!   operator entry names an operand by its tag in a `TypeError`.
//! - A pointer-like word has no operand tag and keeps the boxed path.
//! - The `/`, `%` and `**` guard publishes such a box as an unwind owner (IR-built fixture).

use super::{operand_cell, OperandCell};
use crate::types::PhpType;

/// Each raw payload is lent under the tag its heap box would carry; a Mixed value is passed on.
#[test]
fn lent_operands_keep_their_runtime_tags() {
    for (ty, tag) in [
        (PhpType::Int, 0),
        (PhpType::Bool, 3),
        (PhpType::False, 3),
        (PhpType::Array(Box::new(PhpType::Int)), 4),
        (PhpType::Object("Point".to_string()), 6),
        (PhpType::Callable, 10),
    ] {
        assert!(
            matches!(operand_cell(&ty), Some(OperandCell::Word(found)) if found == tag),
            "{ty:?} is lent under tag {tag}"
        );
    }
    assert!(matches!(operand_cell(&PhpType::Float), Some(OperandCell::Float)));
    assert!(matches!(operand_cell(&PhpType::Str), Some(OperandCell::Str)));
    assert!(matches!(operand_cell(&PhpType::TaggedScalar), Some(OperandCell::Tagged)));
    assert!(matches!(operand_cell(&PhpType::Void), Some(OperandCell::Null)));
    assert!(matches!(operand_cell(&PhpType::Mixed), Some(OperandCell::Boxed)));
    assert!(operand_cell(&PhpType::Pointer(None)).is_none());
}

/// Emits a `MixedOperatorGuard` of `/` between an `iterable` local, which has no lendable
/// shape, and a boxed Mixed local, and returns the target assembly.
fn guard_fallback_asm(target: crate::codegen::platform::Target) -> String {
    use crate::ir::{
        Builder, Function, Immediate, IrHeapKind, IrType, LocalKind, Module, Op, OperandGuardOp,
        Ownership, Terminator,
    };
    let mut module = Module::new(target);
    let mut function = Function::new("main".into(), IrType::Void, PhpType::Void);
    function.flags.is_main = true;
    {
        let mut b = Builder::new(&mut function);
        let entry = b.create_named_block("entry", vec![]);
        b.set_entry(entry);
        b.position_at_end(entry);
        let iterable = IrType::Heap(IrHeapKind::Iterable);
        let mixed = IrType::Heap(IrHeapKind::Mixed);
        let left_slot = b.add_local(None, iterable, PhpType::Iterable, LocalKind::PhpLocal);
        let right_slot = b.add_local(None, mixed, PhpType::Mixed, LocalKind::PhpLocal);
        let left = b.emit_load_local(left_slot, iterable, PhpType::Iterable);
        let right = b.emit_load_local(right_slot, mixed, PhpType::Mixed);
        b.emit(
            Op::MixedOperatorGuard,
            vec![left, right],
            Some(Immediate::I64(OperandGuardOp::Div.immediate())),
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        b.terminate(Terminator::Return { value: None });
    }
    module.add_function(function);
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap()
}

/// A box the guard allocates for an operand it cannot lend is published as a call-operand
/// owner before the guard entry runs and retired after it returns, so a `TypeError` that
/// unwinds past the guard releases the box and the value it retains.
#[test]
fn guard_publishes_a_fallback_box_as_an_unwind_owner() {
    for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
        let target = crate::codegen::platform::Target::parse(name).unwrap();
        let asm = guard_fallback_asm(target);
        let call = asm
            .find("__rt_mixed_operator_guard_div")
            .unwrap_or_else(|| panic!("{name}: the guard entry is called:\n{asm}"));
        let linked = asm[..call].rfind("__rt_cleanup_call_operand_owner");
        assert!(linked.is_some(), "{name}: the fallback box is published before the guard:\n{asm}");
        let after = &asm[call..];
        let unlinked = after.find("detach temporary call operand owner");
        let released = after.find("__rt_decref_mixed");
        assert!(
            matches!((unlinked, released), (Some(u), Some(r)) if u < r),
            "{name}: the owner is retired before the passing guard releases its box:\n{after}"
        );
    }
}
