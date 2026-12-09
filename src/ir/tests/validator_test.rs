//! Purpose:
//! Verifies structural, type, branch, and dominance checks in the EIR validator.
//!
//! Called from:
//! - `crate::ir::tests`.
//!
//! Key details:
//! - Negative cases prove validator failures are based on current function state,
//!   not on assumptions from the builder.

use crate::ir::{
    validate_function, Builder, Function, IrType, Op, Ownership, Terminator, ValidationError,
    ValueDef,
};
use crate::types::PhpType;

/// Builds a fetch-for-write function whose runtime key and result contracts can be varied.
fn array_fetch_for_write_function(key_ty: PhpType, result_ty: PhpType) -> Function {
    use crate::ir::{Immediate, LocalKind};
    let key_ty = key_ty.codegen_repr();
    let mut function = Function::new("fetch_key".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let array_ty = PhpType::Array(Box::new(PhpType::Mixed));
        let array_slot = builder.add_local(
            Some("array".to_string()), IrType::from_php(&array_ty), array_ty.clone(),
            LocalKind::PhpLocal,
        );
        let key_slot = builder.add_local(
            Some("key".to_string()), IrType::from_php(&key_ty), key_ty.clone(),
            LocalKind::PhpLocal,
        );
        let key_owner = Ownership::for_php_type(&key_ty);
        let array = builder.emit(
            Op::LoadLocal, Vec::new(), Some(Immediate::LocalSlot(array_slot)),
            IrType::from_php(&array_ty), array_ty, Ownership::Borrowed,
        ).unwrap();
        let key = builder.emit(
            Op::LoadLocal, Vec::new(), Some(Immediate::LocalSlot(key_slot)),
            IrType::from_php(&key_ty), key_ty, key_owner,
        ).unwrap();
        builder.emit(
            Op::ArrayGetForWrite, vec![array, key], None,
            IrType::from_php(&result_ty), result_ty, Ownership::Owned,
        );
        builder.terminate(Terminator::Return { value: None });
    }
    function
}

/// Mixed writable parents accept only keys understood by the storage-aware runtime reader.
#[test]
fn array_fetch_for_write_validates_mixed_key_shapes() {
    for key in [PhpType::Int, PhpType::Str, PhpType::Mixed,
        PhpType::Union(vec![PhpType::Int, PhpType::Str])] {
        assert_eq!(validate_function(&array_fetch_for_write_function(key, PhpType::Mixed)), Ok(()));
    }
    for key in [PhpType::Float, PhpType::Array(Box::new(PhpType::Int)),
        PhpType::Object("stdClass".to_string())] {
        assert!(matches!(validate_function(&array_fetch_for_write_function(key, PhpType::Mixed)),
            Err(ValidationError::OperandTypeMismatch { .. })));
    }
}

/// Typed COW fetches retain the original integer-only ABI rather than accepting tagged keys.
#[test]
fn array_fetch_for_write_keeps_typed_keys_integer_only() {
    let result = PhpType::Array(Box::new(PhpType::Int));
    assert_eq!(validate_function(&array_fetch_for_write_function(PhpType::Int, result.clone())), Ok(()));
    for key in [PhpType::Str, PhpType::Mixed] {
        assert!(matches!(validate_function(&array_fetch_for_write_function(key, result.clone())),
            Err(ValidationError::OperandTypeMismatch { .. })));
    }
}

/// Builds a module whose single instruction carries the given source-marker immediate.
fn source_marker_module(immediate: crate::ir::Immediate) -> crate::ir::Module {
    use crate::ir::{Module, Op, Ownership, SourceCatalog};
    let catalog = SourceCatalog::from_units([crate::resolver::SourceUnit {
        canonical_path: "/fixture.php".into(), mode: crate::source::SourceMode::Php,
        source: "<?php".into(),
    }]).unwrap();
    let mut module = Module::with_source_catalog(crate::codegen::platform::Target::detect_host(), catalog);
    let mut function = Function::new("marker".into(), IrType::Void, PhpType::Void);
    let mut builder = Builder::new(&mut function);
    let entry = builder.create_named_block("entry", vec![]);
    builder.set_entry(entry);
    builder.position_at_end(entry);
    builder.emit(Op::IncludeOnceMark, vec![], Some(immediate), IrType::Void, PhpType::Void, Ownership::NonHeap);
    builder.terminate(Terminator::Return { value: None });
    module.add_function(function);
    module
}

