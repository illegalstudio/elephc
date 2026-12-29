//! Purpose:
//! Checks the complete host register contract around generated web handlers.
//!
//! Called from:
//! - `cargo test --lib` through `crate::codegen::frame`.
//!
//! Key details:
//! - Every target and both register-allocation modes must preserve host state.
//! - Request reset can call runtime helpers before the PHP body starts.

use super::*;
use crate::codegen::{generate_user_asm_from_ir_with_options, Emit, Instrumentation, WebIsolation};
use crate::ir::{Builder, IrType};

/// Host registers are saved before reset and restored after cleanup on every target.
#[test]
fn web_handler_preserves_complete_host_abi_before_request_reset() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        for regalloc in [false, true] {
            let mut module = Module::new(target);
            let mut main = Function::new("main".into(), IrType::Void, PhpType::Void);
            main.flags.is_main = true;
            {
                let mut builder = Builder::new(&mut main);
                let entry = builder.create_named_block("entry", Vec::new());
                builder.set_entry(entry);
                builder.position_at_end(entry);
                builder.terminate(Terminator::Return { value: None });
            }
            module.add_function(main);
            let asm = generate_user_asm_from_ir_with_options(
                &module, false, false, Instrumentation::Off, false, false, false,
                Emit::Executable, &HashMap::new(), regalloc, true, WebIsolation::Pool,
                true, // emit_source_markers
            ).unwrap();
            let handler = asm.split_once("_elephc_web_handler:\n").unwrap().1;
            let (before_reset, after_reset) = handler.split_once("__rt_web_reset").unwrap();
            let before_return = after_reset.lines().take_while(|line| line.trim() != "ret")
                .collect::<Vec<_>>().join("\n");
            let registers: &[&str] = match target.arch {
                Arch::X86_64 => &["rbx", "r12", "r13", "r14", "r15"],
                Arch::AArch64 => &["x19", "x20", "x21", "x22", "x23", "x24", "x25",
                    "x26", "x27", "x28", "d8", "d9", "d10", "d11", "d12", "d13", "d14", "d15"],
            };
            for register in registers {
                let (saved, restored) = match target.arch {
                    Arch::X86_64 => (format!("], {register}"), format!("mov {register}, QWORD PTR")),
                    Arch::AArch64 => (format!("stur {register},"), format!("ldur {register},")),
                };
                assert!(before_reset.contains(&saved), "{name}, regalloc={regalloc}: missing {register} save before reset:\n{handler}");
                assert!(before_return.contains(&restored), "{name}, regalloc={regalloc}: missing {register} restore before return:\n{handler}");
            }
        }
    }
}

/// The request lifecycle releases the startup `assert.callback` binding `{main}` makes for each
/// request before the heap arena that holds it is reset: at the end of the request and in the
/// next request's reset. Freeing it after the reset would free whatever the arena handed out
/// at the same address.
#[test]
fn web_request_releases_the_startup_assert_callback_before_the_arena_reset() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut module = Module::new(target);
        let mut main = Function::new("main".into(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let asm = generate_user_asm_from_ir_with_options(
            &module, false, false, Instrumentation::Off, false, false, false,
            Emit::Executable, &HashMap::new(), false, true, WebIsolation::Pool,
            true, // emit_source_markers
        ).unwrap();
        let reset = asm.split_once("__rt_web_reset:\n").unwrap().1;
        let (before_arena, _) = reset
            .split_once("reset the PHP heap arena")
            .unwrap_or_else(|| panic!("{name}: no heap arena reset in __rt_web_reset:\n{reset}"));
        assert!(
            before_arena.contains("__rt_assert_callback_release_startup"),
            "{name}: the startup assert.callback binding must go before the arena reset:\n{before_arena}"
        );
        let handler = asm.split_once("_elephc_web_handler:\n").unwrap().1;
        let handler = handler.lines().take_while(|line| line.trim() != "ret").collect::<Vec<_>>().join("\n");
        let request_end = handler.rsplit_once("__rt_assert_reset").map(|(_, rest)| rest).unwrap_or("");
        assert!(
            request_end.contains("__rt_assert_callback_release_startup"),
            "{name}: the request end must release the startup assert.callback binding:\n{handler}"
        );
    }
}

