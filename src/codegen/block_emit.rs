//! Purpose:
//! Walks EIR basic blocks in function order and delegates instruction/terminator lowering.
//! Owns native function, method, generator, and program-entry setup.
//!
//! Called from:
//! - `crate::codegen::generate_user_asm_from_ir()`.
//!
//! Key details:
//! - PHP source ranges end before separately emitted cleanup helpers; generator
//!   constructors are synthetic, while their bodies carry PHP debug locations.
//! - Physical source paths are announced once with `@file`; `@fn`/`@src`
//!   carry the source id so DWARF and source maps keep included files distinct.
//! - The main prologue initializes supported static-property storage before
//!   user blocks run.
//! - Executable and library PHP frames publish local cleanup activations so a throw
//!   releases abandoned frame owners before control reaches the surviving catch.
use std::fmt::Write as _;

use crate::codegen::abi;
use crate::codegen::data_section::DataSection;
use crate::codegen_support::data_section::DataWord;
use crate::codegen::emit::Emitter;
use crate::codegen::emit_fiber_wrapper;
use crate::codegen::platform::Arch;
use crate::codegen::Emit;
use crate::codegen::WebIsolation;
use crate::codegen::UNINITIALIZED_TYPED_PROPERTY_SENTINEL;
use crate::codegen_support::DeferredFiberWrapper;
use crate::debug_projection::{debug_info_method, debug_projection, DebugProjectionValue};
use crate::ir::{BasicBlock, Function, InstId, LocalKind, LocalSlotId, Module};
use crate::names::{
    function_epilogue_symbol, function_symbol, method_symbol, php_symbol_key,
    static_method_symbol, static_property_symbol,
};
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

use super::block_layout;
use super::debug_sites;
use super::context::FunctionContext;
use super::machine_peephole;
use super::fibers;
use super::frame;
use super::function_variants;
use super::literal_defaults::{
    emit_array_literal_default_to_result, emit_assoc_array_literal_default_to_result,
    emit_boxed_bool_literal_to_result, emit_boxed_float_literal_to_result,
    emit_boxed_int_literal_to_result, emit_boxed_null_literal_to_result,
    emit_boxed_string_literal_default_to_result, emit_empty_assoc_array_literal_to_result,
    emit_string_literal_default_to_result, emit_tagged_int_literal_to_result,
    emit_tagged_null_literal_to_result, literal_default_value, LiteralDefaultValue,
};
use super::lower_inst;
use super::lower_term;
use super::shared_state::SharedCodegenState;
use super::{CodegenIrError, Result};

/// The hosted-extension engine's process-exit routine (RSHUTDOWN, then MSHUTDOWN), called by
/// every exit sequence of a program that declares it.
const HOSTED_EXIT_HOOK: &str = "elephc_php_ext_exit_hook";

/// The exit hook of a program that both hosts PHP extensions and sends its
/// transaction counts: runs the one, then the other (`emit_chained_exit_hooks`).
const CHAINED_EXIT_HOOKS: &str = "__rt_exit_hooks";

/// Emits `__rt_exit_hooks`: the hosted extensions' shutdown, then the APM
/// flush, each told the exit status the exit sequence passes in the first
/// argument register. That register's caller-saved, so the status is kept in a
/// callee-saved one, itself saved and restored: exit sequences stash the code
/// they exit with there.
fn emit_chained_exit_hooks(emitter: &mut Emitter, hosted: &str, flush: &str) {
    emitter.blank();
    emitter.comment("--- runtime: exit_hooks (hosted extensions, then the apm flush) ---");
    emitter.label_global(CHAINED_EXIT_HOOKS);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-32]!");                   // save frame pointer and return address
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
            emitter.instruction("str x19, [sp, #16]");                          // keep the caller's x19: exit sequences stash their code there
            emitter.instruction("mov x19, x0");                                 // keep the exit status across the first hook
            emitter.instruction(&format!("bl {hosted}"));                       // shut the hosted PHP extensions down
            emitter.instruction("mov x0, x19");                                 // the apm flush is told the exit status
            emitter.instruction(&format!("bl {flush}"));                        // count what the exit leaves open and send the last counts
            emitter.instruction("mov x0, x19");                                 // hand the status back as the hooks found it
            emitter.instruction("ldr x19, [sp, #16]");                          // restore the caller's x19
            emitter.instruction("ldp x29, x30, [sp], #32");                     // restore frame pointer and return address
            emitter.instruction("ret");                                         // back to the exit sequence
        }
        Arch::X86_64 => {
            emitter.instruction("push rbx");                                    // keep the caller's rbx and realign the stack for the calls
            emitter.instruction("mov ebx, edi");                                // keep the exit status across the first hook
            emitter.instruction(&format!("call {hosted}"));                     // shut the hosted PHP extensions down
            emitter.instruction("mov edi, ebx");                                // the apm flush is told the exit status
            emitter.instruction(&format!("call {flush}"));                      // count what the exit leaves open and send the last counts
            emitter.instruction("mov edi, ebx");                                // hand the status back as the hooks found it
            emitter.instruction("pop rbx");                                     // restore the caller's rbx
            emitter.instruction("ret");                                         // back to the exit sequence
        }
    }
}

/// The hosted-extension engine's request shutdown (RSHUTDOWN), called by the `--web` reset after
/// the previous request's destructors and before its hosting tables are released.
pub(super) const HOSTED_REQUEST_SHUTDOWN: &str = "elephc_php_ext_request_shutdown";
/// The hosted-extension engine's request startup (RINIT), called at the start of every `--web`
/// request once the reset is done.
pub(super) const HOSTED_REQUEST_STARTUP: &str = "elephc_php_ext_request_startup";

/// Returns whether the program calls into a hosted PHP extension: reachability keeps an
/// `elephc_php_ext_*` engine extern only when a call that reaches the engine survives. The
/// lifecycle routines themselves are never called from PHP, so their own declarations are pruned.
pub(super) fn module_hosts_php_ext(module: &Module) -> bool {
    module
        .extern_decls
        .iter()
        .any(|decl| decl.name.trim_start_matches('\\').starts_with("elephc_php_ext_"))
}


/// Emits EIR bodies and the process entry, retaining shared state for deferred helper emission.
///
/// `web` restructures the entry point: the top-level body is emitted as the
/// C-callable `_elephc_web_handler` and the real entry becomes a stub that calls
/// the bridge entry selected by `web_isolation`. When false the normal
/// exit-based main is emitted unchanged.
/// Emits the debugger eval hook table and its one target-specific boxing wrapper.
///
/// The debug runtime calls through this table instead of referencing Magician
/// symbols directly, so a debug binary built without `--allow-eval` never has an
/// unresolved eval dependency. The boxing wrapper gives `__rt_mixed_from_value`
/// a normal `(tag, lo, hi)` C ABI on both supported architectures.
fn emit_debug_eval_hooks(
    _module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
) {
    let target = emitter.target;
    emitter.raw(if target.arch == Arch::X86_64 {
        "    .p2align 4"
    } else {
        "    .p2align 2"
    });
    emitter.label_global("__elephc_debug_box_mixed");
    // Runtime helpers are declared with their raw assembly names; only C/staticlib
    // exports use the target's external-symbol prefix. Applying `extern_symbol`
    // here produced `___rt_mixed_from_value` on Mach-O while the runtime emitted
    // `__rt_mixed_from_value`.
    let box_mixed = "__rt_mixed_from_value";
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("b {box_mixed}"));                     // box the three ABI arguments as one Mixed cell
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, rdi");                                // first C argument = runtime value tag
            emitter.instruction("mov rdi, rsi");                                // second C argument = low payload word
            emitter.instruction("mov rsi, rdx");                                // third C argument = high payload word
            emitter.instruction(&format!("jmp {box_mixed}"));                   // box with the runtime's x86_64 mixed_from_value ABI
        }
    }
    let mut words = vec![DataWord::U64(1)];
    // C/staticlib exports (`elephc_magician`) need the target's external-symbol
    // prefix (`_` on Mach-O).
    for symbol in [
        "__elephc_eval_scope_new",
        "__elephc_eval_scope_free_v2",
        "__elephc_eval_scope_set_v2",
        "__elephc_eval_scope_get",
        "__elephc_eval_context_new_with_native_catalog",
        "__elephc_eval_context_free_v2",
        "__elephc_eval_execute",
        "__elephc_debug_eval_render",
        "__elephc_debug_eval_value_bits",
        "__elephc_eval_context_push_class_scope",
        "__elephc_eval_context_pop_class_scope",
    ] {
        words.push(DataWord::Symbol(target.extern_symbol(symbol)));
    }
    // Generated helpers and runtime routines are defined in emitted assembly
    // with their raw names; prefixing them again broke Mach-O linking.
    for symbol in [
        "__elephc_eval_register_inventory",
        "__elephc_debug_box_mixed",
        "__rt_decref_any",
    ] {
        words.push(DataWord::Symbol(symbol.to_string()));
    }
    shared.debug_eval_hooks = Some(data.add_words(words));
}