#[test]
fn source_marker_validation_rejects_unknown_ids_and_unresolved_paths() {
    use crate::ir::{validate_module, Immediate, SourceId};
    assert!(validate_module(&source_marker_module(Immediate::Source(SourceId::from_raw(0)))).is_ok());
    assert_eq!(validate_module(&source_marker_module(Immediate::Source(SourceId::from_raw(1)))),
        Err(ValidationError::UnknownSource(SourceId::from_raw(1))));
    let path = std::path::PathBuf::from("/missing.php");
    assert_eq!(validate_module(&source_marker_module(Immediate::UnresolvedSource(Box::new(path.clone())))),
        Err(ValidationError::UnresolvedSource(path)));
    // A once flag named by a data string is valid (class initialization, constant evaluation);
    // any other immediate is not.
    assert!(matches!(validate_module(&source_marker_module(Immediate::I64(0))),
        Err(ValidationError::MissingImmediate { expected: "source id or data id", .. })));
}

/// An empty function has no valid entry block and fails validation.
#[test]
fn empty_function_fails_validation() {
    let function = Function::new("empty".to_string(), IrType::Void, PhpType::Void);
    assert_eq!(validate_function(&function), Err(ValidationError::NoBlocks));
}

/// A one-block return function passes validation.
#[test]
fn well_formed_function_passes() {
    let mut function = Function::new("ok".to_string(), IrType::I64, PhpType::Int);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(7);
        builder.terminate(Terminator::Return { value: Some(value) });
    }
    assert!(validate_function(&function).is_ok());
}

/// A returned value must match the function's EIR return type.
#[test]
fn return_type_mismatch_fails() {
    let mut function = Function::new("bad".to_string(), IrType::F64, PhpType::Float);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(1);
        builder.terminate(Terminator::Return { value: Some(value) });
    }
    assert!(matches!(
        validate_function(&function),
        Err(ValidationError::ReturnTypeMismatch { .. })
    ));
}

/// A nominally matching integer is still not a captured reference-cell pointer.
#[test]
fn reference_return_rejects_a_payload_shaped_scalar() {
    let mut function = Function::new("bad_reference".to_string(), IrType::I64, PhpType::Int);
    function.flags.by_ref_return = true;
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(7);
        builder.terminate(Terminator::Return { value: Some(value) });
    }
    assert!(matches!(
        validate_function(&function),
        Err(ValidationError::ReturnTypeMismatch { .. })
    ));
}

/// Acquiring a returned cell must publish its pointer snapshot, not only a cleanup side effect.
#[test]
fn reference_acquisition_requires_a_pointer_result() {
    use crate::ir::{Immediate, LocalKind, Op, Ownership};
    let mut function = Function::new("missing_snapshot".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let slot = builder.add_local(
            Some("lease".to_string()), IrType::I64, PhpType::Pointer(None), LocalKind::ReturnRefCell,
        );
        let value = builder.emit_const_i64(0);
        builder.emit(
            Op::AcquireRefCell, vec![value], Some(Immediate::LocalSlot(slot)),
            IrType::Void, PhpType::Void, Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: None });
    }
    assert!(matches!(
        validate_function(&function),
        Err(ValidationError::InstructionResultMissing(_))
    ));
}

