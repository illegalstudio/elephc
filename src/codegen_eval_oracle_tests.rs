#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]
//! Codegen tests that need the root pipeline oracle (split step 74).
use crate::codegen::*;
use crate::codegen::platform::{Arch, Target};
use elephc_ir::*;
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind};
use crate::codegen::lower_inst::builtins::eval::EvalNativeDefaultContext;
use crate::codegen::lower_inst::builtins::eval::default_source::default_expression_source;
use elephc_codegen_support::emit::Emitter;
use elephc_core::data_section::DataSection;
use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::instruction_helpers::{expect_operand, store_if_result};
use elephc_chopper::syntax::names::static_method_symbol;
use crate::codegen::eval_callable_helpers::{EvalCallableEmitState, eval_static_method_callable_cases};
use crate::codegen::shared_state::SharedCodegenState;
use elephc_types::*;
use std::path::{Path, PathBuf};

// from eval_method_helpers.rs
use crate::codegen::eval_method_helpers::*;
    /// Intrinsic static factories enter the same eval bridge as emitted PHP static methods.
    #[test]
    fn intrinsic_static_factory_has_an_eval_method_slot_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                "<?php $factory = SplFixedArray::fromArray(...); $factory([1]);",
                std::path::Path::new("main.php"), std::path::Path::new("."), target,
            );
            let slots = collect_eval_static_method_slots(&module);
            let slot = slots.iter().find(|slot| slot.class_name == "SplFixedArray"
                && slot.method.eq_ignore_ascii_case("fromArray")).expect("eval factory slot");
            assert_eq!(slot.params.len(), 2, "{name}: caller-visible arguments");
            assert_eq!(slot.entry_symbol, static_method_symbol("SplFixedArray", "fromarray"), "{name}");
            assert!(slot.return_uses_marker && !slot.by_ref_return, "{name}: owned native result ABI");
        }
    }

// from local_analysis.rs
use crate::codegen::local_analysis::*;
    /// First-use capture outputs need raw-slot initialization before their first promotion.
    #[test]
    fn fresh_capture_promotions_count_as_stores_on_every_target() {
        let source = "<?php preg_match('/a/', 'a', $single); preg_match_all('/b/', 'bb', $many);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(name).unwrap(),
            );
            let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
            let analysis = LocalSlotAnalysis::new(main);
            for output in ["single", "many"] {
                let slot = main.locals.iter().find(|local| local.name.as_deref() == Some(output)).unwrap();
                assert!(main.instructions.iter().any(|inst| inst.op == Op::PromoteLocalRefCell
                    && matches!(inst.immediate, Some(Immediate::LocalSlotPair { first, .. }) if first == slot.id)),
                    "{name}: {output} must promote its first output binding");
                assert!(analysis.has_store(slot.id), "{name}: {output} raw payload needs prologue zero initialization");
            }
            crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        }
    }

// from null_local_proof.rs
use crate::codegen::null_local_proof::*;
    /// Lowers `source` for the host target.
    /// Lowers `source` for the host target.
    fn lower(source: &str) -> Module {
        crate::ir_lower_oracle_tests::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::detect_host(),
        )
    }

// from web.rs
use crate::codegen::web::*;
    /// Request and application shutdown retire managed static cells before resetting their heap.
    #[test]
    fn web_static_reference_bindings_retire_on_every_target() {
        let source = "<?php class WebStaticCellOwner { public static mixed $value = 41; } echo WebStaticCellOwner::$value;";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = crate::codegen::platform::Target::parse(name).unwrap();
            for application in [false, true] {
                let mut module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                    source, std::path::Path::new("main.php"), std::path::Path::new("."), target,
                );
                module.required_runtime_features.native_reference_validation = true;
                module.web_application = application;
                let mut emitter = Emitter::new(target);
                emit_web_reset(&mut emitter, &module, &DataSection::new());
                let assembly = emitter.output();
                let reset_release = assembly.find("__rt_reference_static_mixed_release").unwrap();
                let registry_reset = assembly.find("__elephc_reference_sources_reset_v1").unwrap();
                assert!(reset_release < registry_reset, "{name}: detach bindings before registry and arena reset");
                if application {
                    let shutdown = target.extern_symbol("elephc_web_application_shutdown_cleanup");
                    let body = assembly.split_once(&format!("{shutdown}:")).unwrap().1;
                    assert!(body.contains("__rt_reference_static_mixed_release"),
                        "{name}: final application cleanup owns the managed static cell");
                    assert!(body.contains("__rt_cleanup_call"), "{name}: contain each child destructor");
                }
            }
        }
    }

// from eval_method_helpers/static_intrinsics.rs

/// Generic eval suspension reaches the same reviewed wrapper as native coroutine callables.
#[test]
fn eval_fiber_suspend_dispatch_selects_the_owned_wrapper_on_every_target() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
            "<?php function nativeEvalSuspend(): void { Fiber::suspend(7); }",
            std::path::Path::new("main.php"), std::path::Path::new("."), target,
        );
        assert!(module.required_runtime_features.fiber, "{name}: select the native coroutine runtime");
        let slots = collect_eval_static_method_slots(&module);
        let slot = slots.iter().find(|slot| slot.class_name == "Fiber" && slot.method == "suspend")
            .unwrap_or_else(|| panic!("{name}: expose the native static suspension entry to eval"));
        assert_eq!(slot.entry_symbol, static_method_symbol("Fiber", "suspend"));
        assert_eq!(slot.params, [PhpType::Mixed]);
        assert!(slot.return_uses_marker && !slot.by_ref_return, "{name}: adopt the returned boxed owner");
        let mut emitter = Emitter::new(target);
        crate::codegen::runtime_metadata::callables::emit_intrinsic_method_wrappers(&module, &mut emitter);
        let assembly = emitter.output();
        let entry = format!("{}:", slot.entry_symbol);
        let body = assembly.split_once(&entry).unwrap().1;
        let before_suspend = body.split_once("__rt_fiber_suspend").unwrap().0;
        assert!(before_suspend.contains("__rt_mixed_clone"), "{name}: consume an independent suspension value");
    }
}

// from eval_property_helpers/reference_getter.rs
use crate::codegen::eval_property_helpers::reference_getter::*;
    /// Private ancestor cells retain physical ownership beneath both promoted and raw shadows.
    fn verify_hidden_mixed_reference_cells_keep_physical_ownership(name: &str) {
        let source = "<?php class HiddenCellParent { private mixed $value = 'parent'; } \
            class HiddenCellChild extends HiddenCellParent { public mixed $value = 'child'; } \
            class HiddenRawChild extends HiddenCellParent { public string $value = 'raw'; } \
            $code = $argc > 0 ? '' : 'echo 1;'; eval($code);";
        let target = Target::parse(name).unwrap();
        let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."), target,
        );
        for (class_name, owned) in [("HiddenCellParent", vec![0]),
            ("HiddenCellChild", vec![0, 1]), ("HiddenRawChild", vec![0])] {
            let class = &module.class_infos[class_name];
            assert_eq!(class.owned_reference_property_slots, owned.into_iter().collect(), "{name}: {class_name}");
            assert!(class.property_slot_is_reference(0, "value"), "{name}: hidden ancestor cell");
        }
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let raw = &module.class_infos["HiddenRawChild"];
        let marker = format!("_class_gc_desc_{}:\n", raw.class_id);
        assert!(assembly.split_once(&marker).unwrap().1.starts_with("    .byte 11, 1\n"),
            "{name}: hidden cell and raw string keep separate destruction contracts");
    }