/// Emits the whole module: runtime sections, wrappers, functions and entry.
///
/// The debug hook table and target-specific boxing helper are emitted first so
/// ordinary builds never reference an eval symbol they do not link.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_module(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    gc_stats: bool,
    counters: bool,
    instrument: crate::codegen::Instrumentation,
    probe: bool,
    debug_build: bool,
    heap_debug: bool,
    requires_elephc_tls: bool,
    emit: Emit,
    regalloc_linear: bool,
    web: bool,
    web_isolation: WebIsolation,
) -> Result<SharedCodegenState> {
    let mut shared = SharedCodegenState::default();
    // A program hosting PHP extensions declares the engine's shutdown routine; every
    // process-exit sequence emitted below then runs it (RSHUTDOWN, MSHUTDOWN) after output
    // is flushed, as php-src does. Executables only: a library never exits the process.
    if emit == Emit::Executable && module_hosts_php_ext(module) {
        emitter.exit_hook = Some(emitter.target.extern_symbol(HOSTED_EXIT_HOOK));
    }
    // Folding compares isolated emissions built with diagnostics off, so it must only run when
    // the FINAL emission is diagnostics-off too (captured before `instrument` moves into the
    // shared state below).
    let diagnostics_off = !counters
        && instrument == crate::codegen::Instrumentation::Off
        && !probe
        && !heap_debug
        && !gc_stats
        // The isolated comparison builds a plain `Emitter::new(target)`; cdylib and staticlib
        // emissions render PIC operands through a different emitter configuration, so a fold
        // decided on the plain text would gate an emission it did not measure. Folding is a
        // size optimization for executables; library builds keep every body.
        && emit == Emit::Executable
        // A folded victim emits only a jump and loses its own enter hook, so a function
        // breakpoint on that instantiation would verify but never stop. Debug builds keep
        // every generic body; the class marker remains for eval's lexical scope.
        && !debug_build;
    shared.counters = counters;
    shared.instrument = instrument;
    shared.debug_build = debug_build;
    shared.debug_optimized = module.debug_optimized;
    if module.allow_eval {
        emit_debug_eval_hooks(module, emitter, data, &mut shared);
    }
    emit_source_file_markers(module, emitter, &mut shared);
    if debug_build {
        emit_debug_class_markers(module, emitter);
    }
    if debug_build {
        let flags = emitter.target.extern_symbol(debug_sites::SITE_FLAGS);
        data.add_comm(flags, debug_sites::MAX_SITES);
        debug_sites::emit_wrappers(emitter);
    }
    if probe {
        // `--with-monitoring` carries the instrumentation and the sampler,
        // which needs the symbol table; `--with-apm` alone counts
        // transactions and carries neither.
        if shared.instrument.is_on() {
            let main_symbol = if web {
                frame::WEB_HANDLER_SYMBOL
            } else {
                emitter.entry_symbol()
            };
            shared.probe_table = Some(emit_probe_symbol_table(module, data, main_symbol));
        } else {
            shared.apm_only = true;
        }
        if let Some(rules) = &module.apm_rules {
            let mut text = rules.as_bytes().to_vec();
            text.push(0);
            let symbol = emitter.target.extern_symbol(crate::codegen_support::apm_init::APM_RULES_SYMBOL);
            data.add_named_symbol(symbol, &text);
            shared.apm_rules = true;
        }
        if let Some(collector) = &module.apm_collector {
            let mut text = collector.as_bytes().to_vec();
            text.push(0);
            let symbol = emitter.target.extern_symbol(frame::APM_COLLECTOR_SYMBOL);
            data.add_named_symbol(symbol, &text);
            shared.apm_collector = true;
            // The last counts go out as the process exits through the exit
            // hook, which every exit sequence the compiler emits runs (a
            // runtime fatal that ends the process on the spot does not). A
            // program hosting PHP extensions already uses the hook for their
            // shutdown: both then run, the extensions' first, so their work
            // is counted too (review: the extensions' hook alone lost the run
            // and the last counts).
            if emit == Emit::Executable {
                let flush = emitter.target.extern_symbol("elephc_probe_apm_flush");
                match emitter.exit_hook.take() {
                    None => emitter.exit_hook = Some(flush),
                    Some(hosted) => {
                        emit_chained_exit_hooks(emitter, &hosted, &flush);
                        emitter.exit_hook = Some(CHAINED_EXIT_HOOKS.to_string());
                    }
                }
            }
        }
        if let Some(key) = module.probe_key {
            let symbol = emitter.target.extern_symbol("elephc_probe_build_key");
            data.add_named_symbol(symbol, &key);
        }
    }
    function_variants::emit_dispatchers(module, emitter, data);
    super::shared_mbstring_callable::emit(module, emitter, data, &mut shared)?;
    // Emitted before the module's own bodies so every string context that calls them is
    // lowered against helpers that already exist.
    super::shared_mixed_string::emit_shared_mixed_string_helpers(
        module,
        emitter,
        data,
        &mut shared,
        regalloc_linear,
    )?;
    super::shared_count_guard::emit_shared_count_guard(
        module,
        emitter,
        data,
        &mut shared,
        regalloc_linear,
    )?;
    super::shared_property_read::emit_helpers(module, emitter, data, &mut shared)?;
    super::shared_literal_property_read::emit_helpers(module, emitter, data, &mut shared)?;
    super::shared_literal_property_write::emit_helpers(module, emitter, data, &mut shared)?;
    // In `--web` builds the reset routine references every request superglobal.
    // If a superglobal is never read or written by user/prelude code, the symbol
    // would otherwise be missing from the object, so reserve storage up front.
    if web {
        let sg_type = crate::superglobals::superglobal_type();
        let sg_size = sg_type.codegen_repr().stack_size().max(8);
        for name in crate::superglobals::SUPERGLOBALS {
            data.add_comm(crate::names::ir_global_symbol(name), sg_size);
        }
    }
    // A folded candidate keeps its EIR function — so a caller still resolves its parameter types
    // and picks its own coercion from the original instantiation — but emits a jump to the
    // survivor's body. The map is computed from the shape-normalized assembly oracle, so only
    // bodies that lower to the same machine code are folded.
    //
    // Diagnostics modes are excluded: counters and instrumentation embed PER-NAME state into the
    // final emission that the isolated comparison (which runs with diagnostics off) cannot see,
    // so a folded victim would attribute its calls to the survivor or lose them entirely. Heap
    // debug, probes and gc stats are gated the same conservative way — folding is a size
    // optimization, and those modes exist to observe per-body behavior.
    let body_aliases = if diagnostics_off {
        generic_body_aliases(module, regalloc_linear)
    } else {
        Default::default()
    };
    for function in module
        .functions
        .iter()
        .filter(|function| !is_main(function))
    {
        if let Some(survivor) = body_aliases.get(&function.name) {
            emit_folded_body(function, survivor, emitter, &mut shared)?;
            continue;
        }
        emit_user_function(module, function, emitter, data, &mut shared, regalloc_linear)?;
    }
    for method in &module.class_methods {
        if let Some(survivor) = body_aliases.get(&method.name) {
            emit_folded_body(method, survivor, emitter, &mut shared)?;
            continue;
        }
        emit_class_method(module, method, emitter, data, &mut shared, regalloc_linear)?;
    }
    for closure in &module.closures {
        emit_user_function(module, closure, emitter, data, &mut shared, regalloc_linear)?;
    }
    emit_eir_fiber_wrappers(module, emitter);
    // Enum case materializers are plain out-of-line functions that any user body,
    // method or closure may call, so they must exist in every emit kind — including
    // `Emit::Cdylib`, which returns before the main function is emitted.
    super::enum_singletons::emit_enum_case_materializers(emitter, module, data);
    // Builders the bodies asked for (and those they ask for in turn). `main` can request
    // more, so the queue is drained again after it.
    super::lower_inst::emit_pending_reflection_class_builders(
        module,
        emitter,
        data,
        &mut shared,
        regalloc_linear,
    )?;
    if emit.is_library() {
        return Ok(shared);
    }
    let main = module
        .functions
        .iter()
        .find(|function| is_main(function))
        .ok_or_else(|| CodegenIrError::invalid_module("EIR module has no main function"))?;
    emit_main_function(
        module,
        main,
        emitter,
        data,
        &mut shared,
        gc_stats,
        heap_debug,
        requires_elephc_tls,
        regalloc_linear,
        web,
        web_isolation,
    )?;
    super::lower_inst::emit_pending_reflection_class_builders(
        module,
        emitter,
        data,
        &mut shared,
        regalloc_linear,
    )?;
    // Generate the per-request reset routine only for `--web`, and only after the
    // handler body is emitted so every function static local (including any in the
    // main body) has been recorded into `data`. The handler prologue's
    // `bl __rt_web_reset` forward-references the label emitted here.
    if super::frame::module_binds_extern_callbacks(module) {
        super::frame::emit_extern_callback_release_routine(emitter, data);
    }
    if web {
        super::web::emit_web_reset(emitter, module, data);
    }
    // The probe symbol table's terminating sentinel resolves to this label,
    // emitted after every function so it bounds the last real function's range.
    //
    // Out-of-line thunks (`Emitter::begin_out_of_line`) land AFTER it, so a sample in a descriptor
    // invoker or wrapper resolves to `<native>`, like any other compiler-generated glue. That is
    // deliberate: inline, it was charged to whichever function happened to mint the thunk first —
    // and invokers are cached by signature and shared, so a call from `g` was billed to `f`.
    // Moving this label past the thunks would be worse still: they would all be charged to the
    // last user function in the file.
    if probe {
        emitter.raw(&format!("{PROBE_TEXT_END_LABEL}:"));
    }
    Ok(shared)
}

/// Emits the static EIR Fiber wrappers needed for closure callbacks.
fn emit_eir_fiber_wrappers(module: &Module, emitter: &mut Emitter) {
    for wrapper in required_eir_fiber_wrappers(module) {
        let wrapper = DeferredFiberWrapper {
            label: wrapper.label,
            sig: wrapper.sig,
            visible_param_count: wrapper.visible_param_count,
            hidden_arg_types: wrapper.hidden_arg_types,
            retain_hidden_args_for_closure_call: false,
            use_descriptor_invoker: wrapper.use_descriptor_invoker,
        };
        emit_fiber_wrapper(emitter, &wrapper);
    }
}

/// Collects unique Fiber wrappers needed by this module.
fn required_eir_fiber_wrappers(module: &Module) -> Vec<fibers::FiberWrapper> {
    let mut wrappers = Vec::new();
    for function in all_module_functions(module) {
        for inst in &function.instructions {
            let Some(wrapper) = fibers::wrapper_for_fiber_new(module, function, inst) else {
                continue;
            };
            if wrappers
                .iter()
                .any(|existing: &fibers::FiberWrapper| existing.label == wrapper.label)
            {
                continue;
            }
            wrappers.push(wrapper);
        }
    }
    wrappers
}

/// Iterates every function-like body owned by the EIR module.
fn all_module_functions(module: &Module) -> impl Iterator<Item = &Function> {
    module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
}

/// Emits a non-main EIR function as a direct-call target.
fn emit_user_function(
    module: &Module,
    function: &Function,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    regalloc_linear: bool,
) -> Result<()> {
    let entry_label = user_function_entry_symbol(function);
    let synthetic = !function.has_source_identity() || is_property_init_thunk(function);
    let debug_function_id = emit_fn_marker(
        shared,
        emitter,
        function.display_name(),
        &entry_label,
        synthetic || function.flags.is_generator,
        function_source_id(function),
        function_kind(function),
        &function_flags(function),
        function.lexical_class.as_deref(),
    );
    if function.flags.is_generator {
        emit_generator_function(
            module,
            function,
            &entry_label,
            emitter,
            data,
            shared,
            regalloc_linear,
        )?;
        return Ok(());
    }
    let layout = frame::layout_for_function(
        function,
        emitter.target,
        regalloc_linear,
        true,
        shared.module_runtime_facts(module).backtrace && function.has_source_identity(),
    );
    let epilogue_label = user_function_epilogue_symbol(function);
    let mut ctx = FunctionContext::new(
        module,
        function,
        emitter,
        data,
        shared,
        layout,
        false,
        false,
        false,
        Some(epilogue_label),
    );
    // Source helpers keep their metadata id (so their `@local` markers stay
    // attached to the right function) but never push an activation frame.
    ctx.debug_function_id = debug_function_id
        .filter(|_| !is_debug_source_helper(&ctx.function.name))
        .map(|id| id as u32);
    emit_local_markers(&mut ctx);
    frame::emit_function_prologue_with_label(&mut ctx, &entry_label)?;
    debug_sites::emit_enter_call(&mut ctx);
    emit_blocks(&mut ctx)?;
    frame::emit_function_epilogue(&mut ctx);
    emit_endfn_marker(ctx.emitter, function.display_name());
    frame::emit_exception_cleanup_callback(&mut ctx, &entry_label);
    Ok(())
}

/// Emits a synthetic EIR function body at an explicit already-published entry label.
pub(super) fn emit_synthetic_function_with_label(
    module: &Module,
    function: &Function,
    entry_label: &str,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    regalloc_linear: bool,
) -> Result<()> {
    let layout = frame::layout_for_function(
        function,
        emitter.target,
        regalloc_linear,
        true,
        false,
    );
    let epilogue_label = format!("{}_epilogue", entry_label);
    let mut ctx = FunctionContext::new(
        module,
        function,
        emitter,
        data,
        shared,
        layout,
        false,
        false,
        false,
        Some(epilogue_label),
    );
    frame::emit_function_prologue_with_label(&mut ctx, entry_label)?;
    emit_blocks(&mut ctx)?;
    frame::emit_function_epilogue(&mut ctx);
    frame::emit_exception_cleanup_callback(&mut ctx, entry_label);
    Ok(())
}

/// Text-section label marking the end of user code, used as the probe symbol
/// table's terminating sentinel so a PC in a runtime helper or libc — past the
/// last real function — resolves to `<native>` instead of the last function.
const PROBE_TEXT_END_LABEL: &str = "_elephc_probe_text_end";

/// Builds the `--probe` symbol table in the data section: one
/// `[entry address, name pointer, name length]` triple per PHP source entry,
/// including private variants under their original source identity. Main is named `{main}`.
/// The probe sorts entries by address at dump time; a final sentinel triple uses
/// `PROBE_TEXT_END_LABEL`. Returns the
/// table's data label and its entry count for `elephc_probe_init`.
fn emit_probe_symbol_table(
    module: &Module,
    data: &mut DataSection,
    main_symbol: &str,
) -> (String, usize) {
    let mut words = Vec::new();
    let mut count = 0usize;
    let push = |data: &mut DataSection, words: &mut Vec<DataWord>, entry: String, name: &str| {
        let (name_label, name_len) = data.add_string(name.as_bytes());
        words.push(DataWord::Symbol(entry));
        words.push(DataWord::Symbol(name_label));
        words.push(DataWord::U64(name_len as u64));
    };
    for function in &module.functions {
        if !function.has_source_identity() {
            continue;
        }
        if is_main(function) {
            push(data, &mut words, main_symbol.to_string(), "{main}");
        } else {
            push(data, &mut words, user_function_entry_symbol(function), function.display_name());
        }
        count += 1;
    }
    for method in &module.class_methods {
        if method.flags.is_synthetic {
            continue;
        }
        if let Ok(entry) = class_method_entry_symbol(method) {
            push(data, &mut words, entry, &method.name);
            count += 1;
        }
    }
    for closure in &module.closures {
        if !closure.has_source_identity() {
            continue;
        }
        push(data, &mut words, user_function_entry_symbol(closure), closure.display_name());
        count += 1;
    }
    // Terminating sentinel: bounds the last real function's address range.
    push(data, &mut words, PROBE_TEXT_END_LABEL.to_string(), "<end>");
    count += 1;
    let label = data.add_words(words);
    (label, count)
}

/// Returns the assembly entry label for a user or synthetic EIR function.
fn user_function_entry_symbol(function: &Function) -> String {
    if is_property_init_thunk(function) {
        return function.name.clone();
    }
    function_symbol(&function.name)
}

/// Returns the epilogue label paired with `user_function_entry_symbol()`.
fn user_function_epilogue_symbol(function: &Function) -> String {
    if is_property_init_thunk(function) {
        return format!("{}_epilogue", function.name);
    }
    function_epilogue_symbol(&function.name)
}

/// Returns true for synthetic property-default init thunks referenced by runtime metadata.
fn is_property_init_thunk(function: &Function) -> bool {
    function.name.starts_with("_class_propinit_")
}

