//! Purpose:
//! Unit tests for callable-frame parameter setup and ownership retention.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Fixtures inspect both supported ABIs so runtime calls never precede later argument saves.
//! - Eval fixtures cover implicit process-superglobal ownership across all supported targets.

use super::*;
use crate::codegen::generate_user_asm_from_ir;
use crate::codegen::platform::{Arch, Platform, Target};
use crate::ir::{Builder, FunctionParam, IrType, LocalKind, Module, Ownership, Terminator};
use crate::types::FunctionSig;

/// Executable shutdown shares its callback even with PHP callbacks; host libraries remain separate.
#[test]
fn executable_main_shutdown_shares_owner_retirement_on_every_target() {
    use crate::codegen::{data_section::DataSection, emit::Emitter,
        shared_helper::helper_function, shared_state::SharedCodegenState};
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        for callbacks in [false, true] {
            for mode in 0..8 {
                let mut module = Module::new(target);
                module.required_runtime_features.eval_bridge = callbacks;
                let function = helper_function("shutdown_policy", PhpType::Void);
                let layout = layout_for_function(&function, target, false, false, false);
                let mut emitter = Emitter::new(target);
                emitter.cdylib_boundary = mode & 1 != 0;
                emitter.phpext_output = mode & 2 != 0;
                let callback = format!("{}__cdylib_exception_cleanup", emitter.entry_symbol());
                let mut data = DataSection::new();
                let mut shared = SharedCodegenState::default();
                let mut ctx = FunctionContext::new(&module, &function, &mut emitter, &mut data,
                    &mut shared, layout, true, false, false, None);
                ctx.exception_cleanup_activation = true;
                ctx.web = mode & 4 != 0;
                emit_main_terminal_cleanup_body(&mut ctx);
                drop(ctx);
                let asm = emitter.output();
                assert_eq!(asm.contains(&callback), mode == 0, "{name}, mode {mode}");
                assert_eq!(asm.contains("__rt_ob_flush_all"), mode != 0, "{name}, mode {mode}");
            }
        }
    }
}

/// Pending reference-return guards occupy distinct full activation records outside owner slots.
#[test]
fn return_lease_guards_have_distinct_fixed_storage_on_every_target() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut function = Function::new("return_guard_frame".into(), IrType::Void, PhpType::Void);
        let first = function.add_local(Some("first".into()), IrType::I64,
            PhpType::Pointer(None), LocalKind::ReturnRefCell);
        let second = function.add_local(Some("second".into()), IrType::I64,
            PhpType::Pointer(None), LocalKind::ReturnRefCell);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            for slot in [first, second] {
                builder.emit(Op::PushCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(slot)),
                    IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            builder.terminate(Terminator::Return { value: None });
        }
        for regalloc in [false, true] {
            let layout = layout_for_function(&function, target, regalloc, true, true);
            let left = layout.return_owner_guard_offsets[&first];
            let right = layout.return_owner_guard_offsets[&second];
            assert_eq!(right - left, abi::CALL_OPERAND_OWNER_RECORD_BYTES, "{name}");
            assert!(left >= layout.local_offsets[&second] + abi::CALL_OPERAND_OWNER_RECORD_BYTES, "{name}");
            assert!(layout.frame_size >= right, "{name}");
        }
    }
}

/// Plain programs skip the clock read, while timing metrics and eval keep it enabled.
#[test]
fn gc_request_timing_initialization_is_pay_for_use() {
    let target = Target::new(Platform::Linux, Arch::X86_64);
    let mut module = Module::new(target);
    assert!(!module_uses_gc_timing(&module));

    let mut function = Function::new("gc_timing".into(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        builder.emit(
            Op::GcControl,
            Vec::new(),
            Some(Immediate::I64(GcControlOp::ApplicationTime.as_i64())),
            IrType::F64,
            PhpType::Float,
            crate::ir::Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: None });
    }
    module.add_function(function);
    assert!(module_uses_gc_timing(&module));

    module.functions.clear();
    module.required_runtime_features.eval_bridge = true;
    assert!(module_uses_gc_timing(&module));
}