// from eval_callable_helpers/tests.rs
use crate::codegen::eval_callable_helpers::*;
/// Eval callable arrays include the native static factory even when it has no EIR body.
#[test]
fn eval_static_factory_descriptor_cases_exist_on_every_target() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
            "<?php $factory = SplFixedArray::fromArray(...); $factory([1]);",
            std::path::Path::new("main.php"), std::path::Path::new("."), target,
        );
        let mut emitter = Emitter::new(target);
        let mut data = DataSection::new();
        let cases = eval_static_method_callable_cases(&module, &mut emitter, &mut data,
            &mut EvalCallableEmitState::new());
        assert!(cases.iter().any(|case| case.class_name == "SplFixedArray"
            && case.method_name.eq_ignore_ascii_case("fromArray")), "{name}: native factory case");
        assert!(emitter.output().contains(&static_method_symbol("SplFixedArray", "fromarray")),
            "{name}: the descriptor enters the reviewed native method wrapper");
    }
}

// from frame/gc_owners.rs
use crate::codegen::frame::gc_owners::*;
    /// Every saved native frame can enumerate its owned Rust eval scope without treating it as PHP.
    #[test]
    fn suspended_frame_visitors_include_eval_scope_owners_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                "<?php function traceFrozenScope(): void { echo 1; } traceFrozenScope();",
                std::path::Path::new("main.php"), std::path::Path::new("."), target,
            );
            module.required_runtime_features.eval_bridge = true;
            module.required_runtime_features.fiber = true;
            let function = module.functions.iter_mut().find(|function|
                function.name == "traceFrozenScope").unwrap();
            function.add_local(Some("__frozen_scope".into()),
                IrType::I64, PhpType::Int, LocalKind::EvalScope);
            elephc_ir::validate_module(&module).unwrap();
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let entry = target.extern_symbol("__elephc_eval_scope_visit_owners_v1");
            assert!(assembly.contains(&entry), "{name}: expose foreign-owned PHP cells to the saved-frame graph");
            assert!(assembly.contains("gc_frame_eval_scope_skip"), "{name}: uninitialized scopes own nothing");
            assert!(assembly.contains("__rt_gc_frame_owner_slot"), "{name}: retain exact owner-slot identity");
        }
    }

// from frame/return_epilogues.rs
use crate::codegen::frame::return_epilogues::*;
    /// Distinct nested-call marker spills share one cleanup while preserving every marker source.
    #[test]
    fn dynamic_return_markers_share_cleanup_on_every_supported_target() {
        let branches = (0..24).map(|index| format!(
            "if ($choice === {index}) {{ return sharedMarkerSource($owned, $seed); }}\n",
        )).collect::<String>();
        let source = format!("<?php \
            function sharedMarkerSource(bool $owned, string $seed): string {{ \
                if ($owned) {{ return str_repeat($seed, 2); }} return $seed; }} \
            function sharedDynamicCleanup(int $choice, bool $owned, string $seed): string {{ \
                $guard = [$seed]; $guard[] = $choice; echo count($guard); \
                {branches} return sharedMarkerSource($owned, $seed); }} \
            echo sharedDynamicCleanup($argc, $argc > 1, 'seed');");
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                &source, std::path::Path::new("main.php"), std::path::Path::new("."),
                Target::parse(name).unwrap(),
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let body = assembly.split_once("@fn name=sharedDynamicCleanup symbol=").unwrap().1
                .split_once("@endfn name=sharedDynamicCleanup").unwrap().0;
            let shared = body.lines().filter(|line|
                line.ends_with(':') && line.contains("shared_return_cleanup")).count();
            assert_eq!(shared, 1, "{name}: marker spill offsets must not duplicate cleanup");
            let push = if name == "linux-x86_64" { "mov QWORD PTR [rsp], r11" }
                else { "str x15, [sp, #-16]!" };
            let pop = if name == "linux-x86_64" { "mov r11, QWORD PTR [rsp]" }
                else { "ldr x15, [sp], #16" };
            assert_eq!(body.matches(push).count(), 24,
                "{name}: snapshot each distinct marker after equivalent return paths are merged");
            assert_eq!(body.matches(pop).count(), 1, "{name}: restore the shared marker after cleanup");
        }
    }

// from frame/return_epilogues.rs
use crate::codegen::frame::return_epilogues::*;
    /// Fresh container returns and a transferred local share cleanup with a runtime selector.
    #[test]
    fn equivalent_return_cleanup_is_bounded_on_every_supported_target() {
        let branches = (0..24).map(|index| format!(
            "if ($choice === {index}) {{ return [$seed]; }}\n",
        )).collect::<String>();
        let source = format!("<?php function sharedNativeCleanup(int $choice, mixed $seed): array {{ \
            $owned = [$seed]; $owned[] = $choice; {branches} return $owned; }} \
            echo count(sharedNativeCleanup($argc, 'seed'));");
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                &source, std::path::Path::new("main.php"), std::path::Path::new("."),
                Target::parse(name).unwrap(),
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let body = assembly.split_once("@fn name=sharedNativeCleanup symbol=").unwrap().1
                .split_once("@endfn name=sharedNativeCleanup").unwrap().0;
            let shared = body.lines().filter(|line|
                line.ends_with(':') && line.contains("shared_return_cleanup")).count();
            assert_eq!(shared, 1, "{name}: the runtime selector preserves the transferred local in shared cleanup");
            let cleanup = body.matches("epilogue cleanup $owned").count();
            assert_eq!(cleanup, 2,
                "{name}: retain one normal and one exceptional cleanup independently of the 24 return sites: {cleanup}");
        }
    }

// from lower_inst/arrays.rs
use crate::codegen::lower_inst::arrays::*;
    /// `array_splice($a, …, $a)` copies its replacement on EVERY supported target.
    ///
    /// The self-replacement snapshot (issue #676) is the first user of `Op::ArrayCloneShallow`,
    /// so `lower_array_clone_shallow` is the only thing standing between the copy and the
    /// aliased pointer that produced the wrong answer. The executable codegen shards run on
    /// `macos-aarch64`, `linux-aarch64` and `linux-x86_64`; `ios-arm64` and `ios-sim-arm64` are
    /// covered by compile tests like this one, so a target whose lowering stopped emitting the
    /// call — or rejected the opcode outright, as every target did before this change — would
    /// otherwise only surface as a wrong answer on a device.
    #[test]
    fn test_array_splice_self_replacement_clones_on_every_supported_target() {
        let source = r#"<?php
$a = [1, 2, 3];
array_splice($a, 1, 1, $a);
echo implode(",", $a);
"#;
        for target in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(target).expect("target");
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source,
                Path::new("main.php"),
                Path::new("."),
                target,
            );
            let asm = generate_user_asm_from_ir(&module, false, false)
                .unwrap_or_else(|error| panic!("{}: {error:?}", target.as_str()));
            let call = match target.arch {
                Arch::AArch64 => "bl __rt_array_clone_shallow",
                Arch::X86_64 => "call __rt_array_clone_shallow",
            };
            let call = target.transform_assembly(call);
            assert!(
                asm.contains(&call),
                "{} must copy the self-replacement before the splice ({call})",
                target.as_str()
            );
        }
    }