/// Emits a class method and gives runtime-called destructors exceptional local cleanup.
fn emit_class_method(
    module: &Module,
    function: &Function,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    regalloc_linear: bool,
) -> Result<()> {
    let entry_label = class_method_entry_symbol(function)?;
    let debug_function_id = emit_fn_marker(
        shared,
        emitter,
        function.display_name(),
        &entry_label,
        !function.has_source_identity() || function.flags.is_generator,
        function_source_id(function),
        function_kind(function),
        &function_flags(function),
        function.lexical_class.as_deref(),
    );
    if function.flags.is_generator {
        emit_generator_function(
            module,
            function,
            &entry_label,
            emitter,
            data,
            shared,
            regalloc_linear,
        )?;
        return Ok(());
    }
    let layout = frame::layout_for_function(
        function,
        emitter.target,
        regalloc_linear,
        true,
        shared.module_runtime_facts(module).backtrace && function.has_source_identity(),
    );
    let epilogue_label = format!("{}_epilogue", entry_label);
    let mut ctx = FunctionContext::new(
        module,
        function,
        emitter,
        data,
        shared,
        layout,
        false,
        false,
        false,
        Some(epilogue_label),
    );
    // Source helpers keep their metadata id (so their `@local` markers stay
    // attached to the right function) but never push an activation frame.
    ctx.debug_function_id = debug_function_id
        .filter(|_| !is_debug_source_helper(&ctx.function.name))
        .map(|id| id as u32);
    emit_local_markers(&mut ctx);
    frame::emit_function_prologue_with_label(&mut ctx, &entry_label)?;
    debug_sites::emit_enter_call(&mut ctx);
    emit_blocks(&mut ctx)?;
    frame::emit_function_epilogue(&mut ctx);
    emit_endfn_marker(ctx.emitter, function.display_name());
    frame::emit_exception_cleanup_callback(&mut ctx, &entry_label);
    Ok(())
}

/// Emits a generator as a stackful coroutine: a constructor at the public entry
/// label, the Mixed-returning body via the normal backend, and an arg-unboxing
/// callback that the fiber entry trampoline runs on the coroutine stack.
///
/// The constructor (`entry_label`) allocates a Fiber-shaped Generator object via
/// `__rt_fiber_construct`, stamping the Generator class id and the callback as
/// the coroutine entry wrapper, then returns the object. The body
/// (`<entry_label>__genbody`) is the generator's EIR function, which returns the
/// value passed to `return` (read back by `getReturn`). The callback
/// (`<entry_label>__gencb`) runs the body and parks its return value in the
/// generator's `gen_return_value` slot.
fn emit_generator_function(
    module: &Module,
    function: &Function,
    entry_label: &str,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    regalloc_linear: bool,
) -> Result<()> {
    let body_label = format!("{}__genbody", entry_label);
    let callback_label = format!("{}__gencb", entry_label);
    let param_types = generator_param_types(function);
    // Parameters (and closure captures, which arrive as call arguments) are boxed into the
    // coroutine's fixed `start_args` slots; there are only `FIBER_START_ARGS_MAX` of them.
    // Reject overflow with a clear diagnostic instead of silently writing past the slots into
    // adjacent fiber fields.
    let max_params = crate::codegen::runtime::FIBER_START_ARGS_MAX as usize;
    if param_types.len() > max_params {
        return Err(CodegenIrError::unsupported(format!(
            "generator '{}' has {} parameters including closure captures; \
             generators support at most {} because parameters are stored in the \
             coroutine's start-argument slots",
            function.name,
            param_types.len(),
            max_params
        )));
    }
    let guard_name = crate::names::generator_parameter_guard_name(&function.name);
    let guard_symbol = module.closures.iter().find(|helper| helper.name == guard_name)
        .map(|helper| function_symbol(&helper.name));
    emit_generator_constructor(emitter, entry_label, &callback_label, &param_types, guard_symbol.as_deref());
    emit_endfn_marker(emitter, &function.name);
    emit_generator_body(
        module,
        function,
        &body_label,
        emitter,
        data,
        shared,
        regalloc_linear,
    )?;
    emit_generator_callback(emitter, &callback_label, &body_label, &param_types);
    Ok(())
}

/// Returns the codegen representations of every value a generator's caller
/// forwards into the coroutine in argument registers: the visible parameters
/// plus any closure-capture parameters (closure captures are lowered as direct
/// call arguments — `call $capture data[symbol]` — so they arrive in registers
/// exactly like ordinary parameters). The constructor boxes each into the
/// generator's `start_args` slots and the callback unboxes them back into the
/// body's parameter registers.
fn generator_param_types(function: &Function) -> Vec<PhpType> {
    function
        .params
        .iter()
        .map(|param| param.php_type.codegen_repr())
        .collect()
}

/// ABI placement category for a generator parameter as it crosses the
/// box/unbox boundary between the constructor and the coroutine body.
#[derive(Clone, Copy, PartialEq)]
enum GenParamKind {
    /// One integer/pointer register (int, bool, object, array, callable, ...).
    IntLike,
    /// One floating-point register.
    Float,
    /// Two integer registers: string pointer followed by length.
    Str,
    /// Two integer registers: tagged-scalar payload followed by its runtime tag.
    TaggedScalar,
    /// An already-boxed Mixed cell pointer forwarded as-is.
    Mixed,
}

/// Classifies a parameter's codegen representation into a `GenParamKind`.
fn gen_param_kind(ty: &PhpType) -> GenParamKind {
    match ty {
        PhpType::Float => GenParamKind::Float,
        PhpType::Str => GenParamKind::Str,
        PhpType::TaggedScalar => GenParamKind::TaggedScalar,
        PhpType::Mixed | PhpType::Union(_) => GenParamKind::Mixed,
        _ => GenParamKind::IntLike,
    }
}

/// Frame-pointer-relative byte offset of the slot caching the saved
/// generator-object register. Frame slots use negative offsets from the frame
/// pointer (`[x29,#-off]` / `[rbp-off]`); offset 0 aliases the saved frame
/// pointer on x86_64, so the first usable slot starts at 16.
const GEN_SAVE_OFF: usize = 16;

/// Returns the frame-pointer-relative byte offset of the scratch slot for
/// generator parameter `idx`. Each parameter reserves a contiguous 16-byte cell
/// `[slot - 8, slot + 8)`: the primary value (pointer/scalar/float) sits at `slot`
/// and the string length / tagged tag at `slot - 8`, matching the secondary-word
/// convention of `emit_store_incoming_param` and the outgoing call helpers.
fn gen_param_slot(idx: usize) -> usize {
    32 + idx * 16
}

/// Computes the 16-byte-aligned frame size for the generator constructor/callback
/// scratch frame holding `n` parameter slots (plus the saved generator-object
/// slot and the 16-byte frame footer).
fn gen_arg_frame_size(n: usize) -> usize {
    let bytes = n * 16 + 48;
    (bytes + 15) & !15
}

/// Emits the generator constructor at `entry_label`.
///
/// Allocates the Generator coroutine object (reusing `__rt_fiber_construct` with
/// the Generator class id and `callback_label` as the coroutine entry wrapper),
/// boxes each caller-visible parameter into the generator's `start_args` slots
/// (so the values survive until the body lazily starts, owned by the generator),
/// then returns the object.
fn emit_generator_constructor(
    emitter: &mut Emitter,
    entry_label: &str,
    callback_label: &str,
    param_types: &[PhpType],
    parameter_guard: Option<&str>,
) {
    use crate::codegen::runtime::{FIBER_START_ARGS_OFFSET, FIBER_START_ARG_COUNT_OFFSET};
    let target = emitter.target;
    let n = param_types.len();
    let frame_size = gen_arg_frame_size(n);
    let gen_reg = abi::int_result_reg(emitter); // x0 / rax — also the construct result
    let gen_cache = match target.arch {
        Arch::AArch64 => "x19",
        Arch::X86_64 => "r12",
    };

    emitter.blank();
    emitter.comment(&format!("--- generator constructor {} ---", entry_label));
    emitter.label_global(entry_label);
    abi::emit_frame_prologue(emitter, frame_size);
    abi::store_at_offset(emitter, gen_cache, GEN_SAVE_OFF); // preserve the caller's callee-saved generator-object cache register

    // -- spill the incoming parameters into frame slots before __rt_fiber_construct clobbers them --
    // `emit_store_incoming_param` consumes the argument registers in ABI order and falls back to the
    // caller stack once the integer/float register budget is exhausted (e.g. a 7th integer parameter
    // on x86_64 SysV), so stack-passed parameters survive instead of being dropped. The register reads
    // must happen before the construct call; caller-stack reads are frame-pointer-relative and remain
    // valid across it.
    let mut cursor = abi::IncomingArgCursor::for_target(target, 0);
    for (idx, ty) in param_types.iter().enumerate() {
        abi::emit_store_incoming_param(
            emitter,
            &format!("arg{idx}"),
            ty,
            gen_param_slot(idx),
            false,
            &mut cursor,
        );
    }

    if let Some(guard) = parameter_guard {
        emit_generator_argument_call(emitter, guard, param_types);
    }

    // -- allocate the Generator coroutine object --
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x0, #0");                                  // no callable descriptor — the wrapper runs the compiled body
            abi::emit_load_symbol_to_reg(emitter, "x1", "_generator_class_id", 0); // x1 = runtime class id of Generator
            abi::emit_symbol_address(emitter, "x2", callback_label); // x2 = generator coroutine entry wrapper
            emitter.instruction("bl __rt_fiber_construct");                     // x0 = freshly allocated Generator coroutine object
            emitter.instruction("mov x19, x0");                                 // cache the generator object across the per-parameter boxing calls
        }
        Arch::X86_64 => {
            emitter.instruction("xor edi, edi");                                // no callable descriptor — the wrapper runs the compiled body
            abi::emit_load_symbol_to_reg(emitter, "rsi", "_generator_class_id", 0); // rsi = runtime class id of Generator
            abi::emit_symbol_address(emitter, "rdx", callback_label); // rdx = generator coroutine entry wrapper
            emitter.instruction("call __rt_fiber_construct");                   // rax = freshly allocated Generator coroutine object
            emitter.instruction("mov r12, rax");                                // cache the generator object across the per-parameter boxing calls
        }
    }

    // -- box each spilled parameter into an owned Mixed cell stored in start_args --
    for (idx, ty) in param_types.iter().enumerate() {
        let slot = gen_param_slot(idx);
        let store_off = FIBER_START_ARGS_OFFSET as usize + idx * 8;
        match gen_param_kind(ty) {
            GenParamKind::Mixed => {
                abi::load_at_offset(emitter, gen_reg, slot);
                match target.arch {
                    Arch::AArch64 => emitter.instruction("bl __rt_incref"),     // own a reference to the forwarded Mixed cell
                    Arch::X86_64 => emitter.instruction("call __rt_incref"),    // own a reference to the forwarded Mixed cell
                }
            }
            GenParamKind::Float => {
                let freg = match target.arch {
                    Arch::AArch64 => "d0",
                    Arch::X86_64 => "xmm0",
                };
                abi::load_at_offset(emitter, freg, slot);
                crate::codegen::emit_box_current_value_as_mixed(emitter, &PhpType::Float);
            }
            GenParamKind::Str => match target.arch {
                Arch::AArch64 => {
                    abi::load_at_offset(emitter, "x1", slot);
                    abi::load_at_offset(emitter, "x2", slot - 8);
                    crate::codegen::emit_box_current_value_as_mixed(emitter, &PhpType::Str);
                }
                Arch::X86_64 => {
                    abi::load_at_offset(emitter, "rax", slot);
                    abi::load_at_offset(emitter, "rdx", slot - 8);
                    crate::codegen::emit_box_current_value_as_mixed(emitter, &PhpType::Str);
                }
            },
            GenParamKind::TaggedScalar => match target.arch {
                Arch::AArch64 => {
                    abi::load_at_offset(emitter, "x0", slot);
                    abi::load_at_offset(emitter, "x1", slot - 8);
                    crate::codegen::emit_box_current_value_as_mixed(emitter, &PhpType::TaggedScalar);
                }
                Arch::X86_64 => {
                    abi::load_at_offset(emitter, "rax", slot);
                    abi::load_at_offset(emitter, "rdx", slot - 8);
                    crate::codegen::emit_box_current_value_as_mixed(emitter, &PhpType::TaggedScalar);
                }
            },
            GenParamKind::IntLike => {
                abi::load_at_offset(emitter, gen_reg, slot);
                crate::codegen::emit_box_current_value_as_mixed(emitter, ty);
            }
        }
        match target.arch {
            Arch::AArch64 => {
                emitter.instruction(                                            // store the owned Mixed cell into the generator start_args slot
                    &format!("str {}, [x19, #{}]", gen_reg, store_off)
                )
            }
            Arch::X86_64 => {
                emitter.instruction(                                            // store the owned Mixed cell into the generator start_args slot
                    &format!("mov QWORD PTR [r12 + {}], {}", store_off, gen_reg)
                )
            }
        }
    }

    // -- publish the forwarded argument count and return the Generator object --
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x9, #{}", n));                    // number of boxed start arguments forwarded to the body
            emitter.instruction(                                                // publish the start argument count
                &format!("str x9, [x19, #{}]", FIBER_START_ARG_COUNT_OFFSET)
            );
            emitter.instruction("mov x0, x19");                                 // return the Generator object to the caller
        }
        Arch::X86_64 => {
            emitter.instruction(&format!(                                       // publish the start argument count
                "mov QWORD PTR [r12 + {}], {}",
                FIBER_START_ARG_COUNT_OFFSET, n
            ));
            emitter.instruction("mov rax, r12");                                // return the Generator object to the caller
        }
    }
    abi::load_at_offset(emitter, gen_cache, GEN_SAVE_OFF); // restore the caller's callee-saved generator-object cache register
    abi::emit_frame_restore(emitter, frame_size);
    abi::emit_return(emitter);
}

