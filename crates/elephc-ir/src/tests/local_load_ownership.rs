//! Purpose:
//! Verifies provisional local-load releases against final storage and ownership.
//!
//! Called from:
//! - The EIR builder unit suite.
//!
//! Key details:
//! - Both ordinary and static locals borrow same-storage Callable and Mixed views.
//! - Explicit owners and compiler temporary slots are outside the borrowing proof.

use crate::{Builder, Function, Immediate, IrType, LocalKind, Op, Ownership, Terminator};
use elephc_core::value_model::PhpType;

/// Reference value snapshots own their detached box and retain cleanup after builder finalization.
#[test]
fn reference_value_copies_require_owned_mixed_results() {
    for ownership in [Ownership::Owned, Ownership::Borrowed, Ownership::MaybeOwned] {
        let mut function = Function::new("reference_value_copy".into(), IrType::Void, PhpType::Void);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.position_at_end(entry);
            let slot = builder.add_local(Some("value".into()), IrType::I64,
                PhpType::Int, LocalKind::PhpLocal);
            let value = builder.emit(Op::LoadRefCellValue, Vec::new(),
                Some(Immediate::LocalSlot(slot)), IrType::from_php(&PhpType::Mixed),
                PhpType::Mixed, ownership).unwrap();
            builder.emit(Op::Release, vec![value], None, IrType::Void,
                PhpType::Void, Ownership::NonHeap);
            builder.prune_borrowed_local_load_release_ops();
            builder.terminate(Terminator::Return { value: None });
        }
        assert!(function.instructions.iter().any(|inst| inst.op == Op::Release),
            "a detached reference snapshot always needs its own cleanup");
        assert_eq!(crate::validate_function(&function).is_ok(), ownership == Ownership::Owned);
    }
}

/// Builds one local-load release and verifies its state after finalization.
fn assert_release_survives(
    storage: PhpType,
    result: PhpType,
    kind: LocalKind,
    ownership: Ownership,
    survives: bool,
) {
    let diagnostic = format!("{kind:?}: {storage:?} -> {result:?}, {ownership:?}");
    let mut function = Function::new("local_release".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let slot = builder.add_local(
            Some("value".to_string()), IrType::from_php(&storage), storage, kind,
        );
        let op = if kind == LocalKind::StaticLocal { Op::LoadStaticLocal } else { Op::LoadLocal };
        let load = builder.emit(
            op, Vec::new(), Some(Immediate::LocalSlot(slot)),
            IrType::from_php(&result), result, ownership,
        ).expect("a local load returns a value");
        builder.emit(
            Op::Release, vec![load], None, IrType::Void, PhpType::Void, Ownership::NonHeap,
        );
        builder.prune_borrowed_local_load_release_ops();
        builder.terminate(Terminator::Return { value: None });
    }
    let release = &function.instructions[1];
    assert_eq!(release.op, if survives { Op::Release } else { Op::Nop }, "{diagnostic}");
    if !survives {
        assert!(release.operands.is_empty(), "{diagnostic}");
        assert_eq!(release.immediate, None, "{diagnostic}");
        assert_eq!(release.effects, Op::Nop.default_effects(), "{diagnostic}");
    }
}

/// Callable/Mixed borrowed views prune while boxing and unboxing conversions keep cleanup.
#[test]
fn local_load_release_pruning_follows_the_storage_to_result_matrix() {
    let array = PhpType::Array(Box::new(PhpType::Int));
    let rows = [
        (PhpType::Callable, PhpType::Callable, false),
        (PhpType::Mixed, PhpType::Callable, true),
        (PhpType::Mixed, PhpType::Mixed, false),
        (array.clone(), PhpType::Mixed, true),
        (PhpType::Int, PhpType::Mixed, true),
        (PhpType::Str, PhpType::Mixed, true),
        (PhpType::Mixed, array.clone(), true),
        (PhpType::Mixed, PhpType::Str, true),
        (PhpType::Str, PhpType::Str, false),
        (array.clone(), array, false),
        (PhpType::php_array(), PhpType::Mixed, false),
    ];
    for kind in [LocalKind::PhpLocal, LocalKind::StaticLocal] {
        for (storage, result, survives) in &rows {
            assert_release_survives(
                storage.clone(), result.clone(), kind, Ownership::MaybeOwned, *survives,
            );
        }
    }
}

/// Refining an interface object pointer borrows its slot while explicit owners keep cleanup.
#[test]
fn guarded_interface_receiver_load_views_preserve_release_ownership() {
    for kind in [LocalKind::PhpLocal, LocalKind::StaticLocal] {
        for (ownership, survives) in [(Ownership::MaybeOwned, false), (Ownership::Owned, true)] {
            assert_release_survives(
                PhpType::Object("Endpoint".into()), PhpType::Object("Reference".into()),
                kind, ownership, survives,
            );
        }
    }
}

/// An explicit owning value cannot be made borrowed merely from its storage shape.
#[test]
fn owned_local_load_releases_are_not_pruned() {
    for kind in [LocalKind::PhpLocal, LocalKind::StaticLocal] {
        for ty in [PhpType::Callable, PhpType::Mixed] {
            assert_release_survives(ty.clone(), ty, kind, Ownership::Owned, true);
        }
    }
}

/// Compiler temporary owners are outside the ordinary PHP-local borrowing proof.
#[test]
fn compiler_temp_load_releases_are_not_pruned() {
    for kind in [LocalKind::OwnedTemp, LocalKind::HiddenTemp] {
        for ty in [PhpType::Callable, PhpType::Mixed] {
            assert_release_survives(ty.clone(), ty, kind, Ownership::MaybeOwned, true);
        }
    }
}

/// Alias-dependent releases borrow ordinary string loads but retain detached Mixed unboxes.
#[test]
fn conditional_string_release_pruning_respects_final_local_storage() {
    for op in [Op::LoadLocal, Op::LoadStaticLocal, Op::LoadRefCell] {
        for storage in [PhpType::Str, PhpType::Mixed] {
            let survives = storage == PhpType::Mixed;
            let mut function = Function::new("conditional_release".into(), IrType::Void, PhpType::Void);
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let kind = if op == Op::LoadStaticLocal { LocalKind::StaticLocal } else { LocalKind::PhpLocal };
            let slot = builder.add_local(Some("text".into()), IrType::from_php(&storage), storage, kind);
            let text = builder.emit(op, vec![], Some(Immediate::LocalSlot(slot)),
                IrType::Str, PhpType::Str, Ownership::MaybeOwned).unwrap();
            builder.emit(Op::ReleaseUnlessAliases, vec![text, text], None,
                IrType::Void, PhpType::Void, Ownership::NonHeap);
            builder.prune_borrowed_local_load_release_ops();
            builder.terminate(Terminator::Return { value: None });
            assert_eq!(function.instructions[1].op,
                if survives { Op::ReleaseUnlessAliases } else { Op::Nop }, "{op:?}");
        }
    }
}