/// Process-exit inventory cleanup is emitted only when a program can own an OS resource: a
/// direct opener, eval, or the descriptor invoker that can reach `dir()` by a run-time name.
#[test]
fn resource_inventory_cleanup_is_pay_for_use() {
    let target = Target::new(Platform::Linux, Arch::X86_64);
    let mut module = Module::new(target);
    assert!(!module_uses_resource_inventory_cleanup(&module));

    let mut function = Function::new("opens_stream".into(), IrType::Void, PhpType::Void);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        builder.emit(
            Op::RuntimeCall,
            Vec::new(),
            Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                crate::ir::RuntimeFnId::Fopen,
            ))),
            IrType::I64,
            PhpType::stream_resource(),
            crate::ir::Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: None });
    }
    module.add_function(function);
    assert!(module_uses_resource_inventory_cleanup(&module));

    module.functions.clear();
    module.required_runtime_features.eval_bridge = true;
    assert!(module_uses_resource_inventory_cleanup(&module));

    module.required_runtime_features.eval_bridge = false;
    assert!(!module_uses_resource_inventory_cleanup(&module));
    module.required_runtime_features.descriptor_invoker = true;
    assert!(module_uses_resource_inventory_cleanup(&module), "a run-time name can reach dir()");
}

/// Main publishes an unwindable activation and converges eval and native owner roots before free.
#[test]
fn main_terminal_cleanup_converges_eval_owners_on_every_target() {
    for name in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let target = Target::parse(name).unwrap();
        let mut module = Module::new(target);
        module.required_runtime_features.eval_bridge = true;
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        main.add_local(
            Some("__eval_context".to_string()),
            IrType::I64,
            PhpType::Pointer(None),
            LocalKind::EvalContext,
        );
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        let assembly = generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let activation = assembly.find(elephc_memoir::exception_state::CALL_FRAME_CHAIN.symbol()).expect("main activation");
        let callback = assembly
            .find("__cdylib_exception_cleanup:")
            .expect("main cleanup callback");
        let drain = assembly
            .find(&target.extern_symbol("__elephc_eval_context_drain_owners_v1"))
            .expect("eval owner drain");
        let rescan = assembly
            .find(&target.extern_symbol("__elephc_eval_context_has_owners_v1"))
            .expect("eval owner rescan");
        let free = assembly
            .find(&target.extern_symbol("__elephc_eval_context_free"))
            .expect("eval context free");
        assert!(activation < callback, "{name}: {assembly}");
        assert!(drain < rescan && rescan < free, "{name}: {assembly}");
        assert!(assembly[drain..rescan].contains("__rt_gc_collect_cycles_explicit"),
            "{name}: {assembly}");
    }
}

/// Descriptor-only backtrace reachability is carried by the frontend's hidden frame snapshot.
#[test]
fn hidden_argument_snapshot_enables_backtrace_activations_without_a_core_instruction() {
    let target = Target::new(Platform::Linux, Arch::X86_64);
    let mut module = Module::new(target);
    let mut function = Function::new(
        "dynamic_backtrace_frame".to_string(),
        IrType::Void,
        PhpType::Void,
    );
    function.params = vec![
        FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        },
        FunctionParam {
            name: crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
            ir_type: IrType::Heap(crate::ir::IrHeapKind::Array),
            php_type: PhpType::Array(Box::new(PhpType::Mixed)),
            by_ref: false,
            variadic: true,
        },
    ];
    // Public metadata may omit compiler-owned ABI parameters. Frame publication must use the
    // physical EIR layout, which remains authoritative for the reader callback.
    function.signature = Some(FunctionSig {
        params: vec![("value".to_string(), PhpType::Int)],
        param_type_exprs: vec![None],
        param_attributes: vec![Vec::new()],
        defaults: vec![None],
        return_type: PhpType::Void,
        declared_return: false,
        by_ref_return: false,
        ref_params: vec![false],
        declared_params: vec![true],
        variadic: None,
        deprecation: None,
        is_generator: false,
    });
    module.add_function(function);

    let backtrace_enabled = module_uses_backtrace(&module);
    assert!(backtrace_enabled);
    let layout = layout_for_function(
        &module.functions[0],
        target,
        false,
        true,
        backtrace_enabled,
    );
    assert!(layout.backtrace_activation);
    assert!(layout.exception_activation_offset.is_some());
}