/// Emits the generator body as a normal EIR function at `body_label`.
///
/// The body is the generator's EIR function, lowered with a Mixed return type so
/// `return $x` produces the value read back by `getReturn`. It runs on the
/// coroutine stack and reaches `__rt_gen_suspend` at each `yield`.
fn emit_generator_body(
    module: &Module,
    function: &Function,
    body_label: &str,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    regalloc_linear: bool,
) -> Result<()> {
    // PHP source locations belong to the body, not to the synthetic coroutine constructor.
    let debug_function_id = emit_fn_marker(
        shared,
        emitter,
        function.display_name(),
        body_label,
        !function.has_source_identity(),
        function_source_id(function),
        function_kind(function),
        &function_flags(function),
        function.lexical_class.as_deref(),
    );
    let layout = frame::layout_for_function(
        function,
        emitter.target,
        regalloc_linear,
        true,
        shared.module_runtime_facts(module).backtrace && function.has_source_identity(),
    );
    let epilogue_label = format!("{}_epilogue", body_label);
    let mut ctx = FunctionContext::new(
        module,
        function,
        emitter,
        data,
        shared,
        layout,
        false,
        false,
        false,
        Some(epilogue_label),
    );
    // Source helpers keep their metadata id (so their `@local` markers stay
    // attached to the right function) but never push an activation frame.
    ctx.debug_function_id = debug_function_id
        .filter(|_| !is_debug_source_helper(&ctx.function.name))
        .map(|id| id as u32);
    emit_local_markers(&mut ctx);
    frame::emit_function_prologue_with_label(&mut ctx, body_label)?;
    debug_sites::emit_enter_call(&mut ctx);
    emit_blocks(&mut ctx)?;
    frame::emit_function_epilogue(&mut ctx);
    emit_endfn_marker(ctx.emitter, function.display_name());
    frame::emit_exception_cleanup_callback(&mut ctx, body_label);
    Ok(())
}

/// Emits the generator coroutine entry wrapper at `callback_label`.
///
/// The fiber entry trampoline calls this wrapper on the coroutine stack with the
/// Generator object in the first argument register. The wrapper unboxes the
/// generator's `start_args` cells back into the body's parameter registers, runs
/// the body, stores the body's boxed return value into the generator's
/// `gen_return_value` slot, then returns null so the fiber transfer value does
/// not alias the parked return value.
fn emit_generator_callback(
    emitter: &mut Emitter,
    callback_label: &str,
    body_label: &str,
    param_types: &[PhpType],
) {
    use crate::codegen::runtime::generators::coro::GEN_RETURN_VALUE_OFFSET;
    use crate::codegen::runtime::FIBER_START_ARGS_OFFSET;
    let target = emitter.target;
    let n = param_types.len();
    let frame_size = gen_arg_frame_size(n);
    let gen_cache = match target.arch {
        Arch::AArch64 => "x19",
        Arch::X86_64 => "r12",
    };
    let result_reg = abi::int_result_reg(emitter); // x0 / rax

    emitter.blank();
    emitter.comment(&format!(
        "--- generator entry wrapper {} ---",
        callback_label
    ));
    emitter.label_global(callback_label);
    abi::emit_frame_prologue(emitter, frame_size);
    abi::store_at_offset(emitter, gen_cache, GEN_SAVE_OFF); // preserve the caller's callee-saved generator-object cache register
    match target.arch {
        Arch::AArch64 => emitter.instruction("mov x19, x0"),                    // x19 = Generator object passed by __rt_fiber_entry
        Arch::X86_64 => emitter.instruction("mov r12, rdi"),                    // r12 = Generator object passed by __rt_fiber_entry
    };

    // -- unbox each start_args cell into its scratch frame slot --
    for (idx, ty) in param_types.iter().enumerate() {
        let slot = gen_param_slot(idx);
        let load_off = FIBER_START_ARGS_OFFSET as usize + idx * 8;
        match target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("ldr x0, [x19, #{}]", load_off));  // load the boxed Mixed start argument
            }
            Arch::X86_64 => {
                emitter.instruction(                                            // load the boxed Mixed start argument
                    &format!("mov rax, QWORD PTR [r12 + {}]", load_off)
                );
            }
        }
        if gen_param_kind(ty) == GenParamKind::Mixed {
            abi::store_at_offset(emitter, result_reg, slot); // Mixed parameters keep their boxed cell pointer
            continue;
        }
        match target.arch {
            Arch::AArch64 => emitter.instruction("bl __rt_mixed_unbox"),        // x1 = primary payload, x2 = string length
            Arch::X86_64 => emitter.instruction("call __rt_mixed_unbox"),       // rdi = primary payload, rdx = string length
        }
        match (gen_param_kind(ty), target.arch) {
            (GenParamKind::Float, Arch::AArch64) => {
                emitter.instruction("fmov d0, x1");                             // reinterpret the unboxed float payload bits
                abi::store_at_offset(emitter, "d0", slot);
            }
            (GenParamKind::Float, Arch::X86_64) => {
                emitter.instruction("movq xmm0, rdi");                          // reinterpret the unboxed float payload bits
                abi::store_at_offset(emitter, "xmm0", slot);
            }
            (GenParamKind::Str, Arch::AArch64) => {
                abi::store_at_offset(emitter, "x1", slot);
                abi::store_at_offset(emitter, "x2", slot - 8);
            }
            (GenParamKind::Str, Arch::X86_64) => {
                abi::store_at_offset(emitter, "rdi", slot);
                abi::store_at_offset(emitter, "rdx", slot - 8);
            }
            (GenParamKind::TaggedScalar, Arch::AArch64) => {
                abi::store_at_offset(emitter, "x1", slot); // preserve the payload word
                abi::store_at_offset(emitter, "x0", slot - 8); // preserve the Mixed runtime tag
            }
            (GenParamKind::TaggedScalar, Arch::X86_64) => {
                abi::store_at_offset(emitter, "rdi", slot); // preserve the payload word
                abi::store_at_offset(emitter, "rax", slot - 8); // preserve the Mixed runtime tag
            }
            (_, Arch::AArch64) => abi::store_at_offset(emitter, "x1", slot),
            (_, Arch::X86_64) => abi::store_at_offset(emitter, "rdi", slot),
        }
    }

    // Forward spilled parameters through the same ABI used by the eager validator.
    emit_generator_argument_call(emitter, body_label, param_types);
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction(                                                // park the body return value for getReturn()
                &format!("str x0, [x19, #{}]", GEN_RETURN_VALUE_OFFSET)
            );
            emitter.instruction("mov x0, #0");                                  // hand the fiber transfer value a null so it does not alias the return
        }
        Arch::X86_64 => {
            emitter.instruction(&format!(                                       // park the body return value for getReturn()
                "mov QWORD PTR [r12 + {}], rax",
                GEN_RETURN_VALUE_OFFSET
            ));
            emitter.instruction("xor eax, eax");                                // hand the fiber transfer value a null so it does not alias the return
        }
    }
    abi::load_at_offset(emitter, gen_cache, GEN_SAVE_OFF); // restore the caller's callee-saved generator-object cache register
    abi::emit_frame_restore(emitter, frame_size);
    abi::emit_return(emitter);
}

/// Calls an EIR generator validator or body using spilled parameters and the shared target ABI.
fn emit_generator_argument_call(emitter: &mut Emitter, label: &str, param_types: &[PhpType]) {
    let target = emitter.target;
    let assignments = abi::build_outgoing_arg_assignments_for_target(target, param_types, 0);
    for (idx, ty) in param_types.iter().enumerate() {
        let slot = gen_param_slot(idx);
        match gen_param_kind(ty) {
            GenParamKind::Float => {
                let freg = match target.arch {
                    Arch::AArch64 => "d0",
                    Arch::X86_64 => "xmm0",
                };
                abi::load_at_offset(emitter, freg, slot);
                abi::emit_push_float_reg(emitter, freg); // stage the float parameter on the temporary call stack
            }
            GenParamKind::Str | GenParamKind::TaggedScalar => {
                let (lo, hi) = match target.arch {
                    Arch::AArch64 => ("x9", "x10"),
                    Arch::X86_64 => ("r10", "r11"),
                };
                abi::load_at_offset(emitter, lo, slot);
                abi::load_at_offset(emitter, hi, slot - 8);
                abi::emit_push_reg_pair(emitter, lo, hi); // stage the two-word string/tagged-scalar argument
            }
            GenParamKind::IntLike | GenParamKind::Mixed => {
                let reg = match target.arch {
                    Arch::AArch64 => "x9",
                    Arch::X86_64 => "r10",
                };
                abi::load_at_offset(emitter, reg, slot);
                abi::emit_push_reg(emitter, reg); // stage the scalar/pointer parameter on the temporary call stack
            }
        }
    }
    let overflow_bytes = abi::materialize_outgoing_args(emitter, &assignments);
    // ARM64 keeps a 16-byte nested-call save slot below the outgoing stack arguments;
    // x86_64 needs no such pad because the call instruction itself pushes the return address.
    let call_pad = if overflow_bytes > 0 && target.arch == Arch::AArch64 {
        16
    } else {
        0
    };
    abi::emit_reserve_temporary_stack(emitter, call_pad);

    abi::emit_call_label(emitter, label);
    abi::emit_release_temporary_stack(emitter, call_pad);
    abi::emit_release_temporary_stack(emitter, overflow_bytes);
}

/// Returns the runtime metadata entry label for an EIR class-method function.
fn class_method_entry_symbol(function: &Function) -> Result<String> {
    let Some((class_name, method_name)) = function.name.rsplit_once("::") else {
        return Err(CodegenIrError::invalid_module(format!(
            "class method function '{}' has no class receiver",
            function.name
        )));
    };
    let method_key = php_symbol_key(method_name);
    if function.flags.is_static {
        Ok(static_method_symbol(class_name, &method_key))
    } else {
        Ok(method_symbol(class_name, &method_key))
    }
}

/// Emits the EIR main function as the process entry point.
///
/// When `web` is false this is the normal exit-based process entry. When `web`
/// is true the top-level body is emitted as the C-callable `_elephc_web_handler`
/// (a `ret`-based function that runs the body and returns without exiting), and
/// a separate process-entry stub is emitted that calls `elephc_web_run` with
/// argc/argv and the handler address, then exits with the bridge return value.
#[allow(clippy::too_many_arguments)]
fn emit_main_function(
    module: &Module,
    function: &Function,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    gc_stats: bool,
    heap_debug: bool,
    requires_elephc_tls: bool,
    regalloc_linear: bool,
    web: bool,
    web_isolation: WebIsolation,
) -> Result<()> {
    let entry_symbol = if web {
        frame::WEB_HANDLER_SYMBOL
    } else {
        emitter.entry_symbol()
    };
    let debug_function_id = emit_fn_marker(
        shared,
        emitter,
        &function.name,
        entry_symbol,
        false,
        function_source_id(function),
        function_kind(function),
        &function_flags(function),
        function.lexical_class.as_deref(),
    );
    let mut layout = frame::layout_for_function(
        function,
        emitter.target,
        regalloc_linear,
        false,
        shared.module_runtime_facts(module).backtrace,
    );
    if web {
        frame::preserve_host_callee_saved(&mut layout, emitter.target);
    }
    let mut ctx = FunctionContext::new(
        module, function, emitter, data, shared, layout, true, gc_stats, heap_debug, None,
    );
    // Source helpers keep their metadata id (so their `@local` markers stay
    // attached to the right function) but never push an activation frame.
    ctx.debug_function_id = debug_function_id
        .filter(|_| !is_debug_source_helper(&ctx.function.name))
        .map(|id| id as u32);
    emit_local_markers(&mut ctx);
    if web {
        ctx.web = true;
        frame::emit_web_handler_prologue(&mut ctx);
    } else {
        frame::emit_main_prologue(&mut ctx);
    }
    if ctx.shared.debug_build {
        debug_sites::emit_boot_call(&mut ctx, false);
        debug_sites::emit_enter_call(&mut ctx);
    }
    if requires_elephc_tls {
        crate::codegen::tls::publish_tls_function_pointers(ctx.emitter);
    }
    if module.required_runtime_features.mbstring || module.required_runtime_features.eval_bridge {
        if module.mbstring_startup.is_some() {
            abi::emit_call_label(ctx.emitter, "__rt_mbstring_startup");
        }
        // This entry runs once per CLI invocation or once per web request. Eval fragments
        // enter below it, preserving the same request settings and encoding lookup cache.
        abi::emit_call_label(ctx.emitter, "__rt_mbstring_request_reset");
    }
    // Enum cases are NOT initialized here any more: each case now materializes on
    // its first evaluation through `super::enum_singletons`, so a case that user
    // code never touches allocates nothing and burns no object handle — which is
    // what PHP does and what the eager prologue diverged from.
    emit_static_property_initializers(&mut ctx)?;
    emit_blocks(&mut ctx)?;
    if !ctx.epilogue_emitted {
        if web {
            frame::emit_web_handler_epilogue(&mut ctx);
        } else {
            frame::emit_main_epilogue(&mut ctx);
        }
    }
    emit_endfn_marker(ctx.emitter, function.display_name());
    if web {
        frame::emit_web_entry_stub(&mut ctx, web_isolation)?;
    }
    Ok(())
}