// from lower_inst/arrays.rs
use crate::codegen::lower_inst::arrays::*;
    /// An object offset write stays guarded by the nominal upcast rule in the backend.
    ///
    /// Lowering keeps `array<Actor>` storage for a `Player` write only because `Player` extends
    /// `Actor`. With that relation removed from the class graph, the same EIR stores an
    /// unrelated class into the element slot, and every target must refuse it instead of
    /// compiling a write whose statically resolved property offsets would read the wrong slot.
    #[test]
    fn test_object_offset_write_requires_nominal_upcast_on_every_supported_target() {
        let source = "<?php abstract class Actor { abstract public function value(): int; } \
            final class Player extends Actor { public function value(): int { return 42; } } \
            function run(): void { array<Actor> $items = [new Player()]; \
            $items[0] = new Player(); echo $items[0]->value(); } run();";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
            );
            generate_user_asm_from_ir(&module, false, false)
                .unwrap_or_else(|error| panic!("{name}: upcast write rejected: {error:?}"));
            module.class_infos.get_mut("Player").expect("Player class info").parent = None;
            let error = format!(
                "{:?}",
                generate_user_asm_from_ir(&module, false, false)
                    .expect_err("an unrelated class write must not compile")
            );
            assert!(
                error.contains("array_set element PHP type"),
                "{name}: unexpected error: {error}"
            );
        }
    }

// from lower_inst/callables.rs
pub fn body<'a>(assembly: &'a str, name: &str) -> &'a str {
    assembly.split_once(&format!("@fn name={name} symbol=")).unwrap().1
        .split("@fn name=").next().unwrap()
}
use crate::codegen::lower_inst::callables::*;
    /// Keeps target selection separate from the two original descriptor ownership policies.
    fn verify_joined_invocation(string_only: bool) {
        let receiver = if string_only { "string" } else { "mixed" };
        let source = format!("<?php \
            class ArrayJoinBase {{ \
                public function first(mixed $value): mixed {{return $value;}} \
                public function second(mixed $value): mixed {{return $value;}} \
                public static function staticFirst(mixed $value): mixed {{return $value;}} \
                public static function staticSecond(mixed $value): mixed {{return $value;}} \
            }} \
            class ArrayJoinChild extends ArrayJoinBase {{}} \
            function invokeArrayJoin({receiver} $receiver,string $method,array $args): mixed {{ \
                return call_user_func_array(array($receiver,$method),$args); \
            }}");
        for target in ["linux-x86_64", "linux-aarch64", "macos-aarch64", "ios-arm64", "ios-sim-arm64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                &source, std::path::Path::new("main.php"), std::path::Path::new("."),
                Target::parse(target).unwrap(),
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let function = body(&assembly, "invokeArrayJoin");
            assert_eq!(function.matches("__rt_callable_invoke_owned_args").count(), 1,
                "{target}: persistent static descriptors share one borrowed invocation path");
            assert_eq!(function.matches("__rt_callable_invoke_owned_descriptor_args").count(),
                usize::from(!string_only),
                "{target}: receiver-captured descriptors share one owning invocation path");
        }
    }

// from lower_inst/reference_payloads.rs
use crate::codegen::lower_inst::reference_payloads::*;
    /// Detached native parameters select their final frame layout instead of the entry cell ABI.
    #[test]
    fn detached_reference_mutation_layout_uses_final_frame_storage_on_every_target() {
        let source = r#"<?php
function nativeDetachedMutationLayout(string &$text, mixed $replacement): void {
    $text = $replacement; $text[0] = 'Z'; unset($text);
}
"#;
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(source,
                std::path::Path::new("main.php"), std::path::Path::new("."), target);
            for (storage, code) in [(PhpType::Str, 2), (PhpType::Mixed, 0)] {
                let mut function = module.functions.iter().find(|function|
                    function.name == "nativeDetachedMutationLayout").unwrap().clone();
                function.locals[0].php_type = storage.clone();
                function.locals[0].ir_type = if storage == PhpType::Str { IrType::Str } else { IrType::Heap(elephc_ir::IrHeapKind::Mixed) };
                let (query_index, query) = function.instructions.iter().enumerate().find(|(_, inst)| inst.immediate ==
                    Some(Immediate::RuntimeCall(elephc_ir::RuntimeCallTarget::ReferenceCellMutationLayout)))
                    .unwrap();
                let layout = frame::layout_for_function(&function, target, false, false, false);
                let mut emitter = Emitter::new(target);
                let mut data = DataSection::new();
                let mut shared = SharedCodegenState::default();
                {
                    let mut context = FunctionContext::new(&module, &function, &mut emitter, &mut data,
                        &mut shared, layout, false, false, false, None);
                    context.begin_instruction(elephc_ir::InstId::from_raw(query_index as u32));
                    crate::codegen::lower_inst::reference_payloads::lower_mutation_layout(&mut context, query).unwrap();
                }
                let assembly = emitter.output();
                let detached = assembly.lines().find(|line| line.trim_end().ends_with(':')
                    && line.contains("reference_mutation_detached")).unwrap();
                let arm = assembly.split_once(detached).unwrap().1.split("reference_mutation_layout_done").next().unwrap();
                let expected = if target.arch == Arch::AArch64 {
                    format!("mov x0, #{code}")
                } else { format!("mov rax, {code}") };
                assert!(arm.contains(&expected), "{name}: {storage:?} detached layout: {arm}");
            }
        }
    }

// from lower_inst/reference_payloads.rs
use crate::codegen::lower_inst::reference_payloads::*;
    /// Scalar readers preserve the raw ABI while probing current canonical shape on every target.
    #[test]
    fn scalar_reference_readers_probe_current_physical_layout_on_every_target() {
        let source = "<?php \
            function readNativeIntReference(int &$value): int { return $value; } \
            function readNativeBoolReference(bool &$value): bool { return $value; } \
            function readNativeFloatReference(float &$value): float { return $value; } \
            function readNativeStringReference(string &$value): string { return $value; } \
            function readNativeNullableReference(?int &$value): ?int { return $value; }";
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(source,
                std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(target).unwrap());
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            for name in ["readNativeIntReference", "readNativeBoolReference", "readNativeFloatReference",
                "readNativeStringReference", "readNativeNullableReference"]
            {
                let body = assembly.split_once(&format!("@fn name={name} symbol=")).unwrap().1
                    .split_once(&format!("@endfn name={name}")).unwrap().0;
                let probe = body.find("__rt_reference_cell_canonical").unwrap();
                assert!(body[probe..].contains("__rt_mixed_deref"),
                    "{target} {name}: canonical payloads must expose the actual child");
                assert!(body[probe..].contains("reference_raw_payload"),
                    "{target} {name}: headerless arguments must retain their raw layout");
                if target == "linux-x86_64" && name == "readNativeStringReference" {
                    let unbox = body[probe..].find("__rt_mixed_unbox").unwrap() + probe;
                    let canonical = body[unbox..].lines().take_while(|line|
                        !(line.trim_end().ends_with(':') && line.contains("reference_raw_payload")))
                        .collect::<Vec<_>>().join("\n");
                    assert!(canonical.contains("mov rax, rdi"),
                        "{target}: unbox returns the canonical string pointer in rdi");
                    assert!(!canonical.contains("mov rdx, rsi"),
                        "{target}: unbox already returns the string length in rdx");
                }
            }
        }
    }