/// Only reserved free-function names identify a compiler helper without its class metadata: a PHP
/// method may be called `__elephc...` and must stay in traces.
#[test]
fn compiler_helpers_are_not_recognized_by_method_name_alone() {
    let module = Module::new(Target::new(Platform::Linux, Arch::X86_64));
    for (name, helper) in [
        ("__elephc_sodium_fail", true),
        ("__ELEPHC_SODIUM_FAIL", true),
        ("__eir_boxed_operator@div", true),
        ("__eir_string_bitwise@and", true),
        ("__elephcCustom", false),
        ("__eir_custom", false),
        ("User::__elephcCustom", false),
        ("User::__elephc_custom", false),
    ] {
        let function = Function::new(name.to_string(), IrType::Void, PhpType::Void);
        assert_eq!(is_compiler_helper(&module, &function), helper, "{name}");
    }
}

/// Both dynamic constructor opcodes reserve the hand-used receiver register on every target.
#[test]
fn dynamic_constructor_frames_preserve_the_nested_receiver_register() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        for op in [Op::DynamicObjectNew, Op::DynamicObjectNewMixed] {
            let mut function = Function::new("dynamic_constructor_frame".into(), IrType::Void, PhpType::Void);
            {
                let mut builder = Builder::new(&mut function);
                let entry = builder.create_named_block("entry", Vec::new());
                builder.set_entry(entry);
                builder.position_at_end(entry);
                // Frame analysis needs only the opcode, not candidate metadata or emission.
                builder.emit(op, Vec::new(), None, IrType::Void, PhpType::Void, crate::ir::Ownership::NonHeap);
                builder.terminate(Terminator::Return { value: None });
            }
            for regalloc in [false, true] {
                let layout = layout_for_function(&function, target, regalloc, false, false);
                let register = nested_call_reg_name(target.arch);
                assert_eq!(layout.callee_saved_offsets.iter().filter(|(saved, _)| *saved == register).count(),
                    1, "{name}: {op:?}, register allocation {regalloc}");
            }
        }
    }
}

/// Concrete, interface and nullsafe method calls and callable invocations reserve the
/// hand-used receiver register on every target, whatever the receiver's static type.
///
/// The old predicate saved it only for a Mixed or union receiver, so `$this->close()` in a
/// destructor wrote x19/r12 under a prologue that saved nothing. A destructor run by the
/// exception unwinder then returned into frame cleanup with the register the cleanup
/// callback and `__rt_exception_cleanup_frames` keep their own state in overwritten.
#[test]
fn dispatching_frames_preserve_the_nested_receiver_register() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        for op in [
            Op::MethodCall,
            Op::NullsafeMethodCall,
            Op::ClosureCall,
            Op::ExprCall,
            Op::CallableDescriptorInvoke,
        ] {
            let mut function = Function::new("dispatching_frame".into(), IrType::Void, PhpType::Void);
            {
                let mut builder = Builder::new(&mut function);
                let entry = builder.create_named_block("entry", Vec::new());
                builder.set_entry(entry);
                builder.position_at_end(entry);
                // A concrete receiver: the shape the Mixed-only predicate did not recognize.
                let receiver = builder
                    .emit(
                        Op::ConstNull,
                        Vec::new(),
                        None,
                        IrType::Heap(crate::ir::IrHeapKind::Object),
                        PhpType::Object("Thing".into()),
                        crate::ir::Ownership::Borrowed,
                    )
                    .expect("the receiver constant produces a value");
                // Frame analysis needs only the opcode, not method metadata or emission.
                builder.emit(op, vec![receiver], None, IrType::Void, PhpType::Void, crate::ir::Ownership::NonHeap);
                builder.terminate(Terminator::Return { value: None });
            }
            for regalloc in [false, true] {
                let layout = layout_for_function(&function, target, regalloc, false, false);
                let register = nested_call_reg_name(target.arch);
                assert_eq!(layout.callee_saved_offsets.iter().filter(|(saved, _)| *saved == register).count(),
                    1, "{name}: {op:?}, register allocation {regalloc}");
            }
        }
    }
}