/// Returns true when a function is the process entry function.
///
/// Only the flag identifies it, never the name: a user `function main()` is an ordinary
/// function that must still be emitted as `_fn_main` beside the script body.
fn is_main(function: &Function) -> bool {
    function.flags.is_main
}

/// Initializes static-property storage before user code runs.
pub(super) fn emit_static_property_initializers(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let mut default_initializers = Vec::new();
    let mut uninitialized_static_properties = Vec::new();
    let mut null_word_static_properties = Vec::new();
    let mut referenced = super::runtime_referenced_class_names(ctx.module);
    // The eval bridge's static-property helpers (`eval_static_property_helpers`) cover every
    // compiled class, so a fragment can read a static property of a class no native code
    // references; its default and uninitialized sentinel must then exist as well.
    if ctx.module.required_runtime_features.eval_bridge {
        referenced.extend(ctx.module.class_infos.keys().cloned());
    }
    let mut class_names = referenced.into_iter().collect::<Vec<_>>();
    class_names.sort();
    for class_name in class_names {
        let Some(class_info) = ctx.module.class_infos.get(&class_name) else {
            continue;
        };
        if class_info.deferred_property_default_error.is_some() {
            // Initialization raises through EIR before any of this class's storage is observed.
            continue;
        }
        for (index, (property, php_type)) in class_info.static_properties.iter().enumerate() {
            let declaring_class = class_info
                .static_property_declaring_classes
                .get(property)
                .map(String::as_str)
                .unwrap_or(class_name.as_str());
            if declaring_class != class_name {
                continue;
            }
            let written_default = class_info.static_defaults.get(index).and_then(Option::as_ref);
            // A null default whose slot cannot represent null (a scalar slot
            // rebound by later type refinement) is skipped; the slot is always
            // written before an observable read on those paths.
            let default = written_default.filter(|default_expr| {
                !matches!(default_expr.kind, crate::parser::ast::ExprKind::Null)
                    || php_type.null_property_default_required()
            });
            if let Some(default_expr) = default {
                default_initializers.push((
                    class_name.clone(),
                    property.clone(),
                    php_type.clone(),
                    default_expr.kind.clone(),
                ));
            } else if class_info.declared_static_properties.contains(property) {
                if written_default.is_some()
                    && matches!(php_type.codegen_repr(), PhpType::Pointer(_))
                {
                    // A pointer slot whose null default was skipped above, such as
                    // `public static ptr $p = null;`, holds null as the zero word: it is
                    // initialized, not waiting for its first write.
                    null_word_static_properties.push((class_name.clone(), property.clone()));
                } else {
                    uninitialized_static_properties.push((class_name.clone(), property.clone()));
                }
            }
        }
    }
    for (class_name, property) in uninitialized_static_properties {
        emit_static_property_sentinel(ctx, &class_name, &property);
    }
    for (class_name, property) in null_word_static_properties {
        emit_static_property_null_word(ctx, &class_name, &property);
    }
    for (class_name, property, php_type, expr) in default_initializers {
        emit_static_property_default(ctx, &class_name, &property, &php_type, &expr)?;
    }
    Ok(())
}

/// Marks one typed static property without a default as uninitialized.
fn emit_static_property_sentinel(ctx: &mut FunctionContext<'_>, class_name: &str, property: &str) {
    ctx.emitter.comment(&format!(
        "mark static property {}::${} uninitialized",
        class_name, property
    ));
    let marker_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_int_immediate(
        ctx.emitter,
        marker_reg,
        UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
    );
    let symbol = static_property_symbol(class_name, property);
    abi::emit_store_reg_to_symbol(ctx.emitter, marker_reg, &symbol, 8);
}

/// Initializes one typed static property whose null default is the zero word.
///
/// A `ptr` slot reads address 0 as its null pointer, so `public static ptr $p = null;` needs
/// no literal: both storage words are zeroed, the value word to the null address and the
/// high word to the initialized marker. The store is explicit rather than relying on the
/// zero-filled symbol so a web request starts from the default again.
fn emit_static_property_null_word(ctx: &mut FunctionContext<'_>, class_name: &str, property: &str) {
    ctx.emitter.comment(&format!(
        "initialize static property {}::${} to the null word",
        class_name, property
    ));
    let symbol = static_property_symbol(class_name, property);
    abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 0);
    abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 8);
}

/// Writes a supported literal static-property default into its symbol storage.
fn emit_static_property_default(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    property: &str,
    php_type: &PhpType,
    expr: &ExprKind,
) -> Result<()> {
    ensure_static_property_default_type_supported(class_name, property, php_type)?;
    let default = crate::parser::ast::Expr::new(expr.clone(), crate::span::Span::synthetic());
    let context = super::const_default_values::ConstDefaultContext::for_class(ctx.module, class_name);
    let description = format!("static property {}::${}", class_name, property);
    // A scalar folded from enum operands (`E::A ? 1 : 2`) still materializes those singletons.
    let mut enum_reads = Vec::new();
    let value = if let Some(value) = super::const_default_values::resolve_enum_case_default(&default, &context) {
        super::literal_defaults::enum_case_default_value(&description, php_type, value, "static property initializer")?
    } else if let Some((literal, reads)) =
        super::const_default_values::resolve_enum_read_scalar_default(&default, &context)
    {
        enum_reads = reads;
        literal_default_value(&description, php_type, &literal, "static property initializer")?
    } else {
        let resolved = super::const_default_values::resolve_const_default(&default, &context)
            .and_then(super::const_default_values::resolved_literal_default);
        literal_default_value(&description, php_type, resolved.as_ref().unwrap_or(expr), "static property initializer")?
    };
    ctx.emitter.comment(&format!(
        "initialize static property {}::${}",
        class_name, property
    ));
    for (enum_name, case_name) in &enum_reads {
        crate::codegen::enum_singletons::emit_lazy_case_load_unguarded(
            ctx.emitter, ctx.module, enum_name, case_name,
        );
    }
    emit_static_property_default_value(ctx, class_name, property, php_type, &value)?;
    Ok(())
}

/// Verifies the EIR static-property initializer has a direct storage representation.
fn ensure_static_property_default_type_supported(
    class_name: &str,
    property: &str,
    php_type: &PhpType,
) -> Result<()> {
    match php_type {
        PhpType::Bool
        | PhpType::Int
        | PhpType::Float
        | PhpType::Str
        | PhpType::Void
        | PhpType::Never
        | PhpType::Mixed
        | PhpType::Object(_)
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Union(_) => Ok(()),
        _ => Err(CodegenIrError::unsupported(format!(
            "static property initializer for {}::${} with PHP type {:?}",
            class_name, property, php_type
        ))),
    }
}

/// Emits the target-specific literal load and symbol store for one static-property default.
fn emit_static_property_default_value(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    property: &str,
    php_type: &PhpType,
    value: &LiteralDefaultValue,
) -> Result<()> {
    match value {
        LiteralDefaultValue::Int(value) => {
            let int_reg = abi::int_result_reg(ctx.emitter);
            abi::emit_load_int_immediate(ctx.emitter, int_reg, *value);
        }
        LiteralDefaultValue::Bool(value) => {
            let int_reg = abi::int_result_reg(ctx.emitter);
            abi::emit_load_int_immediate(ctx.emitter, int_reg, i64::from(*value));
        }
        LiteralDefaultValue::Float(value) => {
            let label = ctx.data.add_float(*value);
            let float_reg = abi::float_result_reg(ctx.emitter);
            abi::emit_load_symbol_to_reg(ctx.emitter, float_reg, &label, 0);
        }
        LiteralDefaultValue::Str(value) => {
            emit_string_literal_default_to_result(ctx, value);
        }
        // Module-aware default resolution supplies the same canonical singleton and ordered
        // case reads as the instance-property path; store the selected result below.
        LiteralDefaultValue::EnumCase {
            value,
            boxed,
        } => {
            let enum_name = &value.enum_name;
            let case_name = &value.case_name;
            // Defend against malformed internal metadata despite the earlier resolution.
            let is_case = ctx
                .module
                .enum_infos
                .get(enum_name.as_str())
                .is_some_and(|info| info.cases.iter().any(|case| &case.name == case_name));
            if !is_case {
                return Err(CodegenIrError::unsupported(format!(
                    "enum case default {}::{} for static property {}::${}",
                    enum_name, case_name, class_name, property
                )));
            }
            for (enum_name, case_name) in &value.evaluated {
                crate::codegen::enum_singletons::emit_lazy_case_load_unguarded(
                    ctx.emitter, ctx.module, enum_name, case_name,
                );
            }
            // The static slot becomes a new OWNER, so it retains, exactly as the instance
            // path and an ordinary `Enum::Case` read do (issue #349). Without it,
            // `Config::$shared = Level::High;` releases the global's only reference. There is
            // no object register to preserve here — the caller stores straight from the
            // result register.
            let case_type = crate::types::PhpType::Object(enum_name.clone());
            if *boxed {
                crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &case_type);
            } else {
                abi::emit_incref_if_refcounted(ctx.emitter, &case_type);
            }
        }
        LiteralDefaultValue::Null => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        LiteralDefaultValue::NullSentinel => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                0x7fff_ffff_ffff_fffe,
            );
        }
        LiteralDefaultValue::TaggedNull => {
            emit_tagged_null_literal_to_result(ctx);
        }
        LiteralDefaultValue::TaggedInt(value) => {
            emit_tagged_int_literal_to_result(ctx, *value);
        }
        LiteralDefaultValue::BoxedNull => {
            emit_boxed_null_literal_to_result(ctx);
        }
        LiteralDefaultValue::BoxedStr(value) => {
            emit_boxed_string_literal_default_to_result(ctx, value);
        }
        LiteralDefaultValue::BoxedInt(value) => {
            emit_boxed_int_literal_to_result(ctx, *value);
        }
        LiteralDefaultValue::BoxedBool(value) => {
            emit_boxed_bool_literal_to_result(ctx, *value);
        }
        LiteralDefaultValue::BoxedFloat(value) => {
            emit_boxed_float_literal_to_result(ctx, *value);
        }
        LiteralDefaultValue::Array {
            elem_type,
            elements,
        } => {
            emit_array_literal_default_to_result(ctx, elem_type, elements)?;
        }
        LiteralDefaultValue::AssocArray {
            value_type,
            entries,
        } => {
            emit_assoc_array_literal_default_to_result(ctx, value_type, entries)?;
        }
        LiteralDefaultValue::EmptyAssocArray { value_type } => {
            emit_empty_assoc_array_literal_to_result(ctx, value_type);
        }
        LiteralDefaultValue::BoxedArray {
            elem_type,
            elements,
        } => {
            emit_array_literal_default_to_result(ctx, elem_type, elements)?;
            // The OWNED boxer, because the literal above allocated the array and the box takes
            // its own reference: the plain one retains without releasing, which leaked one block
            // per object (`allocs=3 frees=2` where the `mixed $s = "x"` default closed at 3/3).
            crate::codegen::emit_box_current_owned_value_as_mixed(
                ctx.emitter,
                &PhpType::Array(Box::new(elem_type.clone())),
            );
        }
        LiteralDefaultValue::BoxedAssocArray {
            value_type,
            entries,
        } => {
            emit_assoc_array_literal_default_to_result(ctx, value_type, entries)?;
            crate::codegen::emit_box_current_owned_value_as_mixed(
                ctx.emitter,
                &PhpType::AssocArray {
                    key: Box::new(PhpType::Mixed),
                    value: Box::new(value_type.clone()),
                },
            );
        }
    }
    let symbol = static_property_symbol(class_name, property);
    abi::emit_store_result_to_symbol(ctx.emitter, &symbol, php_type, false);
    if !matches!(
        php_type.codegen_repr(),
        PhpType::Str | PhpType::TaggedScalar
    ) {
        abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 8);
    }
    Ok(())
}

/// Emits every block in machine layout order, then the function's deferred cold paths.
///
/// Hot blocks keep their table order and cold (`unreachable` / `fatal` / `throw`) blocks move
/// last. Each block knows its layout successor so terminators can fall through instead of
/// jumping. The finished region then goes through the late machine peepholes.
fn emit_blocks(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let region_start = ctx.emitter.text_len();
    let blocks = ctx.function.blocks.clone();
    let order = block_layout::emission_order(ctx.function);
    let use_counts = block_layout::value_use_counts(ctx.function);
    ctx.begin_cold_section();
    for (position, &index) in order.iter().enumerate() {
        ctx.machine_layout.next_block = order.get(position + 1).map(|&next| blocks[next].id);
        ctx.machine_layout.fused_compare =
            block_layout::fusible_compare(ctx.function, &blocks[index], &use_counts);
        ctx.machine_layout.fused_overflow =
            block_layout::fusible_overflow(ctx.function, &blocks[index], &use_counts);
        emit_block(ctx, &blocks[index])?;
    }
    ctx.machine_layout.next_block = None;
    ctx.machine_layout.fused_compare = None;
    ctx.machine_layout.fused_overflow = None;
    ctx.flush_cold_section();
    // The text peepholes pay off in loops and in small functions (often called from loops);
    // large loop-free bodies (generated helpers and dispatch code) skip them, keeping compile
    // time flat. Block-level layout above still removes their jumps to the next block.
    let region_bytes = ctx.emitter.text_len() - region_start;
    if region_bytes <= machine_peephole::SMALL_REGION_BYTES
        || block_layout::has_retreating_edge(ctx.function)
    {
        let target = ctx.emitter.target;
        ctx.emitter
            .rewrite_text_from(region_start, |text| machine_peephole::optimize_region(text, target));
    }
    lower_term::emit_path_markers(ctx);
    Ok(())
}