// from lower_inst/callable_argument_normalizer.rs
use crate::codegen::lower_inst::callable_argument_normalizer::*;
    /// Multiple unrestricted boxed invocation sites reuse one complete candidate resolver.
    #[test]
    fn boxed_descriptor_invocations_share_candidate_tables_on_every_target() {
        let source = "<?php function sharedBoxedFirst(mixed $callback, array $args): mixed { \
            return call_user_func_array($callback, $args); } \
            function sharedBoxedSecond(mixed $callback, array $args): mixed { \
            return call_user_func_array($callback, $args); } \
            function sharedBoxedTarget(string $value): string { return $value; }";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."),
                Target::parse(name).unwrap(),
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            for function in ["sharedBoxedFirst", "sharedBoxedSecond"] {
                let body = assembly.split_once(&format!("@fn name={function} symbol=")).unwrap().1
                    .split_once(&format!("@endfn name={function}")).unwrap().0;
                assert_eq!(body.matches(crate::codegen::lower_inst::callable_argument_normalizer::CALLABLE_ARGUMENT_NORMALIZER).count(), 1,
                    "{name}: {function} resolves its callback through the shared entry");
                assert!(!body.contains("runtime_string_descriptor_next")
                    && !body.contains("callable_array_instance_next"),
                    "{name}: {function} must not copy the candidate tables");
                assert!(body.contains("__rt_callable_invoke_owned_descriptor_args"),
                    "{name}: {function} transfers its selected descriptor to bounded invocation");
            }
            assert_eq!(assembly.matches(&format!("{}:\n", crate::codegen::lower_inst::callable_argument_normalizer::CALLABLE_ARGUMENT_NORMALIZER)).count(), 1,
                "{name}: emit one resolver for the module");
        }
    }

// from lower_inst/callable_argument_normalizer.rs
use crate::codegen::lower_inst::callable_argument_normalizer::*;
    /// Shared argument normalization discovers an eval closure owner without a source eval local.
    fn verify_callable_argument_normalizer_discovers_eval_callback_owner(name: &str) {
        let source = "<?php function acceptOwnedEvalCallback(callable $callback): mixed { return $callback(); } \
            class NativeNormalizerInvoke { public function __invoke(): int { return 2; } } \
            function makeNativeNormalizerInvoke(): mixed { return new NativeNormalizerInvoke(); } \
            $callback = makeNativeNormalizerInvoke(); \
            if (!is_callable($callback)) { throw new TypeError('expected an invokable object'); } \
            acceptOwnedEvalCallback($callback); \
            $code = $argc > 0 ? 'acceptOwnedEvalCallback(function (): int { return 1; });' : ''; eval($code);";
            let target = Target::parse(name).unwrap();
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."), target,
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let helper = assembly.split_once("_eir_callable_argument_normalizer:\n").unwrap().1;
            let owner = helper.find("__elephc_eval_object_context").unwrap();
            let probe = helper.find("__elephc_eval_is_callable").unwrap();
            let wrapper = helper.find("__elephc_eval_wrap_callback").unwrap();
            assert!(owner < probe && probe < wrapper,
                "{name}: native shape misses must discover and probe the callback's real owner");
            let string_miss = helper.lines().skip_while(|line|
                !(line.contains("_mixed_string_descriptor_missing_") && line.ends_with(':')))
                .skip(1).take_while(|line| !line.ends_with(':')).collect::<Vec<_>>().join("\n");
            assert!(string_miss.contains("mixed_callable_value_not_callable"),
                "{name}: an unknown native name must reach the eval callback probe: {string_miss}");
    }

// from lower_inst/descriptor_entries/tests.rs
use crate::codegen::lower_inst::descriptor_entries::*;
/// A compiled PHP static method, declared or imported from a trait, follows the marker, while
/// a native static intrinsic and a method the module does not compile always persist.
#[test]
fn static_string_result_follows_the_marker_only_for_compiled_php_methods() {
    for name in ["macos-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
            "<?php trait T { public static function fromTrait(): string { return strtoupper(static::class); } }
             class A { use T; public static function own(): string { return implode(',', [static::class]); } }
             function suspendOnce(): void { Fiber::suspend(1); }
             echo A::own(), A::fromTrait();",
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            target,
        );
        assert_eq!(static_string_result(&module, "A", "own"), StaticStringResult::FollowMarker, "{name}");
        assert_eq!(static_string_result(&module, "A", "fromtrait"), StaticStringResult::FollowMarker, "{name}");
        assert_eq!(static_string_result(&module, "Fiber", "suspend"), StaticStringResult::AlwaysPersist, "{name}");
        assert_eq!(static_string_result(&module, "A", "missing"), StaticStringResult::AlwaysPersist, "{name}");
    }
}

// from lower_inst/callables/shared_selector.rs
use crate::codegen::lower_inst::callables::shared_selector::*;
    /// Factory and declared-`callable` conversions in different class scopes and functions
    /// call one selector per policy instead of expanding the candidate inventory per site,
    /// and only a scope with non-public candidates keeps a small inline prefix.
    #[test]
    fn conversions_share_one_selector_per_policy_on_every_target() {
        let source = "<?php
            class Worker {
                public function a(): int { return 1; }
                public function b(): int { return 2; }
                public static function s(): int { return 3; }
            }
            final class First {
                private ?Closure $cb = null;
                public function __construct(callable $cb) { $this->cb = Closure::fromCallable($cb); }
                private function own(): int { return 4; }
                public function total(): int { return $this->own() + ($this->cb)(); }
            }
            final class Second {
                private ?Closure $cb = null;
                public function __construct(callable $cb) { $this->cb = Closure::fromCallable($cb); }
                public function total(): int { return ($this->cb)(); }
            }
            function callFirst(callable $cb): mixed { return $cb(); }
            function callSecond(callable $cb): mixed { return $cb(); }
            echo (new First([new Worker(), 'a']))->total(), (new Second('Worker::s'))->total(),
                callFirst(fn(): int => 5), callSecond([new Worker(), 'b']);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source,
                std::path::Path::new("main.php"),
                std::path::Path::new("."),
                Target::parse(name).unwrap(),
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let mut selectors = Vec::new();
            for function in ["First::__construct", "Second::__construct", "callFirst", "callSecond"] {
                let body = function_body(&assembly, function);
                assert!(
                    !body.contains("mixed_callable_value_string")
                        && !body.contains("mixed_callable_value_array")
                        && !body.contains("mixed_callable_value_object"),
                    "{name}: {function} must not copy the public candidate selector"
                );
                selectors.push(called_selector(body).to_string());
            }
            assert_eq!(selectors[0], selectors[1], "{name}: both factories share one selector");
            assert_eq!(selectors[2], selectors[3], "{name}: both declared calls share one selector");
            for selector in &selectors {
                assert_eq!(
                    assembly.matches(&format!("{selector}:\n")).count(),
                    1,
                    "{name}: {selector} is emitted once"
                );
            }
            assert!(
                function_body(&assembly, "First::__construct").contains("scope_callable_array"),
                "{name}: First keeps its private method inline"
            );
            assert!(
                !function_body(&assembly, "Second::__construct").contains("scope_callable_"),
                "{name}: Second has no scope-only candidates"
            );
        }
    }

