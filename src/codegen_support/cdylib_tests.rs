#![allow(unused_imports, dead_code)]

mod tests {
    use crate::codegen_support::cdylib::*;
use elephc_core::exports::{ExportedFunction, ELEPHC_ABI_VERSION};
use crate::codegen_support::cdylib::LAST_ERROR_BUFFER;
use crate::codegen_support::cdylib::{apm, boundary};
use elephc_abi::emit::Emitter;
use elephc_chopper::syntax::parser::ast::Stmt;
use elephc_core::data_section::DataSection;
use elephc_core::platform::{Arch, Platform, Target};
    use crate::codegen_support::platform::AppleVariant;
    use crate::span::Span;
    use crate::types::{FunctionSig, PhpType};

    /// AArch64 host callbacks inspect C int results through w0 on every native host target.
    #[test]
    fn phpext_c_int_status_checks_use_w0_on_aarch64_hosts() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
        ] {
            let mut callback = Emitter::new_cdylib(target);
            emit_host_callback_check(&mut callback, "L_callback_done");
            let callback_asm = callback.output();
            assert!(callback_asm.contains("cbz w0, L_callback_done"), "{target:?}: {callback_asm}");
            assert!(!callback_asm.contains("cbz x0, L_callback_done"), "{target:?}: {callback_asm}");

            let mut thunk = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_phpext_exports(&mut thunk, &mut data, target, &[&export], false, None);
            let thunk_asm = thunk.output();
            assert!(thunk_asm.contains("cbnz w0, L_roundtrip_rollback"), "{target:?}: {thunk_asm}");
            assert!(!thunk_asm.contains("cbnz x0, L_roundtrip_rollback"), "{target:?}: {thunk_asm}");
        }
    }

    /// Guarded host callbacks publish the distinct PHP-exception status on every host target.
    #[test]
    fn phpext_host_callback_escapes_keep_their_boundary_status() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            emit_host_callback_check(&mut emitter, "L_callback_done");
            let asm = emitter.output();
            let expected = if target.arch == Arch::AArch64 {
                "mov x10, #2"
            } else {
                "mov QWORD PTR [r11], 2"
            };
            assert!(asm.contains(expected), "{target:?}: {asm}");
        }
    }

    /// Hosted exception thunks copy each native previous link before releasing its owner.
    #[test]
    fn phpext_exception_thunks_copy_native_previous_chains_on_every_host_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_phpext_exports(&mut emitter, &mut data, target, &[&export], false, None);
            let asm = emitter.output();
            let continuation = target.extern_symbol("elephc_php_exception_previous");
            assert!(asm.contains(&continuation), "{target:?}: {asm}");
            let walk = asm.find("__rt_throwable_previous").unwrap();
            let copy = asm.find(&continuation).unwrap();
            let release = asm[copy..].find("__rt_decref_any").map(|offset| copy + offset).unwrap();
            assert!(walk < copy && copy < release, "{target:?}: {asm}");
            assert!(asm.contains("_elephc_phpext_replacement_owner_count"), "{target:?}: {asm}");
            assert!(asm.contains("_elephc_phpext_replacement_owner_base"), "{target:?}: {asm}");
            assert!(asm.contains("_elephc_phpext_replacement_owners"), "{target:?}: {asm}");
            assert!(asm.contains("L_roundtrip_release_replacement_owner"), "{target:?}: {asm}");
        }
    }

    /// Wide AArch64 exports load the frame base before the global count reuses x9.
    #[test]
    fn phpext_wide_aarch64_thunks_preserve_replacement_release_count() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = wide_integer_export();
            emit_phpext_exports(&mut emitter, &mut data, target, &[&export], false, None);
            let asm = emitter.output();
            let release = asm.find("L_wide_release_replacement_owner:").unwrap();
            let compare = asm[release..].find("cmp x9, x10").unwrap() + release;
            let setup = &asm[release..compare];
            let base = setup.find("sub x9, x29, #256").unwrap();
            let count = setup.find(PHPEXT_REPLACEMENT_OWNER_COUNT).unwrap();
            assert!(base < count, "{target:?}: {asm}");
        }
    }

    /// Nested entries read their linked runtime's actual arena bound on every library target.
    #[test]
    fn nested_boundary_reads_linked_concat_capacity_on_all_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            boundary::emit_enter_boundary(&mut emitter, 8, "arena_test");
            let asm = emitter.output();
            assert!(asm.contains("_concat_capacity"), "{target:?}: {asm}");
            assert!(!asm.contains("65536"), "nested entry must not bake in the old bound: {asm}");
            for (heap, capacity) in [(16_384, 65_536), (524_288, 524_288), (1usize << 31, 1usize << 30)] {
                let data = crate::codegen_support::runtime::emit_runtime_data_fixed(
                    heap, target, crate::codegen::compile_php_version(),
                    crate::codegen_support::RuntimeFeatures::all(),
                );
                assert!(data.contains(&format!("_concat_capacity:\n    .quad {capacity}\n")),
                    "{target:?}: heap size {heap} must publish capacity {capacity}");
            }
        }
    }

    /// Builds one single-string-input owned-result export fixture.
    fn string_export() -> ExportedFunction {
        let source_sig = FunctionSig {
            params: vec![("input".to_string(), PhpType::Str)],
            param_type_exprs: vec![None],
            param_attributes: vec![Vec::new()],
            defaults: vec![None],
            return_type: PhpType::Str,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false],
            declared_params: vec![true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        ExportedFunction {
            name: "roundtrip".to_string(),
            c_name: "roundtrip".to_string(),
            source_sig: source_sig.clone(),
            internal_sig: source_sig,
            span: Span::dummy(),
            php_void_return: false,
        }
    }

    /// Builds an export whose replacement-owner base lies beyond AArch64's unscaled range.
    fn wide_integer_export() -> ExportedFunction {
        let params = (0..25)
            .map(|index| (format!("value{index}"), PhpType::Int))
            .collect::<Vec<_>>();
        let source_sig = FunctionSig {
            params,
            param_type_exprs: vec![None; 25],
            param_attributes: vec![Vec::new(); 25],
            defaults: vec![None; 25],
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false; 25],
            declared_params: vec![true; 25],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        ExportedFunction {
            name: "wide".to_string(),
            c_name: "wide".to_string(),
            source_sig: source_sig.clone(),
            internal_sig: source_sig,
            span: Span::dummy(),
            php_void_return: false,
        }
    }

    /// Adds the generated physical collector used when unrelated eval or backtrace code exists.
    fn add_internal_collector(export: &mut ExportedFunction) {
        export.internal_sig.params.push((
            crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
            PhpType::Array(Box::new(PhpType::Mixed)),
        ));
        export.internal_sig.param_type_exprs.push(None);
        export.internal_sig.param_attributes.push(Vec::new());
        export.internal_sig.defaults.push(None);
        export.internal_sig.ref_params.push(false);
        export.internal_sig.declared_params.push(false);
        export.internal_sig.variadic = Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string());
    }

    /// Emits an AArch64 boundary with setjmp, owned copy, and lifecycle exports.
    #[test]
    fn emits_aarch64_owned_string_boundary() {
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let mut emitter = Emitter::new_cdylib(target);
        let mut data = DataSection::new();
        let export = string_export();
        emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
        let asm = emitter.output();
        assert!(asm.contains("_roundtrip:"));
        assert!(asm.contains("bl __setjmp"));
        assert!(asm.contains("bl __rt_heap_alloc"));
        assert!(asm.contains("add x9, x9, #1"));
        assert!(asm.contains("sub x9, x9, #1"));
        assert!(asm.contains("_elephc_abi_version:"));
        assert!(asm.contains("bl __rt_stack_limit_init"));
        let saved_host_args = asm.find("stur x3, [x29, #-32]").unwrap();
        let lazy_init = asm.find("bl __rt_stack_limit_init").unwrap();
        let boundary_push = asm.find("bl __setjmp").unwrap();
        assert!(
            saved_host_args < lazy_init && lazy_init < boundary_push,
            "lazy stack init must follow host-argument preservation and precede boundary entry:\n{asm}"
        );
        assert!(data.emit(target).contains(LAST_ERROR_BUFFER));
    }

    /// Pins the ABI-v3 Darwin boundary to real iOS device and Simulator targets,
    /// including the persisted cache key and Mach-O linker platform token.
    #[test]
    fn emits_ios_aarch64_v3_boundary_with_distinct_target_identity() {
        for (variant, cache_key, macho_platform) in [
            (AppleVariant::IOS, "ios-arm64", "ios"),
            (
                AppleVariant::IOSSimulator,
                "ios-sim-arm64",
                "ios-simulator",
            ),
        ] {
            let target = Target::new_apple(Arch::AArch64, variant);
            assert_eq!(target.as_str(), cache_key);
            assert_eq!(target.apple_platform_name(), macho_platform);

            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
            let asm = emitter.output();

            assert!(
                asm.contains(".globl _roundtrip\n_roundtrip:"),
                "{cache_key}: missing public Darwin export"
            );
            assert!(
                asm.contains("stur x2, [x29, #-24]")
                    && asm.contains("stur x3, [x29, #-32]"),
                "{cache_key}: missing ABI-v3 output-address preservation:\n{asm}"
            );
            assert!(asm.contains("_elephc_abi_version:"));
            assert!(asm.contains(&format!("mov w0, #{ELEPHC_ABI_VERSION}")));
            assert!(data.emit(target).contains(LAST_ERROR_BUFFER));
        }
    }

    /// Lifecycle initialization preserves linkage and aligns helper calls on every target.
    #[test]
    fn cdylib_init_preserves_the_host_frame_on_all_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
            let asm = emitter.output();
            let init_label = format!("{}:", target.extern_symbol("elephc_init"));
            let shutdown_label = format!("{}:", target.extern_symbol("elephc_shutdown"));
            let init_start = asm.find(&init_label).unwrap();
            let init_end = asm[init_start..].find(&shutdown_label).unwrap() + init_start;
            let init = &asm[init_start..init_end];
            let (save, call, restore) = match target.arch {
                Arch::AArch64 => ("stp x29, x30, [sp, #0]", "bl __rt_stack_limit_init", "ldp x29, x30, [x9]"),
                Arch::X86_64 => ("push rbp", "call __rt_stack_limit_init", "leave"),
            };
            let save = init.find(save).unwrap();
            let call = init.find(call).unwrap();
            let restore = init.find(restore).unwrap();
            assert!(
                save < call && call < restore,
                "{target:?} did not preserve the native frame around initialization:\n{init}"
            );
        }
    }

    /// Emits an x86_64 boundary with the System V status/out-parameter shape.
    #[test]
    fn emits_x86_64_owned_string_boundary() {
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let mut emitter = Emitter::new_cdylib(target);
        let mut data = DataSection::new();
        let export = string_export();
        emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
        let asm = emitter.output();
        assert!(asm.contains("roundtrip:"));
        assert!(asm.contains("call _setjmp"));
        assert!(asm.contains("call __rt_heap_alloc"));
        assert!(asm.contains("add r10, 1"));
        assert!(asm.contains("sub r10, 1"));
        assert!(asm.contains("elephc_free:"));
        assert!(asm.contains("call __rt_stack_limit_init"));
        let saved_host_args = asm.find("mov QWORD PTR [rbp - 32], rcx").unwrap();
        let lazy_init = asm.find("call __rt_stack_limit_init").unwrap();
        let boundary_push = asm.find("call _setjmp").unwrap();
        assert!(
            saved_host_args < lazy_init && lazy_init < boundary_push,
            "lazy stack init must follow host-argument preservation and precede boundary entry:\n{asm}"
        );
    }

    /// Every target saves owned-string host arguments before stack/configuration startup
    /// and installs the PHP exception handler only after the non-unwinding initializer.
    #[test]
    fn preserves_owned_string_host_arguments_across_lazy_stack_init_for_all_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false,
                Some("__rt_mbstring_startup_status"), None);
            let asm = emitter.output();
            let lazy_init = asm.find("__rt_stack_limit_init").unwrap();
            let configure = asm.find("__rt_mbstring_startup_status").unwrap();
            let call = if target.arch == Arch::AArch64 { "bl" } else { "call" };
            let handler = asm.find(&format!("{call} {}", target.extern_symbol("_setjmp"))).unwrap();
            assert!(lazy_init < configure && configure < handler,
                "{target:?} must initialize before installing the PHP handler:\n{asm}");
            let first_output_load = match target.arch {
                Arch::AArch64 => asm[lazy_init..].find("ldur x9, [x29, #-24]").unwrap() + lazy_init,
                Arch::X86_64 => {
                    asm[lazy_init..]
                        .find("mov r10, QWORD PTR [rbp - 24]")
                        .unwrap()
                        + lazy_init
                }
            };
            let saved_arguments = match target.arch {
                Arch::AArch64 => [
                    "stur x0, [x29, #-8]",
                    "stur x1, [x29, #-16]",
                    "stur x2, [x29, #-24]",
                    "stur x3, [x29, #-32]",
                ],
                Arch::X86_64 => [
                    "mov QWORD PTR [rbp - 8], rdi",
                    "mov QWORD PTR [rbp - 16], rsi",
                    "mov QWORD PTR [rbp - 24], rdx",
                    "mov QWORD PTR [rbp - 32], rcx",
                ],
            };
            for saved_argument in saved_arguments {
                let saved = asm.find(saved_argument).unwrap();
                assert!(
                    saved < lazy_init,
                    "{target:?} did not preserve `{saved_argument}` before lazy initialization:\n{asm}"
                );
            }
            assert!(
                lazy_init < first_output_load,
                "{target:?} loaded an output address before lazy initialization completed:\n{asm}"
            );
        }
    }

    /// Synthesizes and owns the hidden collector without adding a host parameter on any target.
    #[test]
    fn emits_internal_hidden_collector_for_all_supported_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let mut export = string_export();
            add_internal_collector(&mut export);
            emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
            let asm = emitter.output();
            let public_label = if matches!(target.platform, Platform::MacOS) {
                "_roundtrip:"
            } else {
                "roundtrip:"
            };
            let boundary = &asm[asm.find(public_label).unwrap()..];
            let setjmp = boundary.find("setjmp").unwrap();
            let allocate = boundary.find("__rt_array_new").unwrap();
            let publish = boundary.find("__rt_cleanup_call_operand_owner").unwrap();
            let call_body = boundary.find("_fn_roundtrip").unwrap();
            let detach = boundary[call_body..]
                .find("_exc_call_frame_top")
                .map(|offset| offset + call_body)
                .unwrap();
            let release = boundary[call_body..]
                .find("__rt_decref_any")
                .map(|offset| offset + call_body)
                .unwrap();

            assert!(setjmp < allocate && allocate < publish && publish < call_body);
            assert!(call_body < detach && detach < release);
            assert_eq!(boundary.matches("__rt_array_new").count(), 1);
            match target.arch {
                Arch::AArch64 => {
                    assert!(boundary.contains("stur x0, [x29, #-8]"));
                    assert!(boundary.contains("stur x1, [x29, #-16]"));
                    assert!(!boundary.contains("stur x4, [x29"));
                }
                Arch::X86_64 => {
                    assert!(boundary.contains("mov QWORD PTR [rbp - 8], rdi"));
                    assert!(boundary.contains("mov QWORD PTR [rbp - 16], rsi"));
                    assert!(!boundary.contains("mov QWORD PTR [rbp - 40], r8"));
                }
            }
        }
    }

    /// Under `--with-apm` the public symbol counts the call around the
    /// renamed wrapper on every target; `elephc_init` starts monitoring and
    /// `elephc_shutdown` sends the last counts.
    #[test]
    fn apm_exports_count_calls_around_the_wrapper_on_all_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_cdylib_exports(
                &mut emitter,
                &mut data,
                target,
                &[&export],
                false,
                None,
                Some(LibraryApm { collector: true, rules: false }),
            );
            let asm = emitter.output();
            let public = format!("{}:", target.extern_symbol(&export.c_name));
            let inner = target.extern_symbol(&format!("{}{}", apm::INNER_PREFIX, export.c_name));
            let body = &asm[asm.find(&public).expect("the public symbol")..];
            let begin = body.find(&target.extern_symbol("elephc_probe_txn_begin")).expect("opens the transaction");
            let call = body.find(&inner).expect("calls the wrapper");
            let end = body.find(&target.extern_symbol("elephc_probe_txn_end")).expect("closes the transaction");
            assert!(begin < call && call < end, "{target:?}: begin, wrapper, end:\n{body}");
            assert!(asm.contains(&format!("{inner}:")), "{target:?}: the wrapper keeps its body under its new name");
            assert!(asm.contains(&target.extern_symbol("elephc_probe_apm_init")), "{target:?}: elephc_init starts it");
            // With counting on at once: a library has no `--apm` to pass (review).
            let init = &asm[asm.find(&format!("{}:", target.extern_symbol("elephc_init"))).unwrap()..];
            let call = init.find(&target.extern_symbol("elephc_probe_apm_init")).unwrap();
            let enable = match target.arch {
                Arch::AArch64 => "mov x2, #1",
                Arch::X86_64 => "mov rdx, 1",
            };
            assert!(init[..call].contains(enable), "{target:?}: elephc_init enables counting:\n{}", &init[..call]);
            assert!(asm.contains(&target.extern_symbol("elephc_probe_apm_shutdown")), "{target:?}: elephc_shutdown sends and stops the sending thread");
        }
    }

    /// Without `--with-apm` the export is the wrapper itself, as before.
    #[test]
    fn exports_without_apm_have_no_trampoline() {
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let mut emitter = Emitter::new_cdylib(target);
        let mut data = DataSection::new();
        let export = string_export();
        emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
        let asm = emitter.output();
        assert!(!asm.contains(apm::INNER_PREFIX) && !asm.contains("elephc_probe_txn_begin"));
    }

}