/// Emits one EIR basic block.
fn emit_block(ctx: &mut FunctionContext<'_>, block: &BasicBlock) -> Result<()> {
    // Deduplicate guards inside each block only. A loop header is lowered across
    // an initializer, a condition and an update block; a function-wide set would
    // leave the guard in the one-shot initializer and stop the breakpoint after
    // its first iteration.
    ctx.debug_guarded_lines.clear();
    ctx.emitter.comment(&format!("@block name={}", block.name));
    let block_label = ctx.block_label_for_id(block.id)?;
    ctx.emitter.label(&block_label);
    for inst_id in &block.instructions {
        emit_instruction_source_marker(ctx, *inst_id)?;
        lower_inst::lower_instruction(ctx, *inst_id).map_err(|error| {
            CodegenIrError::invalid_module(format!(
                "{error} (function {}, instruction {inst_id:?})", ctx.function.name,
            ))
        })?;
        if ctx.uses_pcntl_async_signals() {
            abi::emit_call_label(ctx.emitter, "__rt_pcntl_async_dispatch_preserving");
        }
    }
    let terminator = block.terminator.as_ref().ok_or_else(|| {
        CodegenIrError::invalid_module(format!("block '{}' has no terminator", block.name))
    })?;
    lower_term::lower_terminator(ctx, block.id, terminator)
}

/// Emits the source-map marker for an EIR instruction when it carries a real PHP span.
/// The marker carries the EIR opcode spelling so v2 maps can label mappings at
/// expression granularity.
pub(super) fn emit_instruction_source_marker(ctx: &mut FunctionContext<'_>, inst_id: InstId) -> Result<()> {
    let Some(inst) = ctx.function.instruction(inst_id) else {
        return Err(CodegenIrError::missing_entry(
            "instruction",
            inst_id.as_raw(),
        ));
    };
    let Some(span) = inst.span else {
        return Ok(());
    };
    if span.line > 0 {
        let source = if span.is_from_source() {
            span.source_path().map(|path| (span.source_id(), path))
        } else {
            None
        };
        let file_token = if let Some((source_id, path)) = source.as_ref() {
            if ctx.shared.debug_sources.insert(*source_id) {
                ctx.emitter.comment(&format!(
                    "@file id={} path_hex={}",
                    source_id,
                    hex_encode(path.as_bytes())
                ));
            }
            format!(" file={source_id}")
        } else {
            String::new()
        };
        // One logical guard per source line per block. Each block that can run
        // again (a loop condition or update) keeps its own guard, so a
        // breakpoint on a loop header stops on every iteration.
        let site_id = if ctx.shared.debug_build {
            source.as_ref().and_then(|(source_id, _)| {
                let key = (*source_id, span.line);
                if ctx.debug_guarded_lines.insert(key) {
                    Some(ctx.shared.next_debug_site())
                } else {
                    None
                }
            })
        } else {
            None
        };
        let mut marker = format!(
            "@src{} line={} col={}",
            file_token, span.line, span.col
        );
        if let Some(site_id) = site_id {
            let _ = write!(marker, " site={site_id}");
            if let Some(availability) = &ctx.debug_local_availability {
                let dead = availability.dead_indices(inst_id);
                if !dead.is_empty() {
                    let _ = write!(
                        marker,
                        " dead={}",
                        crate::ir_passes::format_dead_ranges(&dead)
                    );
                }
            }
        }
        if span.has_extent() {
            let _ = write!(marker, " end={}:{}", span.end_line, span.end_column());
        }
        let _ = write!(marker, " op={}", inst.op.name());
        if let Some(origin) = inst.origin {
            let _ = write!(marker, " origin={}", origin.name());
        }
        ctx.emitter.comment(&marker);
        if let Some(site_id) = site_id {
            debug_sites::emit_site_call(ctx, site_id)?;
        }
    }
    Ok(())
}

/// Announces every physical source used by the module before any function or
/// instruction marker.
///
/// A marker carries the `Span` source identity and the hex-encoded physical path.
/// The DWARF reader uses it to emit one `.file` per included source; the source
/// map uses it to build its `sources` array. Emitting them up front keeps `.file`
/// directives ahead of the `.loc` directives that reference them and covers
/// folded bodies that emit no instruction marker of their own.
fn emit_source_file_markers(
    module: &Module,
    emitter: &mut Emitter,
    shared: &mut SharedCodegenState,
) {
    for function in all_module_functions(module) {
        for instruction in &function.instructions {
            let Some(span) = instruction.span else {
                continue;
            };
            if !span.is_from_source() {
                continue;
            }
            let Some(path) = span.source_path() else {
                continue;
            };
            let source_id = span.source_id();
            if shared.debug_sources.insert(source_id) {
                emitter.comment(&format!(
                    "@file id={} path_hex={}",
                    source_id,
                    hex_encode(path.as_bytes())
                ));
            }
        }
    }
}

/// Emits the source-map marker opening a function region. `name` is the PHP-level
/// function/method name and `symbol` the assembly entry label; the map generator
/// pairs it with the matching `@endfn` to derive the function's assembly range.
/// `synthetic` marks compiler-generated bodies with no user-written PHP source.
/// `source_id` is the physical source identity of the function's first real span,
/// when one exists.
fn emit_fn_marker(
    shared: &mut SharedCodegenState,
    emitter: &mut Emitter,
    name: &str,
    symbol: &str,
    synthetic: bool,
    source_id: Option<u32>,
    kind: &str,
    flags: &str,
    lexical_class: Option<&str>,
) -> Option<usize> {
    let function_id = shared.debug_build.then(|| shared.next_debug_function());
    let mut marker = format!("@fn name={} symbol={}", name, symbol);
    if let Some(source_id) = source_id {
        let _ = write!(marker, " file={source_id}");
    }
    if let Some(function_id) = function_id {
        let _ = write!(marker, " id={function_id}");
    }
    let _ = write!(marker, " kind={kind}");
    // Only the debugger consumes the lexical class; emitting it in ordinary builds would make
    // two identical generic instantiation bodies differ by class name and veto the body fold.
    if let (Some(_), Some(class)) = (function_id, lexical_class.filter(|class| !class.is_empty())) {
        let _ = write!(marker, " class_hex={}", hex_encode(class.as_bytes()));
    }
    if !flags.is_empty() {
        let _ = write!(marker, " flags={flags}");
    }
    if synthetic {
        marker.push_str(" synthetic=1");
    }
    emitter.comment(&marker);
    function_id
}

/// Returns the PHP-level kind of a function marker.
fn function_kind(function: &Function) -> &'static str {
    if function.flags.is_main {
        "main"
    } else if function.flags.is_method {
        "method"
    } else if function.flags.is_closure {
        "closure"
    } else if function.flags.is_generator {
        "generator"
    } else {
        "function"
    }
}

/// Returns the comma-separated function flags carried by an `@fn` marker.
fn function_flags(function: &Function) -> String {
    let mut flags = Vec::new();
    if function.flags.is_static {
        flags.push("static");
    }
    if function.flags.by_ref_return {
        flags.push("by_ref");
    }
    if function.flags.is_generator {
        flags.push("generator");
    }
    if function.flags.is_closure {
        flags.push("closure");
    }
    if function.flags.is_method {
        flags.push("method");
    }
    if function.flags.is_main {
        flags.push("main");
    }
    flags.join(",")
}

/// Returns the source identity of the first real instruction span in `function`.
///
/// A function body may contain instructions spliced in from other files by the
/// inliner; the first source-mapped instruction is the best available defining
/// file for the function marker. Synthetic bodies return `None`.
fn function_source_id(function: &Function) -> Option<u32> {
    // Main is always the entry source. Its first EIR instructions can come from
    // an inlined include body, so scanning the stream would label `main` with
    // the included file.
    if function.flags.is_main {
        return Some(0);
    }
    function.instructions.iter().find_map(|instruction| {
        let span = instruction.span?;
        if span.is_from_source() && span.source_path().is_some() {
            Some(span.source_id())
        } else {
            None
        }
    })
}

/// Encodes bytes as lowercase hexadecimal for the space-delimited `@file`
/// marker. Hex keeps paths with spaces, quotes, newlines or non-UTF-8 bytes out
/// of the marker grammar; the source-map and DWARF readers decode it again.
fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Returns whether `name` is one of the elephc-native debug source helpers.
///
/// These helpers exist to make the debugger request work; showing them as PHP
/// frames would misplace `elephc_break()` and add a fake depth to every dump and
/// trace segment.
fn is_debug_source_helper(name: &str) -> bool {
    name.eq_ignore_ascii_case("elephc_break")
        || name.eq_ignore_ascii_case("elephc_dump")
        || name.eq_ignore_ascii_case("elephc_trace_start")
        || name.eq_ignore_ascii_case("elephc_trace_end")
}

/// Emits the class/property table consumed by the debugger's object formatter.
///
/// One `@class` marker names the class, then one `@prop` marker per layout slot
/// carries the frame-relative offset, PHP type, visibility, reference-cell flag
/// and typed-property flag. The markers are assembly comments, so they do not
/// change the generated code or its section layout.
fn emit_debug_class_markers(module: &Module, emitter: &mut Emitter) {
    let mut classes: Vec<(&String, &crate::types::ClassInfo)> = module.class_infos.iter().collect();
    classes.sort_by_key(|(_, info)| info.class_id);
    for (name, info) in classes {
        let parent = info.parent.as_deref().unwrap_or("");
        // `stdClass` is the one internal class whose payload is a class id followed by a
        // dynamic-property hash. Every other internal class can carry a compact/custom
        // payload, so neither its property array nor a dynamic hash is safe to walk.
        let dynamic_offset = if info.is_internal {
            (name == "stdClass").then_some(8)
        } else if info.allow_dynamic_properties
            || info.eval_property_storage
            || info.clone_override_property_storage
            || info.scope_dynamic_property_storage
        {
            Some(8 + info.properties.len() * 16)
        } else {
            None
        };
        // The debugger gets its own read-only projection. It is deliberately
        // broader than the var_dump fold: scalar and literal-array values are
        // safe to display without running the method, while a body that computes
        // anything falls back to the `runtime` marker and declared properties.
        // Resolve through the implementation owner so an inherited
        // `__debugInfo()` keeps its projection on child classes.
        let projection = (!info.is_internal)
            .then(|| debug_projection(info, &module.class_infos))
            .flatten();
        let method = (!info.is_internal)
            .then(|| debug_info_method(info, &module.class_infos))
            .flatten();
        let debug_info = if projection.is_some() {
            "projection"
        } else if method.is_some_and(|method| !method.is_static && method.has_body) {
            "runtime"
        } else {
            "none"
        };
        emitter.comment(&format!(
            "@class id={} name_hex={} parent_hex={} abstract={} internal={} dynamic_offset={} debuginfo={}",
            info.class_id,
            hex_encode(name.as_bytes()),
            hex_encode(parent.as_bytes()),
            u8::from(info.is_abstract),
            u8::from(info.is_internal),
            dynamic_offset.map(|offset| offset.to_string()).unwrap_or_default(),
            debug_info
        ));
        if let Some(projection) = &projection {
            for (order, entry) in projection.iter().enumerate() {
                match &entry.value {
                    DebugProjectionValue::Property(property) => emitter.comment(&format!(
                        "@debuginfo class={} order={} key_hex={} property_hex={}",
                        info.class_id,
                        order,
                        hex_encode(entry.key.as_bytes()),
                        hex_encode(property.as_bytes())
                    )),
                    DebugProjectionValue::Literal { text, php_type } => emitter.comment(&format!(
                        "@debuginfo class={} order={} key_hex={} value_hex={} type_hex={}",
                        info.class_id,
                        order,
                        hex_encode(entry.key.as_bytes()),
                        hex_encode(text.as_bytes()),
                        hex_encode(php_type.as_bytes())
                    )),
                }
            }
        }
        // Built-in and injected classes can have compact/custom payloads that do
        // not follow the regular property array. Emit their name for display but
        // not slot offsets the debugger could read as ordinary properties.
        if info.is_internal {
            continue;
        }
        for (index, (property_name, property_type)) in info.properties.iter().enumerate() {
            let visibility = info
                .property_visibilities
                .get(property_name)
                .map(debug_visibility_name)
                .unwrap_or("public");
            let by_ref = info
                .property_reference_slots
                .get(index)
                .copied()
                .unwrap_or(false);
            let declared = info
                .property_declared_slots
                .get(index)
                .copied()
                .unwrap_or(false);
            // Property hooks are not executed by the debugger: it shows the raw
            // backing value for a backed hooked property and a virtual marker for
            // a property with no backing slot. The metadata exposes which accessors
            // exist so the object view can explain what is (and is not) being read.
            let hooks = info.property_hooks.get(property_name);
            let hook_names = match hooks {
                Some(hooks) if hooks.requires_get() && hooks.set => "get+set",
                Some(hooks) if hooks.requires_get() => "get",
                Some(hooks) if hooks.set => "set",
                _ => "none",
            };
            emitter.comment(&format!(
                "@prop class={} name_hex={} offset={} type_hex={} visibility={} by_ref={} declared={} hooks={} get_by_ref={} virtual={}",
                info.class_id,
                hex_encode(property_name.as_bytes()),
                8 + index * 16,
                hex_encode(property_type.to_string().as_bytes()),
                visibility,
                u8::from(by_ref),
                u8::from(declared),
                hook_names,
                u8::from(hooks.is_some_and(|hooks| hooks.get_by_ref)),
                u8::from(hooks.is_some_and(|hooks| hooks.is_virtual()))
            ));
        }
    }
}