// from lower_inst/callables/shared_selector.rs
use crate::codegen::lower_inst::callables::shared_selector::*;
    /// Invoking a `?Closure` value needs no candidate selector, so a program whose only dynamic
    /// call goes through one links neither the argument normalizer nor any builtin wrapper.
    #[test]
    fn nullable_closure_invocations_link_no_selector_on_every_target() {
        let source = "<?php
            final class Job {
                private ?Closure $run = null;
                public function set(Closure $run): void { $this->run = $run; }
                public function go(): mixed { $run = $this->run; return $run === null ? null : $run(); }
            }
            $job = new Job();
            $job->set(fn(): int => 1);
            echo $job->go();";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source,
                std::path::Path::new("main.php"),
                std::path::Path::new("."),
                Target::parse(name).unwrap(),
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            assert!(function_body(&assembly, "Job::go").contains("closure_union_done"), "{name}");
            assert!(
                !assembly.contains("_eir_callable_argument_normalizer:")
                    && !assembly.contains("_callable_builtin_")
                    && !assembly.contains("_eir_callable_selector_"),
                "{name}: a Closure-only invocation must not link a candidate selector"
            );
        }
    }

// from lower_inst/objects/property_fetch_for_write.rs
use crate::codegen::lower_inst::objects::property_fetch_for_write::*;
    /// Mixed write fetches preserve the wrapper and publish their new child before retiring the old box.
    #[test]
    fn native_mixed_property_split_preserves_reference_on_every_target() {
        let source = "<?php class NativeMixedSplitOwner { public mixed $value = []; \
            public function &valueRef(): mixed { return $this->value; } } \
            function splitNativeMixedProperty(NativeMixedSplitOwner $holder): void { \
                $holder->value['nested'][] = 1; } \
            $holder = new NativeMixedSplitOwner(); $alias =& $holder->valueRef(); \
            splitNativeMixedProperty($holder);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(source,
                std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(name).unwrap());
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let body = assembly.split_once("@fn name=splitNativeMixedProperty symbol=").unwrap().1
                .split_once("@endfn name=splitNativeMixedProperty").unwrap().0;
            let follow = body.find("mixed_property_split_phpref_payload").unwrap();
            let clone = body[follow..].find("__rt_mixed_clone").unwrap() + follow;
            let release = body[clone..].find("__rt_decref_mixed").unwrap() + clone;
            let store = if name == "linux-x86_64" { "mov QWORD PTR [r10], rax" } else { "str x0, [x10]" };
            assert!(body[clone..release].contains(store), "{name}: publish the new child before cleanup");
        }
    }

// from lower_inst/objects/property_element_writes.rs
use crate::codegen::lower_inst::objects::property_element_writes::*;
    /// Element writes into typed properties fetch for write, store nothing back in EIR, and
    /// publish a relocated container from the backend on every supported target.
    #[test]
    fn typed_property_element_writes_stay_in_place_on_every_target() {
        let source = "<?php final class InPlaceStore { \
            public array<int, int> $map = []; public array<int> $list = []; } \
            function putInPlace(InPlaceStore $store, int $key, int $value): void { \
                $store->map[$key] = $value; $store->list[] = $value; $store->list[$key] = $value; } \
            putInPlace(new InPlaceStore(), 1, 2);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(source,
                std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(name).unwrap());
            let function = module.functions.iter()
                .find(|function| function.name == "putInPlace").unwrap();
            for write in [Op::HashSet, Op::ArrayPush, Op::ArraySet] {
                // The lazy-initialization arm stores a fresh container; the write's own block
                // must not store the fetched one back.
                let ops: Vec<Op> = function.blocks.iter()
                    .map(|block| block.instructions.iter()
                        .map(|id| function.instruction(*id).unwrap().op).collect::<Vec<_>>())
                    .find(|ops| ops.contains(&write))
                    .unwrap_or_else(|| panic!("{name}: missing {write:?}"));
                assert!(!ops.contains(&Op::PropSet), "{name}: {write:?} never stores the container back");
                let index = ops.iter().position(|op| *op == write).unwrap();
                assert_eq!(ops[index - 1], Op::PropGetForWrite,
                    "{name}: {write:?} takes the container fetched for write, with nothing between");
            }
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let body = assembly.split_once("@fn name=putInPlace symbol=").unwrap().1
                .split_once("@endfn name=putInPlace").unwrap().0;
            let published = body.matches("prop_element_write_unchanged").count();
            assert!(published >= 6, "{name}: each write compares and publishes its container");
        }
    }

// from lower_inst/objects/property_element_writes.rs
use crate::codegen::lower_inst::objects::property_element_writes::*;
    /// A boxed value stored into concrete element storage is converted inside the write, where
    /// user code can run, so that write keeps the private-copy shape on every target.
    #[test]
    fn boxed_values_into_typed_elements_write_a_private_copy_on_every_target() {
        let source = "<?php final class CopyStore { public array<string, string> $names = []; \
            public array<string, mixed> $any = []; } \
            function putBoxed(CopyStore $store, mixed $value): void { \
                $store->names['a'] = $value; } \
            function putAny(CopyStore $store, mixed $value): void { \
                $store->any['a'] = $value; } \
            putBoxed(new CopyStore(), 'x'); putAny(new CopyStore(), 'x');";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(source,
                std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(name).unwrap());
            let block_ops = |function: &str| {
                let function = module.functions.iter().find(|f| f.name == function).unwrap();
                function.blocks.iter()
                    .map(|block| block.instructions.iter()
                        .map(|id| function.instruction(*id).unwrap().op).collect::<Vec<_>>())
                    .find(|ops| ops.contains(&Op::HashSet))
                    .unwrap_or_else(|| panic!("{name}: missing hash_set"))
            };
            let boxed = block_ops("putBoxed");
            assert!(boxed.contains(&Op::PropSet) && !boxed.contains(&Op::PropGetForWrite),
                "{name}: a converting write stores a private copy back");
            let any = block_ops("putAny");
            assert!(any.contains(&Op::PropGetForWrite) && !any.contains(&Op::PropSet),
                "{name}: a boxed value into boxed storage needs no conversion and stays in place");
        }
    }