/// The request end collects cycles after the main-local cleanup's resume point (so after the
/// eval context cleanup that follows it) and before the output flush, with no condition that
/// could skip it. The epilogue first clears the collector's in-flight flags (an `exit()` in a
/// body collection unwinds to the catch-all with them set), and every `exit()` landing clears
/// them too. A main-local destructor's exit turns destruction off (php marks every object
/// destructed) and resumes before the roots release, so statics and globals are still released
/// (their streams closed) without destructors; a cycle destructor's exit is handled inside the
/// protected collection routine.
#[test]
fn web_request_end_collection_follows_eval_cleanup_and_exit_clears_the_collector() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut module = Module::new(target);
        let mut main = Function::new("main".into(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let asm = generate_user_asm_from_ir_with_options(
            &module, false, false, Instrumentation::Off, false, false, false,
            Emit::Executable, &HashMap::new(), false, true, WebIsolation::Pool, false,
        ).unwrap();
        let handler = asm.split_once("_elephc_web_handler:\n").unwrap().1;
        let position = |needle: &str| handler.find(needle)
            .unwrap_or_else(|| panic!("{name}: missing {needle} in the handler"));
        let cleanup_resume = position(&format!("{WEB_CLEANUP_RESUME_LABEL}:"));
        let collect = position(crate::codegen::web::WEB_COLLECT_CYCLES_LABEL);
        let flush = position("__rt_ob_flush_all");
        assert!(cleanup_resume < collect && collect < flush, "{name}");
        let epilogue_start = position("web handler epilogue + ret");
        for flag in crate::codegen_support::runtime::GC_IN_FLIGHT_FLAGS {
            let clear = handler[epilogue_start..].find(flag)
                .unwrap_or_else(|| panic!("{name}: the epilogue must clear {flag}")) + epilogue_start;
            assert!(clear < cleanup_resume, "{name}: {flag} clears before the request-end destructors");
        }
        assert!(!handler[cleanup_resume..collect].contains(DESTRUCTORS_OFF), "{name}: the request-end collection always runs");
        let landing = handler.split_once(&format!("{WEB_EXIT_LANDING_LABEL}:")).unwrap().1;
        let (generic, phased) = landing.split_once(&format!("{WEB_SHUTDOWN_LANDING_LABEL}:")).unwrap();
        for flag in crate::codegen_support::runtime::GC_IN_FLIGHT_FLAGS {
            assert!(generic.contains(flag), "{name}: every exit landing must clear {flag}");
        }
        let stop = phased.split_once(&format!("{WEB_CLEANUP_STOP_LABEL}:")).unwrap().1;
        let off = stop.find(DESTRUCTORS_OFF).expect("a main-local destructor's exit ends destruction");
        let resume = stop.find(WEB_CLEANUP_RESUME_LABEL).expect("then resumes the request end");
        assert!(off < resume, "{name}");
        assert!(!stop[..resume].contains("__rt_web_forget_roots"), "{name}: the roots are released, not forgotten");
        let release = position("__rt_web_release_roots");
        assert!(cleanup_resume < release, "{name}: the stop resumes before the roots release");
    }
}

/// A handler that frees an eval context keeps `_web_shutdown_phase` at that context's eval phase
/// across its free, so an `exit()` from a destructor it runs lands in a stub that turns
/// destruction off and resumes right after that free (with the next context), before the
/// request-end collection and the output flush; after each free the epilogue takes an exit an
/// eval destructor parked and answers one the eval runtime contained. The prologue installs the stub an
/// eval destructor's `exit()` (status three) tail-calls, which raises the request-ending unwind.
#[test]
fn web_eval_context_cleanup_exit_resumes_before_the_collection() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut module = Module::new(target);
        module.required_runtime_features.eval_bridge = true;
        module.web = true;
        let mut main = Function::new("main".into(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        main.add_local(Some("__eval_ctx".into()), IrType::I64, PhpType::Int, LocalKind::EvalContext);
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let asm = generate_user_asm_from_ir_with_options(
            &module, false, false, Instrumentation::Off, false, false, false,
            Emit::Executable, &HashMap::new(), false, true, WebIsolation::Pool, false,
        ).unwrap();
        let handler = asm.split_once("_elephc_web_handler:\n").unwrap().1;
        let position = |needle: &str| handler.find(needle)
            .unwrap_or_else(|| panic!("{name}: missing {needle} in the handler"));
        let install = position(EVAL_DESTRUCTOR_EXIT_FN);
        let cleanup_resume = position(&format!("{WEB_CLEANUP_RESUME_LABEL}:"));
        assert!(install < cleanup_resume, "{name}: the prologue installs the eval destructor exit stub");
        let free = position("__elephc_eval_context_free");
        let eval_resume = position(&format!("{}:", web_eval_resume_label(0)));
        let collect = position(crate::codegen::web::WEB_COLLECT_CYCLES_LABEL);
        let flush = position("__rt_ob_flush_all");
        assert!(cleanup_resume < free && free < eval_resume && eval_resume < collect && collect < flush, "{name}");
        let phases = &handler[cleanup_resume..free];
        assert!(phases.contains("_web_shutdown_phase"), "{name}: the eval phase is set across the cleanup");
        let answer = &handler[eval_resume..collect];
        let parked = answer.find("__elephc_eval_take_pending_exit")
            .unwrap_or_else(|| panic!("{name}: an exit a destructor parked is taken after the free"));
        let in_flight = answer.find("elephc_web_exit_pending").expect("and an exit in flight answered");
        assert!(parked < in_flight && answer.contains("elephc_web_handle_uncaught_exception"),
            "{name}: an exit the eval runtime contained is answered before the collection");
        assert!(answer.contains(DESTRUCTORS_OFF), "{name}: and ends destruction");
        let begin = position("__elephc_eval_request_begin");
        assert!(begin < cleanup_resume, "{name}: the prologue forgets an earlier request's parked exit");
        let landing = handler.split_once(&format!("{}:", web_eval_landing_label(0)))
            .unwrap_or_else(|| panic!("{name}: missing the eval landing")).1;
        let off = landing.find(DESTRUCTORS_OFF).expect("the eval landing ends destruction");
        let resume = landing.find(&web_eval_resume_label(0)).expect("then resumes after that context's free");
        assert!(off < resume, "{name}");
        let stub = handler.split_once(&format!("{WEB_EVAL_DESTRUCTOR_EXIT_LABEL}:"))
            .unwrap_or_else(|| panic!("{name}: missing the eval destructor exit stub")).1;
        assert!(stub.contains("elephc_web_exit_begin"), "{name}: the stub raises the request-ending unwind");
    }
}