/// Stable lowercase spelling of a PHP property visibility for debug metadata.
fn debug_visibility_name(visibility: &crate::parser::ast::Visibility) -> &'static str {
    match visibility {
        crate::parser::ast::Visibility::Public => "public",
        crate::parser::ast::Visibility::Protected => "protected",
        crate::parser::ast::Visibility::Private => "private",
    }
}

/// Returns the metadata category used to describe one local in DWARF.
fn debug_local_category(php_type: &PhpType) -> &'static str {
    match php_type.codegen_repr() {
        PhpType::Str => "string",
        PhpType::Array(_) | PhpType::AssocArray { .. } => "array",
        PhpType::Object(_) => "object",
        PhpType::Mixed | PhpType::Union(_) => "mixed",
        PhpType::Iterable => "iterable",
        PhpType::Callable | PhpType::DeclaredCallable => "callable",
        PhpType::Resource(_) => "resource",
        PhpType::TaggedScalar => "tagged_scalar",
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False
        | PhpType::Void | PhpType::Never | PhpType::Narrow(_)
        | PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_) => "scalar",
    }
}

/// Returns whether `name` is a PHP-visible local rather than compiler storage.
fn is_debug_visible_local_name(name: &str) -> bool {
    !name.contains('#') && !name.starts_with("__elephc_")
}

/// Emits one `@local` marker per named source local whose frame offset is
/// known. Hidden compiler temporaries are omitted; the metadata reader uses
/// these markers to expose PHP variables and parameter slots.
fn emit_local_markers(ctx: &mut FunctionContext<'_>) {
    // A `--debug-optimized` build publishes a compact index per PHP local and a
    // per-site dead list. Only ordinary `PhpLocal` slots are promoted away by
    // the EIR passes; reference cells and statics keep stable frame storage.
    let trackable: Vec<LocalSlotId> = ctx
        .function
        .locals
        .iter()
        .filter(|local| local.kind == LocalKind::PhpLocal)
        .filter(|local| {
            local
                .name
                .as_deref()
                .is_some_and(is_debug_visible_local_name)
        })
        .map(|local| local.id)
        .collect();
    if ctx.shared.debug_optimized && !trackable.is_empty() {
        let availability = crate::ir_passes::compute_debug_availability(ctx.function, &trackable);
        for slot in &trackable {
            if let Some(index) = availability.index_of(*slot) {
                ctx.debug_local_indices.insert(*slot, index);
            }
        }
        ctx.debug_local_availability = Some(availability);
    }
    for local in &ctx.function.locals {
        let Some(name) = local.name.as_deref() else {
            continue;
        };
        // `#` and the internal `__elephc_` prefix mark compiler-owned temporaries;
        // they are not PHP variables and would only add noise to locals/variables.
        if !is_debug_visible_local_name(name) {
            continue;
        }
        if !matches!(
            local.kind,
            LocalKind::PhpLocal | LocalKind::StaticLocal | LocalKind::RefCell | LocalKind::ReturnRefCell
        ) {
            continue;
        }
        let Ok(offset) = ctx.local_offset(local.id) else {
            continue;
        };
        let param_index = local.id.as_raw() as usize;
        let parameter = ctx
            .function
            .params
            .get(param_index)
            .filter(|parameter| parameter.name == name);
        let mut marker = format!(
            "@local name_hex={} offset={} type_hex={} category={} kind={} storage={}",
            hex_encode(name.as_bytes()),
            offset,
            hex_encode(local.php_type.to_string().as_bytes()),
            debug_local_category(&local.php_type),
            local_kind_name(local.kind),
            ctx.local_representation_name(local.id)
        );
        if let Some(state_offset) = ctx.ref_cell_state_offset(local.id) {
            let _ = write!(marker, " state_offset={state_offset}");
        }
        if let Some(index) = ctx.debug_local_indices.get(&local.id) {
            let _ = write!(marker, " debug_index={index}");
        }
        if let Some(parameter) = parameter {
            let _ = write!(marker, " param={param_index}");
            if parameter.by_ref {
                marker.push_str(" by_ref=1");
            }
            if parameter.variadic {
                marker.push_str(" variadic=1");
            }
            let sensitive = ctx
                .function
                .signature
                .as_ref()
                .and_then(|signature| signature.param_attributes.get(param_index))
                .is_some_and(|groups| {
                    groups
                        .iter()
                        .flat_map(|group| &group.attributes)
                        .any(|attribute| {
                            attribute
                                .name
                                .as_canonical()
                                .eq_ignore_ascii_case("SensitiveParameter")
                        })
                });
            if sensitive {
                marker.push_str(" sensitive=1");
            }
        }
        ctx.emitter.comment(&marker);
    }
}

/// Stable metadata spelling for a local slot kind.
fn local_kind_name(kind: LocalKind) -> &'static str {
    match kind {
        LocalKind::PhpLocal => "php_local",
        LocalKind::StaticLocal => "static_local",
        LocalKind::RefCell => "ref_cell",
        LocalKind::ReturnRefCell => "return_ref_cell",
        _ => "hidden",
    }
}

/// Emits the source-map marker closing the function region opened by
/// `emit_fn_marker()`.
fn emit_endfn_marker(emitter: &mut Emitter, name: &str) {
    emitter.comment(&format!("@endfn name={}", name));
}

/// Reports which type-argument candidates lower to identical bodies.
///
/// The merge refuses a candidate when its EIR could observe a class name the shape erased, but the
/// EIR cannot see every backend decision: the runtime value tag is baked from the exact `PhpType`
/// at codegen, so two bodies may compare unequal while emitting the same code (a pass-through
/// `id<int>` / `id<bool>` pair), or compare equal while emitting different code (a body boxing its
/// scalar). This oracle lowers each surviving candidate into an isolated emitter and compares the
/// SHAPE-NORMALIZED ASSEMBLY, which is the actual soundness oracle: it includes the frame layout,
/// the epilogue cleanup, every baked tag and every future scalar-consulting lowering.
///
/// The result is the measured case for widening the merge — nothing here changes the emitted
/// program; it is reported under `--report-generics` only.
/// One dispatch slot's fold: the surviving candidate and the bodies folded into it.
pub(crate) struct BodyShareGroup {
    /// The slot's readable name, for the report.
    pub slot: String,
    /// How many candidates the slot carries in total (folded and kept).
    pub slot_candidates: usize,
    /// The candidate kept as the shared implementation.
    pub survivor: String,
    /// The candidates folded into the survivor, by EIR function name.
    pub victims: Vec<String>,
}

/// Groups the module's type-argument candidates whose lowered bodies are byte-identical.
///
/// Within a slot the candidates are lowered in isolation and bucketed by their normalized text;
/// each bucket keeps its first candidate as the survivor and folds the rest into it. A candidate
/// whose body did not lower is left alone.
pub(crate) fn foldable_body_groups(module: &Module, regalloc_linear: bool) -> Vec<BodyShareGroup> {
    // (slot, candidate bodies, is_method)
    let mut rows: Vec<(String, Vec<&Function>, bool)> = Vec::new();
    let mut row_of: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let emitted_body = |function: &Function| {
        // A STATIC LOCAL's storage symbol is derived from the function's own name, and a global
        // alias names a global by symbol: both are state whose identity the shape erasure would
        // fold into one storage cell for two independent instantiations.
        let stateful = function.locals.iter().any(|slot| {
            matches!(
                slot.kind,
                crate::ir::LocalKind::StaticLocal | crate::ir::LocalKind::GlobalAlias
            )
        });
        !stateful
            && !function.flags.is_main
            && !function.flags.is_generator
            && !function.flags.is_synthetic
            && !function.flags.is_closure
            && !function.flags.is_fiber_wrapper
            && !function.flags.is_callback_wrapper
            && !function.flags.is_runtime_callable_invoker
    };
    for function in &module.functions {
        if !function.name.contains('<') || !emitted_body(function) {
            continue;
        }
        let slot = function.name.split('<').next().unwrap_or(&function.name).to_string();
        match row_of.get(&slot).copied() {
            Some(index) => rows[index].1.push(function),
            None => {
                row_of.insert(slot.clone(), rows.len());
                rows.push((slot, vec![function], false));
            }
        }
    }
    for function in &module.class_methods {
        if !function.name.contains('<') || !emitted_body(function) {
            continue;
        }
        let Some((class, method)) = function.name.rsplit_once("::") else {
            continue;
        };
        let class = class.split('<').next().unwrap_or(class).to_string();
        // The METHOD side carries type arguments too: a generic method on a non-generic class
        // instantiates as `Plain::get<int>` / `Plain::get<string>`, and those siblings are
        // exactly the pair monomorphization duplicates — strip both sides into one slot.
        let method = method.split('<').next().unwrap_or(method).to_string();
        let kind = if function.flags.is_static { "static" } else { "instance" };
        let slot = format!("{class}::{method} [{kind}]");
        match row_of.get(&slot).copied() {
            Some(index) => rows[index].1.push(function),
            None => {
                row_of.insert(slot.clone(), rows.len());
                rows.push((slot, vec![function], true));
            }
        }
    }
    rows.iter()
        .filter(|(_, candidates, _)| candidates.len() >= 2)
        .filter_map(|(slot, candidates, is_method)| {
            // Bucket by the normalized text in one pass; a linear scan against every bucket
            // would compare full bodies O(k²) per slot, which grows with the instantiation
            // count the feature monomorphizes.
            let mut buckets: std::collections::HashMap<String, Vec<&Function>> =
                std::collections::HashMap::new();
            let mut order: Vec<(String, &Function)> = Vec::new();
            for function in candidates {
                let Some(text) =
                    normalized_candidate_body(module, function, *is_method, regalloc_linear)
                else {
                    continue;
                };
                match buckets.get_mut(&text) {
                    Some(members) => members.push(function),
                    None => {
                        buckets.insert(text.clone(), vec![function]);
                        order.push((text, function));
                    }
                }
            }
            let mut groups = Vec::new();
            for (text, _) in order {
                let members = &buckets[&text];
                if members.len() >= 2 {
                    groups.push(BodyShareGroup {
                        slot: slot.clone(),
                        slot_candidates: candidates.len(),
                        survivor: members[0].name.clone(),
                        victims: members[1..].iter().map(|body| body.name.clone()).collect(),
                    });
                }
            }
            (!groups.is_empty()).then_some(groups)
        })
        .flatten()
        .collect()
}

/// The measured fold opportunity, reported under `--report-generics`.
pub fn generic_body_sharing_oracle(module: &Module, regalloc_linear: bool) -> String {
    let groups = foldable_body_groups(module, regalloc_linear);
    if groups.is_empty() {
        return "shape-oracle: no further foldable bodies".to_string();
    }
    // (slot, candidates, folded bodies) — a slot's distinct bodies are its candidates minus its
    // folded ones.
    let mut slots: Vec<(String, usize, usize)> = Vec::new();
    for group in &groups {
        match slots.iter_mut().find(|(slot, _, _)| *slot == group.slot) {
            Some((_, _, folded)) => *folded += group.victims.len(),
            None => slots.push((group.slot.clone(), group.slot_candidates, group.victims.len())),
        }
    }
    let mut measured: Vec<(String, usize, usize)> = slots
        .into_iter()
        .map(|(slot, candidates, folded)| (slot, candidates, candidates - folded))
        .collect();
    measured.sort_by(|a, b| (b.1 - b.2).cmp(&(a.1 - a.2)).then(a.0.cmp(&b.0)));
    let total_candidates: usize = measured.iter().map(|(_, candidates, _)| candidates).sum();
    let total_distinct: usize = measured.iter().map(|(_, _, distinct)| distinct).sum();
    let removable = total_candidates - total_distinct;
    let mut lines = vec![format!(
        "shape-oracle: {} slots lower to identical bodies: {} instantiations → {} distinct bodies ({} removable)",
        measured.len(),
        total_candidates,
        total_distinct,
        removable
    )];
    for (slot, candidates, distinct) in measured {
        let body_word = if distinct == 1 { "body" } else { "bodies" };
        lines.push(format!(
            "  {slot}: {candidates} instantiations → {distinct} {body_word}"
        ));
    }
    lines.join("\n")
}

/// The folded-candidate map: a victim's EIR function name to its survivor's.
///
/// The victim KEEPS its EIR function, so a caller still resolves its parameter types and picks its
/// own coercion from the original instantiation; only the machine code is shared.
pub(crate) fn generic_body_aliases(
    module: &Module,
    regalloc_linear: bool,
) -> std::collections::HashMap<String, String> {
    foldable_body_groups(module, regalloc_linear)
        .into_iter()
        .flat_map(|group| {
            group
                .victims
                .into_iter()
                .map(move |victim| (victim, group.survivor.clone()))
        })
        .collect()
}