// from lower_inst/objects/property_element_writes.rs
use crate::codegen::lower_inst::objects::property_element_writes::*;
    /// A store or an initialization probe through a class-typed receiver that may be the null
    /// sentinel is guarded on every supported target, and `$this` is not.
    #[test]
    fn null_object_receiver_writes_are_guarded_on_every_target() {
        let source = "<?php final class GuardedNode { public int $count = 0; public array<int> $list; \
            public function own(): void { $this->count = 1; } } \
            function writeThrough(array<GuardedNode> $nodes): void { \
                $nodes[5]->count = 2; $nodes[5]->list[] = 3; } \
            $node = new GuardedNode(); $node->own(); writeThrough([$node]);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(source,
                std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(name).unwrap());
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let body = |function: &str| assembly
                .split_once(&format!("@fn name={function} symbol=")).unwrap().1
                .split_once(&format!("@endfn name={function}")).unwrap().0.to_string();
            let through = body("writeThrough");
            assert!(through.contains("prop_write_null_receiver"), "{name}: the store is guarded");
            assert!(through.contains("prop_initialized_null_receiver"), "{name}: the probe is guarded");
            let own = body("GuardedNode::own");
            assert!(!own.contains("prop_write_null_receiver"), "{name}: $this needs no guard");
        }
    }

// from lower_inst/objects/mixed_property_type_guard/reference_coercion.rs
use crate::codegen::lower_inst::objects::mixed_property_type_guard::reference_coercion::*;
    /// Inherited and hidden declarations retain their owners independently of receiver class names.
    #[test]
    fn native_reference_validators_use_physical_declaring_classes() {
        let source = r#"<?php
class NativeValidatorOwnerBase {
    private int $hidden = 1;
    public int $redeclared = 1;
    public static string $inherited = 'base';
}
class NativeValidatorOwnerChild extends NativeValidatorOwnerBase {
    private string $hidden = 'child';
    public int $redeclared = 2;
    public static string $own = 'child';
}
$object = new NativeValidatorOwnerChild();
echo $object->redeclared, NativeValidatorOwnerChild::$inherited, NativeValidatorOwnerChild::$own;
"#;
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."),
                crate::codegen::platform::Target::parse(target).unwrap(),
            );
            let child = &module.class_infos["NativeValidatorOwnerChild"];
            let hidden = child.properties.iter().position(|(name, ty)|
                name == "hidden" && *ty == PhpType::Int).unwrap();
            let visible = child.visible_property_index("hidden").unwrap();
            for (index, owner) in [
                (hidden, "NativeValidatorOwnerBase"), (visible, "NativeValidatorOwnerChild"),
                (child.visible_property_index("redeclared").unwrap(), "NativeValidatorOwnerChild"),
            ] {
                assert_eq!(declaration_slot(&module, child.class_id, index as u32, false)
                    .unwrap().class_name, owner, "{target}: physical instance declaration");
            }
            for (name, owner) in [("inherited", "NativeValidatorOwnerBase"), ("own", "NativeValidatorOwnerChild")] {
                let index = child.static_properties.iter().position(|(property, _)| property == name).unwrap();
                assert_eq!(declaration_slot(&module, child.class_id, index as u32, true)
                    .unwrap().class_name, owner, "{target}: physical static declaration");
            }
        }
    }

// from runtime_metadata/classes.rs
use crate::codegen::runtime_metadata::classes::*;
    /// Generates user assembly for `source` and returns how often the referenced-class set was
    /// computed and how often the emitted-method key table was built while doing so.
    /// Generates user assembly for `source` and returns how often the referenced-class set was
    /// computed and how often the emitted-method key table was built while doing so.
    fn scans(source: &str) -> (usize, usize) {
        let mut module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse("linux-x86_64").expect("supported target"),
        );
        elephc_ir_passes::ir_passes::optimize_module(&mut module);
        let classes_before = crate::codegen::runtime_metadata::classes::class_name_computations();
        let keys_before = crate::codegen::runtime_metadata::classes::emitted_key_builds();
        crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("assembly");
        (
            crate::codegen::runtime_metadata::classes::class_name_computations() - classes_before,
            crate::codegen::runtime_metadata::classes::emitted_key_builds() - keys_before,
        )
    }

// from runtime_metadata/native_references.rs
use crate::codegen::runtime_metadata::native_references::*;
    /// Hidden physical fields and static descriptors preserve distinct native callback identities.
    #[test]
    fn native_reference_metadata_covers_physical_slots_on_every_target() {
        let source = r#"<?php
class NativeBindingRowsBase {
    private int $value = 1;
    public function &baseReference(): int { return $this->value; }
}
class NativeBindingRowsChild extends NativeBindingRowsBase {
    public string $value = 'child';
    public static string $label = 'label';
}
class NativeBindingRowsBorrowed {
    public function __construct(public int &$value) {}
}
$value = 1; $borrowed = new NativeBindingRowsBorrowed($value);
$object = new NativeBindingRowsChild();
$a =& $object->baseReference(); $b =& $object->value;
echo $a, $b, $borrowed->value, NativeBindingRowsChild::$label;
"#;
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."),
                crate::codegen::platform::Target::parse(target).unwrap(),
            );
            assert!(emit_native_reference_metadata(&module).unwrap().is_empty());
            elephc_ir_lower::enable_native_reference_validation(&mut module).unwrap();
            let child = &module.class_infos["NativeBindingRowsChild"];
            let borrowed = &module.class_infos["NativeBindingRowsBorrowed"];
            assert!(!borrowed.property_slot_owns_reference(0));
            let output = emit_native_reference_metadata(&module).unwrap();
            let label = format!("_native_reference_source_rows_{}:\n", child.class_id);
            let row = output.split_once(&label).unwrap().1;
            assert!(row.starts_with(&format!("    .quad 2\n    .quad 8\n    .quad {}\n    .quad 24\n    .quad {}\n",
                descriptor_symbol(child.class_id, 0, false), descriptor_symbol(child.class_id, 1, false))),
                "{target}: hidden and visible property bindings remain physically distinct");
            assert!(output.contains(&format!("{}:\n", descriptor_symbol(child.class_id, 0, true))),
                "{target}: static declarations retain their own descriptor namespace");
            assert!(!output.contains(&format!("_native_reference_source_rows_{}:", borrowed.class_id)),
                "{target}: borrowed frames cannot publish owned native cell bindings");
            let callback = module.functions.iter_mut().find(|function|
                function.flags.is_native_reference_validator).unwrap();
            callback.params.pop();
            assert!(emit_native_reference_metadata(&module).is_err(),
                "{target}: descriptor entries cannot silently acquire PHP calling conventions");
        }
    }


// from eval_property_helpers/reference_getter.rs
        /// Verifies the fixture on macos-aarch64.
        #[test]
        fn macos_aarch64() { verify_hidden_mixed_reference_cells_keep_physical_ownership("macos-aarch64"); }

// from eval_property_helpers/reference_getter.rs
        /// Verifies the fixture on ios-arm64.
        #[test]
        fn ios_arm64() { verify_hidden_mixed_reference_cells_keep_physical_ownership("ios-arm64"); }