/// Branch argument types must match destination block parameter types.
#[test]
fn branch_argument_type_mismatch_fails() {
    let mut function = Function::new("branch_bad".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        let target = builder.create_named_block("target", vec![(IrType::F64, PhpType::Float)]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(1);
        builder.terminate(Terminator::Br {
            target,
            args: vec![value],
        });
        builder.position_at_end(target);
        builder.terminate(Terminator::Return { value: None });
    }
    assert!(matches!(
        validate_function(&function),
        Err(ValidationError::BranchArgTypeMismatch { .. })
    ));
}

/// A value defined in a non-dominating block cannot be returned elsewhere.
#[test]
fn use_not_dominated_fails() {
    let mut function = Function::new("dom_bad".to_string(), IrType::I64, PhpType::Int);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        let other = builder.create_named_block("other", vec![]);
        let exit = builder.create_named_block("exit", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        builder.terminate(Terminator::Br {
            target: exit,
            args: vec![],
        });
        builder.position_at_end(other);
        let hidden = builder.emit_const_i64(9);
        builder.terminate(Terminator::Unreachable);
        builder.position_at_end(exit);
        builder.terminate(Terminator::Return {
            value: Some(hidden),
        });
    }
    assert!(matches!(
        validate_function(&function),
        Err(ValidationError::UseNotDominated { .. })
    ));
}

/// An operand in an unreachable continuation block has no executable dominance requirement.
#[test]
fn entry_value_in_unreachable_block_is_valid() {
    let mut function = Function::new("dead_use".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        let dead = builder.create_named_block("dead", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(1);
        builder.terminate(Terminator::Return { value: None });
        builder.position_at_end(dead);
        let _ = builder.emit_with_effects(
            Op::EchoValue,
            vec![value],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            Op::EchoValue.default_effects(),
            None,
        );
        builder.terminate(Terminator::Unreachable);
    }
    assert_eq!(validate_function(&function), Ok(()));
}

/// Cross-block uses in dead continuations have no executable dominance requirement.
#[test]
fn connected_unreachable_value_use_is_valid() {
    let mut function = Function::new("dead_continuation".to_string(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        let producer = builder.create_named_block("producer", vec![]);
        let consumer = builder.create_named_block("consumer", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        builder.terminate(Terminator::Return { value: None });
        builder.position_at_end(producer);
        let value = builder.emit_const_i64(1);
        builder.terminate(Terminator::Br { target: consumer, args: vec![] });
        builder.position_at_end(consumer);
        let _ = builder.emit_with_effects(
            Op::EchoValue,
            vec![value],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            Op::EchoValue.default_effects(),
            None,
        );
        builder.terminate(Terminator::Unreachable);
    }
    assert_eq!(validate_function(&function), Ok(()));
}

/// Dead code still cannot use a same-block value before its definition.
#[test]
fn unreachable_same_block_use_before_definition_is_invalid() {
    let mut function = Function::new("dead_order".to_string(), IrType::Void, PhpType::Void);
    let dead;
    let value;
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        dead = builder.create_named_block("dead", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        builder.terminate(Terminator::Return { value: None });
        builder.position_at_end(dead);
        value = builder.emit_const_i64(1);
        let _ = builder.emit_with_effects(
            Op::EchoValue,
            vec![value],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            Op::EchoValue.default_effects(),
            None,
        );
        builder.terminate(Terminator::Unreachable);
    }
    function.blocks[dead.as_raw() as usize].instructions.swap(0, 1);
    let ValueDef::Instruction { index, .. } = &mut function
        .value_mut(value)
        .expect("constant value")
        .def
    else {
        panic!("constant must remain instruction-defined");
    };
    *index = 1;
    assert!(matches!(
        validate_function(&function),
        Err(ValidationError::UseNotDominated { .. })
    ));
}


/// Dominator membership beyond the first word must still reject a bypassed definition.
#[test]
fn dominance_membership_across_bitset_words() {
    for bypass in [false, true] {
        let mut function = Function::new("wide_dominance".into(), IrType::I64, PhpType::Int);
        {
            let mut builder = Builder::new(&mut function);
            let blocks: Vec<_> = (0..72).map(|index| {
                builder.create_named_block(&format!("block_{index}"), Vec::new())
            }).collect();
            builder.set_entry(blocks[0]);
            for index in 0..69 {
                builder.position_at_end(blocks[index]);
                builder.terminate(Terminator::Br { target: blocks[index + 1], args: Vec::new() });
            }
            builder.position_at_end(blocks[69]);
            let condition = builder.emit_const_bool(true);
            builder.terminate(Terminator::CondBr { cond: condition,
                then_target: blocks[70], then_args: Vec::new(),
                else_target: blocks[if bypass { 71 } else { 70 }], else_args: Vec::new(),
            });
            builder.position_at_end(blocks[70]);
            let value = builder.emit_const_i64(7);
            builder.terminate(Terminator::Br { target: blocks[71], args: Vec::new() });
            builder.position_at_end(blocks[71]);
            builder.terminate(Terminator::Return { value: Some(value) });
        }
        let result = validate_function(&function);
        if bypass {
            assert!(matches!(result, Err(ValidationError::UseNotDominated { .. })), "{result:?}");
        } else {
            result.unwrap();
        }
    }
}

/// `class_exists('X', $autoload)` carries the autoload flag as its optional operand: both the
/// bare probe and the one with the flag validate (the lowering emits the flagged form, and a
/// validator that demanded zero operands refused it as an EIR lowering error).
#[test]
fn eval_class_exists_accepts_the_optional_autoload_operand() {
    use crate::ir::{DataId, Immediate};
    for with_flag in [false, true] {
        let mut function = Function::new("probe".to_string(), IrType::Void, PhpType::Void);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", vec![]);
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let operands = if with_flag { vec![builder.emit_const_bool(false)] } else { Vec::new() };
            builder.emit(
                Op::EvalClassExists, operands, Some(Immediate::Data(DataId::from_raw(0))),
                IrType::from_php(&PhpType::Bool), PhpType::Bool, Ownership::for_php_type(&PhpType::Bool),
            );
            builder.terminate(Terminator::Return { value: None });
        }
        assert_eq!(validate_function(&function), Ok(()), "with_flag={with_flag}");
    }
}