/// Emits a folded candidate's entry as a jump to the survivor's body.
///
/// The candidate KEEPS its EIR function, so a caller still resolves its parameter types and picks
/// its own coercion from the original instantiation; only the machine code is shared. No cleanup
/// symbol is emitted: a cleanup activation is published by the body's own prologue
/// (`frame::emit_exception_activation_push`), and a folded body has no prologue — the survivor's
/// body publishes the activation for the frame that actually runs.
pub(super) fn emit_folded_body(
    function: &Function,
    survivor: &str,
    emitter: &mut Emitter,
    shared: &mut SharedCodegenState,
) -> Result<()> {
    let is_static = function.flags.is_static;
    let entry = entry_symbol_for_name(&function.name, is_static);
    let survivor_entry = entry_symbol_for_name(survivor, is_static);
    // The source map discovers functions through `@fn`/`@endfn` regions; a folded body is a real
    // function whose range happens to be one jump, so it still needs its record.
    let _ = emit_fn_marker(
        shared,
        emitter,
        &function.name,
        &entry,
        false,
        function_source_id(function),
        function_kind(function),
        &function_flags(function),
        function.lexical_class.as_deref(),
    );
    // `label_global` gives the thunk the same section and `%function` type the full bodies get
    // on Linux; a bare `.globl` would leave the jump in the PREVIOUS symbol's section and skip
    // the type annotation, which misdirects `--gc-sections` and debug extents.
    emitter.label_global(&entry);
    abi::emit_jump(emitter, &survivor_entry);
    emit_endfn_marker(emitter, &function.name);
    Ok(())
}

/// Returns the entry symbol of an EIR function name, method or free function.
fn entry_symbol_for_name(name: &str, is_static: bool) -> String {
    match name.rsplit_once("::") {
        Some((class, method)) => {
            let key = php_symbol_key(method);
            if is_static {
                static_method_symbol(class, &key)
            } else {
                method_symbol(class, &key)
            }
        }
        None => function_symbol(name),
    }
}

/// Lowers one candidate body into an isolated emitter and returns its shape-normalized text.
///
/// A fresh emitter, literal pool and shared state make the text depend only on the body and the
/// module's read-only context, so two structurally identical candidates lower to the same text
/// instead of inheriting whatever label counters and caches the whole-module emission had reached.
/// `None` means the body did not lower, which the oracle reports as a candidate it cannot compare.
fn normalized_candidate_body(
    module: &Module,
    function: &Function,
    is_method: bool,
    regalloc_linear: bool,
) -> Option<String> {
    let mut emitter = Emitter::new(module.target);
    let mut data = DataSection::new();
    let mut shared = SharedCodegenState::default();
    let lowered = if is_method {
        emit_class_method(
            module,
            function,
            &mut emitter,
            &mut data,
            &mut shared,
            regalloc_linear,
        )
    } else {
        emit_user_function(
            module,
            function,
            &mut emitter,
            &mut data,
            &mut shared,
            regalloc_linear,
        )
    };
    lowered.ok()?;
    // The DATA the body references is part of its meaning: two isolated pools assign the same
    // label to literals of different contents (a seven-byte "integer" and a seven-byte "boolean"
    // both intern as the pool's first entry), so comparing the text alone would fold bodies whose
    // literals disagree. The pool's own emission is the missing half of the comparison.
    let mut text = emitter.output();
    let data_output = data.emit(module.target);
    if !data_output.is_empty() {
        text.push_str(&data_output);
    }
    Some(normalize_body_text(&text, function))
}

/// Replaces the `@local` marker's type spelling with a stable placeholder.
fn normalize_local_marker_type(line: &str) -> String {
    if !line.contains("@local ") {
        return line.to_string();
    }
    let Some(start) = line.find("type_hex=") else {
        return line.to_string();
    };
    let value_start = start + "type_hex=".len();
    let value_end = line[value_start..]
        .find(' ')
        .map_or(line.len(), |offset| value_start + offset);
    format!("{}type_hex=<type>{}", &line[..start], &line[value_end..])
}

/// Erases every symbol that names the candidate and canonicalizes internal labels, so two
/// structurally identical bodies compare byte-equal.
///
/// The candidate's own mangled name reaches the text as its entry, epilogue and exceptional
/// cleanup symbols, and reaches internal labels as part of their prefix. The erasure is
/// operand-aware: a symbol is replaced only where it ENDS at a word boundary, so a sibling
/// callee whose mangled name merely has the candidate's entry as a prefix (method `foobar`
/// alongside method `foo`) keeps its own name — a blanket substring replace would fold the two
/// distinct callees into one and send the folded body to the wrong call target. Each suffix
/// symbol is erased under its own exact spelling for the same reason. The raw name is what the
/// source-map `@fn` marker quotes.
///
/// The erasure deliberately SKIPS `.ascii` payload lines: a body may embed its own instantiated
/// name as data, and that data is a real difference between two instantiations — erasing it
/// would fold bodies whose runtime output differs.
fn normalize_body_text(text: &str, function: &Function) -> String {
    let self_symbol = crate::names::mangle_fqn(&function.name);
    let entry_symbol = entry_symbol_for_name(&function.name, function.flags.is_static);
    // Order matters: the longer suffix symbols must be erased before the entry symbol, or the
    // entry erasure would consume their prefix and leave a mangled remainder behind.
    let own_symbols = [
        format!("{entry_symbol}__cdylib_exception_cleanup"),
        format!("{entry_symbol}_epilogue"),
        entry_symbol.clone(),
        self_symbol,
        function.name.clone(),
    ];
    // A method's symbols are NOT derived from the mangled full name: `method_symbol(class, key)`
    // mangles the class and the method separately, so the entry symbol has to be erased on its
    // own. Replacing it also erases its epilogue and exceptional-cleanup symbols, which are built
    // as suffixes of it.
    let erased: String = text
        .split_inclusive('\n')
        .map(|line| {
            if line.trim_start().starts_with(".ascii") {
                return line.to_string();
            }
            // `@local` carries the PHP type spelling for the debugger. A generic
            // receiver's `$this` type differs per instantiation (`Box<User>` vs
            // `Box<Order>`) even when the lowered body is identical; the emitted
            // instructions already encode the real type-specific behavior, so the
            // metadata spelling must not veto the fold.
            let mut erased_line = normalize_local_marker_type(line);
            for symbol in &own_symbols {
                erased_line = erase_word_bounded(&erased_line, symbol);
            }
            erased_line
        })
        .collect();
    let mut mapping: Vec<(String, String)> = Vec::new();
    for line in erased.split_inclusive('\n') {
        let trimmed = line.trim_end();
        let Some(token) = trimmed.strip_suffix(':') else {
            continue;
        };
        if !is_internal_label(token) {
            continue;
        }
        label_map_push(&mut mapping, token);
    }
    let mut out = String::with_capacity(erased.len());
    for line in erased.split_inclusive('\n') {
        let trimmed = line.trim_end();
        // A `.ascii` payload is data, not control flow: its bytes may spell a label by
        // coincidence, and rewriting them would erase a real difference between two bodies.
        // Label DEFINITIONS never sit on payload lines, so the mapping above is complete.
        if line.trim_start().starts_with(".ascii") {
            out.push_str(line);
            continue;
        }
        if let Some(token) = trimmed.strip_suffix(':') {
            if is_internal_label(token) {
                out.push_str(&format!("{}:\n", label_of(&mapping, token)));
                continue;
            }
        }
        let mut rewritten = line.to_string();
        for (raw, canonical) in &mapping {
            rewritten = replace_symbol_token(&rewritten, raw, canonical);
        }
        out.push_str(&rewritten);
    }
    out
}

/// Whether a label token is one of the body's internal labels, which carry no cross-candidate
/// meaning. The Linux assembler spells them `.L_eir_…` where Apple spells them `L_eir_…`.
fn is_internal_label(token: &str) -> bool {
    token.starts_with("L_") || token.starts_with(".L")
}

/// Replaces every occurrence of `symbol` that ends AND starts at symbol boundaries.
///
/// Both edges matter: the character AFTER the match decides whether the match is the whole of a
/// longer symbol (method `foobar` alongside method `foo`), and the character BEFORE decides
/// whether the match is the TAIL of one (callee `xf` alongside candidate `f` — the callee's
/// mangled symbol contains the candidate's as a suffix). Missing either edge rewrites a
/// DIFFERENT name's operand and fuses two distinct callees into one.
fn erase_word_bounded(line: &str, symbol: &str) -> String {
    if symbol.is_empty() {
        return line.to_string();
    }
    let bytes = line.as_bytes();
    let is_symbol_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    while let Some(offset) = line[cursor..].find(symbol) {
        let start = cursor + offset;
        let end = start + symbol.len();
        let before = start == 0 || !is_symbol_byte(bytes[start - 1]);
        let after = end >= bytes.len() || !is_symbol_byte(bytes[end]);
        out.push_str(&line[cursor..start]);
        if before && after {
            out.push_str("<SELF>");
        } else {
            out.push_str(symbol);
        }
        cursor = end;
    }
    out.push_str(&line[cursor..]);
    out
}

/// Maps an internal label token to its canonical name by order of first definition.
fn label_map_push(mapping: &mut Vec<(String, String)>, token: &str) -> String {
    if let Some((_, canonical)) = mapping.iter().find(|(raw, _)| raw == token) {
        return canonical.clone();
    }
    let canonical = format!("L{}", mapping.len());
    mapping.push((token.to_string(), canonical.clone()));
    canonical
}

/// Returns the canonical name of an already-mapped label token.
fn label_of(mapping: &[(String, String)], token: &str) -> String {
    mapping
        .iter()
        .find(|(raw, _)| raw == token)
        .map(|(_, canonical)| canonical.clone())
        .unwrap_or_else(|| token.to_string())
}

/// Replaces whole-token occurrences of `raw` with `canonical`, leaving longer symbols alone.
fn replace_symbol_token(line: &str, raw: &str, canonical: &str) -> String {
    let is_symbol_byte =
        |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    while let Some(offset) = line[cursor..].find(raw) {
        let start = cursor + offset;
        let end = start + raw.len();
        let before_ok = start == 0 || !is_symbol_byte(line.as_bytes()[start - 1]);
        let after_ok = end >= line.len() || !is_symbol_byte(line.as_bytes()[end]);
        if before_ok && after_ok {
            out.push_str(&line[cursor..start]);
            out.push_str(canonical);
        } else {
            out.push_str(&line[cursor..end]);
        }
        cursor = end;
    }
    out.push_str(&line[cursor..]);
    out
}

/// Regression tests for assembly-body equivalence and literal payload preservation.
#[cfg(test)]
mod normalization_tests {
    use super::*;

    /// Label canonicalization must leave indented string data byte-for-byte intact.
    #[test]
    fn indented_ascii_preserves_internal_label_spelling() {
        let function = Function::new(
            "payload_fixture".to_string(), crate::ir::IrType::Void, PhpType::Void,
        );
        let first = "L_payload_17:\n    b L_payload_17\n    .ascii \"L_payload_17\"\n";
        let second = "L_payload_18:\n    b L_payload_18\n    .ascii \"L_payload_18\"\n";
        let normalized = normalize_body_text(first, &function);
        assert!(normalized.contains("    .ascii \"L_payload_17\""));
        assert!(!normalized.contains("b L_payload_17"));
        assert_ne!(normalized, normalize_body_text(second, &function));
    }
}

#[cfg(test)]
mod exit_hook_tests {
    use super::*;
    use crate::codegen::platform::{Platform, Target};

    /// A program hosting PHP extensions that sends its transaction counts
    /// runs both exit hooks, the extensions' first, and tells the APM flush
    /// the exit status: the extensions' hook alone lost the run and the last
    /// counts (review).
    #[test]
    fn chained_exit_hooks_run_both_with_the_status() {
        for (target, hosted, flush, keep, reload) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "bl _elephc_php_ext_exit_hook",
                "bl _elephc_probe_apm_flush",
                "mov x19, x0",
                "mov x0, x19",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "call elephc_php_ext_exit_hook",
                "call elephc_probe_apm_flush",
                "mov ebx, edi",
                "mov edi, ebx",
            ),
        ] {
            let mut emitter = Emitter::new(target);
            emit_chained_exit_hooks(
                &mut emitter,
                hosted.split_whitespace().last().unwrap(),
                flush.split_whitespace().last().unwrap(),
            );
            let asm = emitter.output();
            let lines: Vec<&str> = asm.lines().map(str::trim).collect();
            let at = |needle: &str| lines.iter().position(|line| line.starts_with(needle)).expect(needle);
            let (first, second) = (at(hosted), at(flush));
            assert!(at(keep) < first && first < second, "the extensions shut down first:\n{asm}");
            assert!(
                lines[first + 1..second].iter().any(|line| line.starts_with(reload)),
                "the flush is told the status:\n{asm}"
            );
            assert!(asm.contains(CHAINED_EXIT_HOOKS), "{asm}");
        }
    }
}