/// A frame made only of register-neutral scalar work keeps the nested-call register unsaved,
/// and the same body saves it as soon as the frame owns a refcounted local.
///
/// The save is the default for every other opcode, so this pins the one exemption: pure
/// constant/arithmetic leaves do not pay a store and a load for a register they never touch.
/// A heap local brings prologue retains and epilogue releases into runtime helpers, some of
/// which use r12 as scratch on x86_64, so it removes the exemption even with a neutral body.
#[test]
fn scalar_leaf_frames_skip_the_nested_receiver_register_save() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut function = Function::new("scalar_leaf_frame".into(), IrType::I64, PhpType::Int);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let left = builder.emit_const_i64(40);
            let right = builder.emit_const_i64(2);
            let sum = builder
                .emit(Op::IAdd, vec![left, right], None, IrType::I64, PhpType::Int, crate::ir::Ownership::NonHeap)
                .expect("the addition produces a value");
            builder.terminate(Terminator::Return { value: Some(sum) });
        }
        let register = nested_call_reg_name(target.arch);
        for regalloc in [false, true] {
            let layout = layout_for_function(&function, target, regalloc, false, false);
            assert!(layout.callee_saved_offsets.iter().all(|(saved, _)| *saved != register),
                "{name}: register allocation {regalloc}");
        }

        function.add_local(
            Some("owner".into()),
            IrType::Heap(crate::ir::IrHeapKind::Object),
            PhpType::Object("Thing".into()),
            LocalKind::PhpLocal,
        );
        for regalloc in [false, true] {
            let layout = layout_for_function(&function, target, regalloc, false, false);
            assert_eq!(layout.callee_saved_offsets.iter().filter(|(saved, _)| *saved == register).count(),
                1, "{name}: heap local, register allocation {regalloc}");
        }
    }
}

/// Verifies AArch64 saves a later Mixed argument before retaining an earlier string.
#[test]
fn aarch64_prologue_saves_all_parameters_before_runtime_calls() {
    let asm = owned_string_then_mixed_prologue_asm(Target::new(
        Platform::Linux,
        Arch::AArch64,
    ));
    let later_param = asm
        .find("param $value from x2")
        .expect("AArch64 fixture should receive the later Mixed parameter in x2");
    let persist = asm
        .find("bl __rt_str_persist")
        .expect("owned string parameter should be persisted");

    assert!(later_param < persist, "later parameter was saved after retain:\n{asm}");
    assert!(asm[later_param..persist].contains("x2, [x29"), "{asm}");
}

/// Verifies x86_64 saves a later Mixed argument before retaining an earlier string.
#[test]
fn x86_64_prologue_saves_all_parameters_before_runtime_calls() {
    let asm = owned_string_then_mixed_prologue_asm(Target::new(
        Platform::Linux,
        Arch::X86_64,
    ));
    let later_param = asm
        .find("param $value from rdx")
        .expect("x86_64 fixture should receive the later Mixed parameter in rdx");
    let persist = asm
        .find("call __rt_str_persist")
        .expect("owned string parameter should be persisted");

    assert!(later_param < persist, "later parameter was saved after retain:\n{asm}");
    assert!(asm[later_param..persist].contains("rdx"), "{asm}");
}

/// Verifies the string retention helper emits one persist call on each supported ABI shape.
#[test]
fn owned_string_parameter_is_persisted_once() {
    for (target, call) in [
        (
            Target::new(Platform::Linux, Arch::AArch64),
            "bl __rt_str_persist",
        ),
        (
            Target::new(Platform::Linux, Arch::X86_64),
            "call __rt_str_persist",
        ),
    ] {
        let mut emitter = Emitter::new(target);
        retain_owned_parameter_local(&mut emitter, 16, &PhpType::Str);
        let asm = emitter.output();

        assert_eq!(asm.matches(call).count(), 1, "{asm}");
    }
}