// from eval_property_helpers/reference_getter.rs
        /// Verifies the fixture on ios-sim-arm64.
        #[test]
        fn ios_sim_arm64() { verify_hidden_mixed_reference_cells_keep_physical_ownership("ios-sim-arm64"); }

// from eval_property_helpers/reference_getter.rs
        /// Verifies the fixture on linux-aarch64.
        #[test]
        fn linux_aarch64() { verify_hidden_mixed_reference_cells_keep_physical_ownership("linux-aarch64"); }

// from eval_property_helpers/reference_getter.rs
        /// Verifies the fixture on linux-x86_64.
        #[test]
        fn linux_x86_64() { verify_hidden_mixed_reference_cells_keep_physical_ownership("linux-x86_64"); }

// from lower_inst/callables.rs
    /// Raw mixed arrays retain inherited targets while outlining repeated argument handling.
    #[test]
    fn mixed_array_targets_join_before_owned_argument_invocation_on_every_target() {
        verify_joined_invocation(false);
    }

// from lower_inst/callables.rs
    /// String-only arrays never transfer ownership of their persistent static descriptor.
    #[test]
    fn string_array_targets_join_before_borrowed_argument_invocation_on_every_target() {
        verify_joined_invocation(true);
    }

// from lower_inst/callable_argument_normalizer.rs
    /// Verifies eval owner discovery on macOS ARM64.
    #[test]
    fn callable_argument_normalizer_eval_owner_macos_aarch64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("macos-aarch64");
    }

// from lower_inst/callable_argument_normalizer.rs
    /// Verifies eval owner discovery on iOS devices.
    #[test]
    fn callable_argument_normalizer_eval_owner_ios_arm64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("ios-arm64");
    }

// from lower_inst/callable_argument_normalizer.rs
    /// Verifies eval owner discovery on the iOS simulator.
    #[test]
    fn callable_argument_normalizer_eval_owner_ios_sim_arm64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("ios-sim-arm64");
    }

// from lower_inst/callable_argument_normalizer.rs
    /// Verifies eval owner discovery on Linux ARM64.
    #[test]
    fn callable_argument_normalizer_eval_owner_linux_aarch64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("linux-aarch64");
    }

// from lower_inst/callable_argument_normalizer.rs
    /// Verifies eval owner discovery on Linux x86_64.
    #[test]
    fn callable_argument_normalizer_eval_owner_linux_x86_64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("linux-x86_64");
    }

// from runtime_metadata/classes.rs
    /// Generates user assembly for `source` and returns how often the referenced-class set was
    /// computed and how often the emitted-method key table was built while doing so.


// from null_local_proof.rs
    /// DCE copies the tail into the `null` arm, so its read follows the null store in one block.
    #[test]
    fn null_store_in_the_same_block_proves_the_read() {
        let module = lower(
            r#"<?php
function jo(int $n) { $o = new stdClass(); if ($n > 0) { $o = null; } var_dump($o); return 0; }
jo($argc);
"#,
        );
        let jo = function(&module, "jo");
        let loads = null_typed_loads(jo, "o");
        assert!(!loads.is_empty(), "the null arm reads $o typed null");
        for (load, slot) in loads {
            assert!(null_store_reaches_load(jo, load, slot, false));
        }
    }

// from null_local_proof.rs
    /// A read below an inner `if` of the null arm is proven through every predecessor.
    #[test]
    fn null_store_on_every_incoming_path_proves_the_read() {
        let module = lower(
            r#"<?php
function nested(int $n) { $o = new stdClass(); if ($n > 0) { $o = null; if ($n > 1) { echo "deep"; } var_dump($o); return 1; } var_dump($o); return 0; }
nested($argc);
"#,
        );
        let nested = function(&module, "nested");
        let loads = null_typed_loads(nested, "o");
        assert!(!loads.is_empty(), "the null arm reads $o typed null");
        for (load, slot) in loads {
            assert!(null_store_reaches_load(nested, load, slot, false));
        }
    }

// from null_local_proof.rs
    /// Only one `switch` case stores `null`, so the read after the switch is reached by paths
    /// that still hold the object, and the proof must refuse it whatever the env says. Switch
    /// exits used to leave a stale `null` fact there; they now join every edge, so the read is
    /// no longer typed `null`, and the analysis is asked about it directly.
    #[test]
    fn a_read_reached_by_a_non_null_path_is_not_proven() {
        let module = lower(
            r#"<?php
function w(int $n) { $o = new stdClass(); switch ($n) { case 1: $o = null; break; case 2: echo "two"; break; } var_dump($o); return 0; }
w($argc);
"#,
        );
        let w = function(&module, "w");
        let slot = w
            .locals
            .iter()
            .find(|local| local.name.as_deref() == Some("o"))
            .expect("w: missing local $o")
            .id;
        // The `var_dump($o)` argument, picked by source column: the switch exit's merge edges
        // also load `$o` (to box it), and the one in `case 1` follows the null store.
        let var_dump_col = 121;
        let after_switch = w
            .blocks
            .iter()
            .flat_map(|block| block.instructions.iter().copied())
            .find(|inst_id| {
                w.instruction(*inst_id).is_some_and(|inst| {
                    inst.op == Op::LoadLocal
                        && inst.immediate == Some(Immediate::LocalSlot(slot))
                        && inst.span.is_some_and(|span| span.line == 2 && span.col == var_dump_col)
                })
            })
            .expect("w reads $o after the switch");
        assert!(!null_store_reaches_load(w, after_switch, slot, false));
        assert!(
            null_typed_loads(w, "o").iter().all(|(load, _)| *load != after_switch),
            "the switch exit no longer leaves a stale null fact for $o"
        );
    }

// from null_local_proof.rs
    /// A slot that may be a reference cell is never proven, whatever its stores say.
    #[test]
    fn a_reference_cell_slot_is_not_proven() {
        let module = lower(
            r#"<?php
function jo(int $n) { $o = new stdClass(); if ($n > 0) { $o = null; } var_dump($o); return 0; }
jo($argc);
"#,
        );
        let jo = function(&module, "jo");
        for (load, slot) in null_typed_loads(jo, "o") {
            assert!(!null_store_reaches_load(jo, load, slot, true));
        }
    }

// from lower_inst/objects/mixed_property_type_guard/reference_coercion.rs
/// Emits one boxed declaration coercion, selecting strictness from its native context.


// helper from null_local_proof.rs
    /// Returns the named user function of `module`.
    pub fn function<'m>(module: &'m Module, name: &str) -> &'m Function {
        module
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("missing function {name}"))
    }

// helper from null_local_proof.rs
    /// Returns every `load_local` of the PHP local `$name` typed `null`, with its slot.
    pub fn null_typed_loads(function: &Function, name: &str) -> Vec<(InstId, LocalSlotId)> {
        let slot = function
            .locals
            .iter()
            .find(|local| local.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("{}: missing local ${name}", function.name))
            .id;
        function
            .blocks
            .iter()
            .flat_map(|block| block.instructions.iter().copied())
            .filter(|inst_id| {
                function.instruction(*inst_id).is_some_and(|inst| {
                    inst.op == Op::LoadLocal
                        && inst.immediate == Some(Immediate::LocalSlot(slot))
                        && inst.result_php_type.codegen_repr() == PhpType::Void
                })
            })
            .map(|inst_id| (inst_id, slot))
            .collect()
    }