/// Verifies callable prologues use only the stack-pointer guard and do not add
/// process-global byte accounting calls on function entry or return.
#[test]
fn callable_frames_do_not_emit_a_second_stack_budget_guard() {
    for target in [
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        let asm = owned_string_then_mixed_prologue_asm(target);
        assert!(asm.contains("call-stack overflow guard"), "{target:?}: {asm}");
        assert!(!asm.contains("recursion_stack_bytes"), "{target:?}: {asm}");
    }
}

/// Declared PHP-array unions use boxed local storage on every target.
#[test]
fn concrete_arrays_are_boxed_before_entering_php_array_union_storage() {
    for name in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let target = Target::parse(name).unwrap();
        let mut module = Module::new(target);
        module.add_function(union_array_store_fixture());

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        let asm = generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(
            asm.matches("__rt_mixed_from_value").count(),
            1,
            "{name}: a raw php-array union store must box its concrete source\n{asm}"
        );
    }
}

/// Builds a raw local store of a concrete array into declared `array` union storage.
fn union_array_store_fixture() -> Function {
    let declared_array = PhpType::php_array();
    let concrete_array = PhpType::Array(Box::new(PhpType::Int));
    let mut function = Function::new(
        "store_local_array".to_string(),
        IrType::Void,
        PhpType::Void,
    );
    let slot = function.add_local(
        Some("array".to_string()),
        IrType::from_php(&declared_array),
        declared_array,
        LocalKind::PhpLocal,
    );
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let array = builder
            .emit(
                Op::ArrayNew,
                Vec::new(),
                Some(Immediate::Capacity(0)),
                IrType::from_php(&concrete_array),
                concrete_array,
                Ownership::Owned,
            )
            .expect("array_new produces a value");
        builder.emit(
            Op::StoreLocal,
            vec![array],
            Some(Immediate::LocalSlot(slot)),
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        builder.terminate(Terminator::Return { value: None });
    }
    function
}

/// Builds a callable with an owned string parameter followed by a borrowed Mixed parameter.
fn owned_string_then_mixed_prologue_asm(target: Target) -> String {
    let mut module = Module::new(target);
    let mut function = Function::new(
        "prologue_parameter_fixture".to_string(),
        IrType::Heap(crate::ir::IrHeapKind::Mixed),
        PhpType::Mixed,
    );
    function.params.push(FunctionParam {
        name: "label".to_string(),
        ir_type: IrType::Str,
        php_type: PhpType::Str,
        by_ref: false,
        variadic: false,
    });
    function.params.push(FunctionParam {
        name: "value".to_string(),
        ir_type: IrType::Heap(crate::ir::IrHeapKind::Mixed),
        php_type: PhpType::Mixed,
        by_ref: false,
        variadic: false,
    });
    let label_slot = function.add_local(
        Some("label".to_string()),
        IrType::Str,
        PhpType::Str,
        LocalKind::PhpLocal,
    );
    let value_slot = function.add_local(
        Some("value".to_string()),
        IrType::Heap(crate::ir::IrHeapKind::Mixed),
        PhpType::Mixed,
        LocalKind::PhpLocal,
    );
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let label = builder.emit_load_local(label_slot, IrType::Str, PhpType::Str);
        builder.emit_store_local(label_slot, label);
        let value = builder.emit_load_local(
            value_slot,
            IrType::Heap(crate::ir::IrHeapKind::Mixed),
            PhpType::Mixed,
        );
        builder.terminate(Terminator::Return { value: Some(value) });
    }
    module.add_function(function);

    let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
    main.flags.is_main = true;
    {
        let mut builder = Builder::new(&mut main);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        builder.terminate(Terminator::Return { value: None });
    }
    module.add_function(main);

    generate_user_asm_from_ir(&module, false, false)
        .expect("parameter-prologue fixture should lower")
}