// helper from lower_inst/callables/shared_selector.rs
    /// Returns the assembly between one function's source-map markers.
    pub fn function_body<'a>(assembly: &'a str, name: &str) -> &'a str {
        assembly
            .split_once(&format!("@fn name={name} symbol="))
            .unwrap_or_else(|| panic!("missing function {name}"))
            .1
            .split_once(&format!("@endfn name={name}"))
            .unwrap()
            .0
    }

// helper from lower_inst/descriptor_entries.rs
/// How a static descriptor entry owns the string its single selected implementation returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticStringResult {
    /// A compiled PHP implementation publishes whether its return path hands over an owned
    /// string, and persisting one it already owns would leak the original: only a borrowed
    /// string is persisted.
    FollowMarker,
    /// Any other implementation does not take part in that protocol, and the marker register
    /// may hold a stale value: its string is always persisted.
    AlwaysPersist,
}

// helper from lower_inst/descriptor_entries.rs
/// Chooses how a static descriptor entry owns the string result of `impl_class::method_key`.
pub fn static_string_result(module: &elephc_ir::Module, impl_class: &str, method_key: &str) -> StaticStringResult {
    use crate::codegen::runtime_callable_invoker::compiled_class_method;
    if compiled_class_method(module, impl_class, method_key, true).is_some() {
        StaticStringResult::FollowMarker
    } else {
        StaticStringResult::AlwaysPersist
    }
}

pub fn called_selector(body: &str) -> &str {
    let start = body.find("_eir_callable_selector_").expect("body calls a shared selector");
    let tail = &body[start..];
    let end = tail
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(tail.len());
    &tail[..end]
}


// from lower_inst/objects/mixed_property_type_guard/reference_coercion.rs
    /// Inherited and hidden declarations retain their owners independently of receiver class names.
    #[test]
    fn native_reference_validators_use_physical_declaring_classes_dup() {
        let source = r#"<?php
class NativeValidatorOwnerBase {
    private int $hidden = 1;
    public int $redeclared = 1;
    public static string $inherited = 'base';
}
class NativeValidatorOwnerChild extends NativeValidatorOwnerBase {
    private string $hidden = 'child';
    public int $redeclared = 2;
    public static string $own = 'child';
}
$object = new NativeValidatorOwnerChild();
echo $object->redeclared, NativeValidatorOwnerChild::$inherited, NativeValidatorOwnerChild::$own;
"#;
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower_oracle_tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."),
                crate::codegen::platform::Target::parse(target).unwrap(),
            );
            let child = &module.class_infos["NativeValidatorOwnerChild"];
            let hidden = child.properties.iter().position(|(name, ty)|
                name == "hidden" && *ty == PhpType::Int).unwrap();
            let visible = child.visible_property_index("hidden").unwrap();
            for (index, owner) in [
                (hidden, "NativeValidatorOwnerBase"), (visible, "NativeValidatorOwnerChild"),
                (child.visible_property_index("redeclared").unwrap(), "NativeValidatorOwnerChild"),
            ] {
                assert_eq!(declaration_slot(&module, child.class_id, index as u32, false)
                    .unwrap().class_name, owner, "{target}: physical instance declaration");
            }
            for (name, owner) in [("inherited", "NativeValidatorOwnerBase"), ("own", "NativeValidatorOwnerChild")] {
                let index = child.static_properties.iter().position(|(property, _)| property == name).unwrap();
                assert_eq!(declaration_slot(&module, child.class_id, index as u32, true)
                    .unwrap().class_name, owner, "{target}: physical static declaration");
            }
        }
    }

// from runtime_metadata/classes.rs
    /// The referenced-class set is computed once per generation however many emitters ask for it,
    /// and the emitted-method table behind dynamic `instanceof` is built once, not once per class.
    #[test]
    fn class_scans_run_once_per_module() {
        let (few_classes, few_keys) = scans(&program(3));
        let (many_classes, many_keys) = scans(&program(24));
        assert_eq!(few_classes, 1, "the referenced-class set is computed once");
        assert_eq!(many_classes, 1);
        assert_eq!(few_keys, many_keys, "key-table builds must not grow with the class count");
    }

/// Builds a program with `classes` classes, static properties, and a dynamic `instanceof`.
pub fn program(classes: usize) -> String {
    let mut source = String::from("<?php\ninterface Marker {}\n");
    for index in 0..classes {
        source.push_str(&format!(
            "class K{index} implements Marker {{ public static int $n = {index}; public function id(): int {{ return {index}; }} }}\n"
        ));
    }
    source.push_str("function probe(object $o, string $cls): bool { return $o instanceof $cls; }\n");
    source.push_str("var_dump(probe(new K0, 'Marker'), K0::$n);\n");
    source
}


// from lower_inst/builtins/eval/default_source.rs
/// Integer-min source uses only representable integer tokens when Magician parses it.
#[cfg(test)]
#[test]
fn native_default_minimum_integer_source_round_trips() {
    let module = Module::new(crate::codegen::platform::Target::parse("linux-x86_64").unwrap());
    let context = EvalNativeDefaultContext::for_class(&module, "Defaults");
    let expr = Expr::new(ExprKind::IntLiteral(i64::MIN), elephc_chopper::syntax::span::Span::dummy());
    let source = default_expression_source(&expr, &context).unwrap();
    assert_eq!(source,
        "return __elephc_default_lexical_scope('Defaults', (-9223372036854775807 - 1));");
    elephc_magician::parser::parse_fragment(source.as_bytes()).expect("exact integer expression");
}

/// The encoder and decoder agree on nested spread selectors with explicit keys.
#[cfg(test)]
#[test]
fn native_default_spread_selector_source_round_trips() {
    let tokens = elephc_chopper::syntax::lexer::tokenize(r#"<?php
class SelectedSpread {
    const ENABLED = true;
    public static function value(array $items = [10 => 'ten', ...(self::ENABLED ? [4 => 'four', 'name' => 'old'] : [parent::A]), 'name' => 'new', 'tail']): array { return $items; }
}
"#).unwrap();
    let program = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
    let checked = elephc_types::check(&program).unwrap();
    let module = Module::new(crate::codegen::platform::Target::parse("linux-x86_64").unwrap());
    let context = EvalNativeDefaultContext::for_class(&module, "SelectedSpread");
    let default = checked.classes["SelectedSpread"].static_methods["value"].defaults[0].as_ref().unwrap();
    let source = default_expression_source(default, &context).unwrap();
    let parsed = elephc_magician::parser::parse_fragment(source.as_bytes())
        .unwrap_or_else(|error| panic!("{source}: {error:?}"));
    assert!(!source.contains("__elephc_default_array_spread(..."), "{source}: {parsed:?}");
}
