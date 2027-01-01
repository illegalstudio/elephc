//! Purpose:
//! Generates the per-program `__rt_web_reset` routine for `--web` builds. The
//! routine resets all process-persistent state between requests so the prefork
//! worker can serve request N+1 with the same clean state request N saw: it
//! releases and zeroes function static locals (and their init markers, so their
//! initializers re-run), releases the previous value of refcounted static class
//! properties (their initializers re-run in the handler body and restore the
//! defaults), releases and zeroes ordinary globals plus request superglobals
//! ($_SERVER/$_GET/$_POST) that survive between requests, resets the
//! concat-buffer write offset and request-local collector controls, and clears
//! output/print_r capture plus request-scoped stream, wrapper, filter, parser,
//! and exception state before the heap arena is reclaimed.
//!
//! Called from:
//! - `crate::codegen::block_emit::emit_module()`, after every function and the
//!   `--web` handler body are emitted (so every static local has been recorded).
//! - The emitted handler prologue calls the label via `bl/call __rt_web_reset`.
//!
//! Key details:
//! - This is a per-program routine, not a fixed runtime helper: it needs the
//!   module's static set, so it is generated here rather than in `src/codegen/`.
//! - Refcounted release is memory-safety-critical: every release is guarded by
//!   the static's init marker / typed-property sentinel so an uninitialized slot
//!   (all-zero `.comm`) or a sentinel-as-pointer is never released.
//! - Function statics are zeroed (value + marker) so their initializers re-run.
//!   Static properties are invalidated again after all destructor-capable cleanup.
//!   Optional managed Mixed bindings detach their cell and restore the uninitialized marker.

use elephc_memoir::{
    arena_reset::{emit_gc_state_reset, emit_heap_arena_reset},
    buffers::output::{self, ControlField},
};

use crate::codegen::abi;
use crate::codegen::data_section::{DataSection, StaticLocalRecord};
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;
use crate::codegen::UNINITIALIZED_TYPED_PROPERTY_SENTINEL;
use crate::ir::Module;
use crate::names::{ir_global_symbol, ir_global_written_symbol};
use super::runtime_metadata::static_properties_hosting_last;
use crate::superglobals;
use crate::types::PhpType;

mod application;

/// Aligned frame with a pass counter below the saved frame pointer.
const RESET_FRAME_SIZE: usize = 32;

/// Releases detached eval output handlers at a web request boundary.
const DISCARD_EVAL_OUTPUT: &str = "__rt_web_discard_eval_output";

/// Monotonic per-routine label counter so the reset's internal skip labels never
/// collide with each other across the many static slots it touches.
struct LabelGen {
    next: usize,
}

impl LabelGen {
    /// Creates a fresh label generator starting at zero.
    fn new() -> Self {
        Self { next: 0 }
    }

    /// Returns a unique `__rt_web_reset`-scoped label with the given prefix.
    fn next(&mut self, prefix: &str) -> String {
        let label = format!("__rt_web_reset_{}_{}", prefix, self.next);
        self.next += 1;
        label
    }
}

/// Emits the `__rt_web_reset` routine for the module.
///
/// Always emitted in `--web` builds, even without statics, to reset shared request state.
/// Runs before the handler body's static-property/enum initializers, so it must
/// release previous owners; managed bindings also detach their cell before PHP cleanup.
pub(super) fn emit_web_reset(emitter: &mut Emitter, module: &Module, data: &DataSection) {
    let mut labels = LabelGen::new();
    if module.required_runtime_features.native_reference_validation {
        crate::codegen_support::runtime::reference_cells::emit_web_static_release(emitter);
    }
    emit_web_roots_routine(emitter, module, data, &mut labels, false);
    emit_web_roots_routine(emitter, module, data, &mut labels, true);
    if emitter.target.arch == Arch::AArch64 {
        emitter.raw(".align 2");
    }
    emitter.blank();
    emitter.comment("--- runtime: web per-request state reset ---");
    emitter.label_global("__rt_web_reset");
    abi::emit_frame_prologue(emitter, RESET_FRAME_SIZE);

    // A request cannot legitimately finish inside a boxed-array callback or reference validation.
    // Clear both stack-backed registries before reset cleanup can run user destructors, so a
    // failed request never leaves readers scanning its retired native stack.
    abi::emit_store_zero_to_symbol(
        emitter, elephc_memoir::reference_cells::unmanaged_borrows::HEAD_SYMBOL, 0,
    );
    elephc_memoir::reference_cells::validation_pins::emit_clear_top(emitter);
    // A normal or throwing `__set` call unlinks its stack-backed recursion node locally. The web
    // reset is the final backstop for non-Throwable request escapes, before the retired request
    // stack can be reused and before any reset destructor performs another property write.
    elephc_memoir::reference_cells::magic_set_guard::emit_clear_head(emitter);
    abi::emit_store_zero_to_symbol(emitter, elephc_memoir::coroutine_storage::MAIN_SAVED_MAGIC_SET_GUARD, 0);
    // The remaining transient owners point into the request heap. Clear them before the static
    // and global cleanup below can run user destructors: a destructor that echoes, throws, or
    // performs an HTTP call must never observe a previous request's buffer or callback state.
    if module.required_runtime_features.eval_bridge {
        abi::emit_call_label(emitter, DISCARD_EVAL_OUTPUT);
    }
    emit_output_buffer_reset(emitter);
    emit_print_r_capture_reset(emitter);
    emit_transient_pointer_reset(emitter);
    if super::context::module_uses_pcntl_signal_handlers(module) {
        abi::emit_call_label(emitter, "__rt_pcntl_release_handlers");
    }
    let restart = labels.next("request_root_drain");
    let done = labels.next("request_roots_done");
    elephc_memoir::symbol_owners::emit_request_pass_limit(emitter, &restart, &done);
    // The static locals and ordinary globals are released first, as the request's epilogue
    // already did; this call only reaches what a first request or an application worker left.
    abi::emit_call_label(emitter, "__rt_web_release_roots");
    let (static_properties, hosting_tables) = static_properties_hosting_last(module);
    for (symbol, php_type) in &static_properties {
        emit_static_property_release(emitter, symbol, php_type, &mut labels,
            module.required_runtime_features.native_reference_validation);
    }
    let mut owned_globals = Vec::new();
    for name in &module.data.global_names {
        if superglobals::is_superglobal(name) || module.extern_globals.contains_key(name) {
            continue;
        }
        // Only names that own native global storage have a symbol to reset. An eval-aware
        // constant fetch registers its name for the eval runtime but never writes the native
        // `_eir_global_*` slot, so referencing it here would fail to link in `--web` builds.
        let symbol = ir_global_symbol(name);
        if !data.has_comm(&symbol) {
            continue;
        }
        owned_globals.push(symbol);
    }
    // Request superglobals ($_SERVER/$_GET/$_POST) live in `_eir_global_*` symbol
    // storage and are reassigned by the web prelude every request. Reset them here
    // so stale request arrays are gone before the next prelude builds replacements.
    for name in superglobals::SUPERGLOBALS {
        let symbol = ir_global_symbol(name);
        emit_superglobal_reset(emitter, &symbol, &mut labels);
        owned_globals.push(symbol);
    }
    emit_root_rescan(emitter, data, &static_properties, &owned_globals, &restart, &mut labels);
    emitter.label(&done);
    // A hosted extension ends the previous request (RSHUTDOWN) once its destructors have run,
    // while the tables and callbacks it may still call back into are alive; the tables go right
    // after, as php-src frees request memory after RSHUTDOWN, in the main epilogue's order.
    if super::block_emit::module_hosts_php_ext(module) {
        let symbol = emitter.target.extern_symbol(super::block_emit::HOSTED_REQUEST_SHUTDOWN);
        abi::emit_call_label(emitter, &symbol);
    }
    for (symbol, php_type) in &hosting_tables {
        emit_static_property_release(emitter, symbol, php_type, &mut labels,
            module.required_runtime_features.native_reference_validation);
    }
    // Last owner teardown, as in the main epilogue: a destructor above, or an engine object a
    // hosting table released, may still reach C code that calls a saved callback.
    if super::frame::module_binds_extern_callbacks(module) {
        abi::emit_call_label(emitter, super::frame::EXTERN_CALLBACK_RELEASE_LABEL);
    }

    // Drain every lazy enum case slot so request N+1 re-materializes its cases on
    // demand instead of reusing request N's object. This keeps the pre-existing
    // per-request lifecycle: the handler prologue used to re-run the eager enum
    // initializers and overwrite each slot every request, so a case object never
    // spanned two requests. Carrying the pointer over instead would be a new
    // hazard, because the per-request local cleanup can release a case that
    // reached a top-level local.
    super::enum_singletons::emit_enum_slot_cleanup(
        emitter,
        module,
        "__rt_web_reset_enum_case",
    );

    // Every root of the previous request is released above, so an object that only a
    // reference cycle keeps alive is garbage. PHP destructs it at request shutdown; a
    // collection here runs its destructor (a PDO connection closes) before the arena
    // wipe, instead of leaking its native resources into the next request.
    // A shutdown function registered after the request's run (by a destructor) never runs, as in
    // php-src; drop its owners while their destructors can still run, and rearm the queue.
    abi::emit_call_label(emitter, "__rt_shutdown_release");
    // php-src drops the tick functions and resets the tick counter at the end of each request.
    // The handler epilogue does so inside the request; this is the backstop for the paths that
    // skip it.
    abi::emit_call_label(emitter, "__rt_tick_release");
    emitter.comment("collect the previous request's cycles so their destructors run");
    abi::emit_call_label(emitter, "__rt_gc_collect_cycles_explicit");

    emit_concat_offset_reset(emitter);
    emit_core_handler_reset(emitter);
    if module.required_runtime_features.directory_resource {
        abi::emit_call_label(emitter, elephc_memoir::buffers::directory_owner::SHUTDOWN);
    }
    abi::emit_call_label(emitter, "__rt_resource_inventory_reset");
    abi::emit_call_label(emitter, "__rt_stream_registry_cleanup");
    // The string `strtok()` holds lives in the arena reset below: forget it first.
    abi::emit_call_label(emitter, elephc_memoir::strings::tokenizer_state::SHUTDOWN);
    // php-src restores the ini directives a request changed (`zend_ini_deactivate`).
    abi::emit_call_label(emitter, "__rt_include_path_release");
    abi::emit_call_label(emitter, "__rt_time_limit_release");
    abi::emit_call_label(emitter, "__rt_assert_reset");
    abi::emit_call_label(emitter, "__rt_highlight_release");
    // php-src closes the system logger a request opened, and frees the `openlog()` prefix,
    // after the request's last destructors: the cycles collected above may still log.
    abi::emit_call_label(emitter, "__rt_syslog_release");
    // `{main}` binds the startup `assert.callback` again for each request, and the previous
    // binding lives in the heap arena reset below: release it while its pointers are valid.
    abi::emit_call_label(emitter, "__rt_assert_callback_release_startup");
    // php-src frees the last error at request shutdown (`php_free_request_globals`).
    abi::emit_call_label(emitter, "__rt_error_clear_last");
    abi::emit_call_label(emitter, "__rt_diag_reset");
    emit_gc_state_reset(emitter);

    // The heap arena reset MUST be the final reset step: the static/global releases
    // above may run destructors or decref shared values, which require the arena to
    // still be valid. Wiping the allocator to pure-bump state last reclaims the whole
    // per-request arena at once. Application workers use this only before their post-fork
    // bootstrap. Their request and shutdown boundaries keep the heap and exception frames
    // valid until user callbacks finish.
    if module.required_runtime_features.mbstring || module.required_runtime_features.eval_bridge {
        abi::emit_call_label(emitter, "__rt_mbstring_release_catalog");
    }
    // Every cleanup above can run PHP: destructors may call `ob_start()`,
    // `stream_context_create()`, `json_decode()`, or reopen a stream. The early clears
    // kept those destructors from observing the previous request's state; these final
    // clears keep the state they create from surviving into the arena reset. Ordering
    // matters: the fd-keyed tables are cleared only after `__rt_resource_inventory_reset`
    // and all later cleanup has finished consuming them.
    if module.required_runtime_features.eval_bridge {
        abi::emit_call_label(emitter, DISCARD_EVAL_OUTPUT);
    }
    emit_output_buffer_reset(emitter);
    // A late callback may have opened a stream or republished an already retired root.
    // After this inventory sweep only invalidate storage, without invoking PHP.
    abi::emit_call_label(emitter, "__rt_resource_inventory_reset");
    abi::emit_call_label(emitter, "__rt_web_forget_roots");
    for (symbol, ty) in static_properties.iter().chain(&hosting_tables) {
        elephc_memoir::symbol_owners::emit_forget_request_property(emitter, symbol,
            module.required_runtime_features.native_reference_validation && ty.codegen_repr() == PhpType::Mixed);
    }
    for name in superglobals::SUPERGLOBALS {
        abi::emit_store_zero_to_symbol(emitter, &ir_global_symbol(name), 0);
    }
    emit_print_r_capture_reset(emitter);
    emit_transient_pointer_reset(emitter);
    emit_extension_request_state_reset(emitter);
    emit_cstr_buffer_reset(emitter);
    if module.required_runtime_features.native_reference_validation {
        let entry = emitter.target.extern_symbol("__elephc_reference_sources_reset_v1");
        abi::emit_call_label(emitter, &entry);
        abi::emit_branch_if_int_result_nonzero(emitter, "__rt_reference_sources_failure");
    }
    emit_heap_arena_reset(emitter);
    if module.web_application {
        elephc_memoir::gc_candidates::emit_enable_application(emitter, "__rt_web_candidate_roots");
    }
    abi::emit_call_label(emitter, "__rt_gc_request_start");

    abi::emit_frame_restore(emitter, RESET_FRAME_SIZE);
    abi::emit_return(emitter);
    if module.required_runtime_features.eval_bridge {
        elephc_memoir::buffers::output::emit_discard_eval_handlers(emitter, DISCARD_EVAL_OUTPUT);
    }
    if module.web_application {
        application::emit(emitter, module, data);
    }
}

/// Restarts a root inventory pass when a later destructor repopulated an earlier root.
fn emit_root_rescan(
    emitter: &mut Emitter, data: &DataSection, properties: &[(String, PhpType)],
    globals: &[String], restart: &str, labels: &mut LabelGen,
) {
    let static_locals = data.static_locals().iter().filter(|record| {
        let ty = record.php_type.codegen_repr();
        record.is_ref_cell || ty == PhpType::Str || abi::refcount_release_helper(&ty).is_some()
    });
    let symbols = globals.iter().chain(properties.iter().map(|(symbol, _)| symbol))
        .chain(static_locals.map(|record| &record.symbol));
    for symbol in symbols {
        elephc_memoir::symbol_owners::emit_branch_if_published_owner(
            emitter, symbol, restart, &labels.next("root_empty"),
        );
    }
}

/// Emits `__rt_web_release_roots` (`forget` false) or `__rt_web_forget_roots` (`forget` true).
///
/// Both walk the request's function static locals and ordinary PHP globals and zero them. The
/// release routine also decrefs what they own, so the destructors run while the request's frame
/// and output are alive: the epilogue calls it, and `__rt_web_reset` calls it again as a backstop.
/// The forget routine only zeroes: the epilogue's exit landing uses it after a destructor called
/// `exit()`, because php runs no further destructor then, and the heap arena reset reclaims the
/// storage.
fn emit_web_roots_routine(
    emitter: &mut Emitter,
    module: &Module,
    data: &DataSection,
    labels: &mut LabelGen,
    forget: bool,
) {
    let name = if forget { "__rt_web_forget_roots" } else { "__rt_web_release_roots" };
    if emitter.target.arch == Arch::AArch64 {
        emitter.raw(".align 2");
    }
    emitter.blank();
    emitter.comment(&format!("--- runtime: {name} ---"));
    emitter.label_global(name);
    abi::emit_frame_prologue(emitter, RESET_FRAME_SIZE);
    let restart = labels.next("local_root_drain");
    let done = labels.next("local_roots_done");
    if !forget {
        elephc_memoir::symbol_owners::emit_request_pass_limit(emitter, &restart, &done);
    }
    let mut globals = Vec::new();
    for record in data.static_locals() {
        emit_static_local_reset(emitter, record, labels, forget);
    }
    for name in &module.data.global_names {
        if superglobals::is_superglobal(name) || module.extern_globals.contains_key(name) {
            continue;
        }
        // Only names that own native global storage have a symbol to reset. An eval-aware
        // constant fetch registers its name for the eval runtime but never writes the native
        // `_eir_global_*` slot, so referencing it here would fail to link in `--web` builds.
        let symbol = ir_global_symbol(name);
        if !data.has_comm(&symbol) {
            continue;
        }
        emit_ordinary_global_reset(emitter, data, name, &symbol, labels, forget);
        globals.push(symbol);
    }
    if !forget {
        emit_root_rescan(emitter, data, &[], &globals, &restart, labels);
        emitter.label(&done);
    }
    abi::emit_frame_restore(emitter, RESET_FRAME_SIZE);
    abi::emit_return(emitter);
}

/// Discards output buffers abandoned by the previous request.
///
/// `_ob_level` gates every `ob_*` access and every terminal write's capture branch, so clearing
/// it removes the only route to the retired heap buffers. `_ob_in_handler` and `_ob_flushing` are
/// guards that an exception escaping a user output handler can leave set; a stale guard would
/// discard or skip the next request's output. PHP force-flushes buffers at request shutdown; the
/// web epilogue does not, so a request that ends with an open buffer must not leave the stack
/// armed for its successor.
fn emit_output_buffer_reset(emitter: &mut Emitter) {
    emitter.comment("discard output buffers left open by the previous request");
    elephc_memoir::buffers::output::emit_reset_depth(emitter);
    for field in [ControlField::InHandler, ControlField::Flushing, ControlField::ImplicitFlush] {
        output::emit_clear_control(emitter, field);
    }
}

/// Restores print_r capture state to its process-start defaults.
///
/// Rendering sets `_print_r_mode` and accumulates bytes in the raw heap buffer
/// `_print_r_ptr`. A render interrupted before `__rt_pr_finish` would
/// otherwise leave the mode set, so the next request's ordinary output would be captured into
/// that stale buffer instead of reaching its response.
fn emit_print_r_capture_reset(emitter: &mut Emitter) {
    emitter.comment("reset any print_r capture abandoned by the previous request");
    elephc_memoir::strings::capture_buffer::emit_reset(emitter);
}

/// Clears transient request-owned pointers and counters that are not owned by static locals,
/// globals, superglobals, or the resource inventory.
///
/// These slots are written by a builtin during a request and are normally cleared by the same
/// builtin on its success path. A fatal error or an exception thrown from a callback can abandon
/// that operation, leaving a pointer into the request heap, a parser nesting counter, or an error
/// source pointer behind. Every entry is scalar state; heap owners are reclaimed by the arena
/// reset that follows.
fn emit_transient_pointer_reset(emitter: &mut Emitter) {
    emitter.comment("clear transient request-owned pointers abandoned by the previous request");
    elephc_memoir::buffers::stream_context_owners::emit_clear_ambient_slots(emitter);
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_clear(emitter);
    elephc_memoir::exception_state::HANDLER_CHAIN.emit_clear(emitter);
    elephc_memoir::exception_state::CALL_FRAME_CHAIN.emit_clear(emitter);
    elephc_memoir::values::hash_write_guard::emit_clear_top(emitter);
    for symbol in [
        "_php_backtrace_next_line",
        "_json_active_flags",
        "_json_active_depth",
        "_json_indent_depth",
        "_json_validate_idx",
        "_json_validate_ptr",
        "_json_validate_len",
        "_json_decode_assoc",
        "_json_error_source_ptr",
        "_json_error_source_len",
        "_json_error_candidate_ptr",
        "_json_error_location_active",
        "_json_error_line",
        "_json_error_column",
        "_json_error_scan_count",
        "_json_error_scan_bytes",
        "_json_last_error",
        "_preg_last_error",
        "_preg_exec_error",
    ] {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
    elephc_memoir::values::wire_reference_state::emit_clear_operation_state(emitter);
    for symbol in [
        "_http_active_host_ptr",
        "_http_active_proxy_ptr",
    ] {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
}

/// Clears the request-scoped stream, wrapper, and filter tables after the resource inventory has
/// closed the previous request's handles.
///
/// Unlike the scalar slots above, these tables are fd-keyed or registration-keyed and are not
/// reset by any single builtin's success path. They hold heap pointers (context option hashes,
/// callback descriptors, wrapper and filter class strings, wrapper instances, glob:// state) and
/// native per-fd handles. Clearing them prevents a reused descriptor or a leaked registration
/// from resolving to storage the arena reset is about to reclaim. Native handles owned by the
/// inventory are closed by `__rt_resource_inventory_reset` before this runs; tables the reset did
/// not consume are cleared here rather than left dangling.
fn emit_extension_request_state_reset(emitter: &mut Emitter) {
    emitter.comment("clear request-scoped stream tables before the heap arena is reclaimed");
    elephc_memoir::buffers::stream_tables::emit_request_state_clear(emitter);
    abi::emit_call_label(emitter, "__rt_ra_release_all");
    let include_iconv_options = emitter.target.platform == crate::codegen::platform::Platform::MacOS;
    elephc_memoir::buffers::fd_tables::emit_clear_all_fd_tables(
        emitter,
        include_iconv_options,
    );
    // The clear above also dropped the standard streams' php:// marks; restore them.
    crate::codegen_support::fd_tables::emit_mark_standard_streams(emitter);
}

/// Restores the growable C-string buffers to their inline storage before the
/// request heap is reclaimed, so the next request cannot reuse a heap pointer
/// that now belongs to a different allocation.
fn emit_cstr_buffer_reset(emitter: &mut Emitter) {
    elephc_memoir::interop::cstr_scratch::emit_reset(emitter);
}

/// Drains both handler stacks and their eval owners while the request heap is still valid.
fn emit_core_handler_reset(emitter: &mut Emitter) {
    elephc_memoir::handler_owners::emit_drain(
        emitter, "__rt_web_reset_core_handlers", "__rt_web_reset", abi::emit_call_label,
    );
    abi::emit_store_zero_to_symbol(emitter, "_php_error_handler_mask", 0);
    abi::emit_load_int_immediate(
        emitter, abi::int_result_reg(emitter),
        crate::codegen::compile_php_version().error_reporting_mask(),
    );
    abi::emit_store_reg_to_symbol(emitter, abi::int_result_reg(emitter), "_php_error_reporting", 0);
    let reporting_change = emitter.target.extern_symbol(crate::codegen_support::runtime::REPORTING_TEXT_INVALIDATED);
    abi::emit_store_zero_to_symbol(emitter, &reporting_change, 0);
}

#[cfg(test)]
mod handler_reset_tests {
    use super::*;
    use crate::codegen::platform::{AppleVariant, Platform, Target};

    /// Preserves both web reset paths, including main's logger teardown after shutdown callbacks.
    #[test]
    fn memoir_storage_followup_preserves_web_assembly() {
        use sha2::{Digest, Sha256};

        let mut fingerprints = Vec::new();
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for mode in 0..6 {
                for application in [false, true] {
                    let mut module = Module::new(target);
                    module.web_application = application;
                    let mut emitter = Emitter::new(target);
                    emitter.pic_data_refs = mode == 1 || mode == 2;
                    emitter.cdylib_boundary = mode == 2 || mode == 3;
                    emitter.phpext_output = mode == 4;
                    emitter.dead_strip = mode == 5;
                    emit_web_reset(&mut emitter, &module, &DataSection::new());
                    let mut labels = emitter.take_internal_labels().into_iter().collect::<Vec<_>>();
                    labels.sort();
                    let assembly = emitter.output();
                    let teardown = assembly.find("__rt_highlight_release").unwrap();
                    let reset = assembly.find("__rt_heap_bins_clear").unwrap();
                    assert!(teardown < reset, "{name} {mode} {application}");
                    let hash = Sha256::digest(format!("{assembly}\n{labels:?}"));
                    fingerprints.push(format!("{name} {mode} {application} {hash:x}"));
                }
            }
        }
        assert_eq!(fingerprints.join("\n"), include_str!("web/memoir_cstr_reset_baseline.txt").trim());
    }

    /// Weak type sources expire only after PHP shutdown callbacks and before arena addresses recycle.
    #[test]
    fn web_native_reference_sources_reset_after_callbacks_before_arena() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut module = Module::new(target);
            module.required_runtime_features.native_reference_validation = true;
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &module, &DataSection::new());
            let assembly = emitter.output();
            let callbacks = assembly.rfind("__rt_resource_inventory_reset").unwrap();
            let forget = assembly.rfind("__rt_web_forget_roots").unwrap();
            assert!(assembly.find("__rt_resource_inventory_reset").unwrap() < callbacks && callbacks < forget, "{name}");
            let reset = assembly.find("__elephc_reference_sources_reset_v1").unwrap();
            let heap = assembly.find("__rt_heap_bins_clear").unwrap();
            assert!(forget < reset && reset < heap, "{name}");
            module.required_runtime_features.native_reference_validation = false;
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &module, &DataSection::new());
            assert!(!emitter.output().contains("__elephc_reference_sources_reset_v1"), "{name}");
        }
    }

    /// Full arena reclamation accounts for outstanding blocks only after retiring the old heap.
    #[test]
    fn web_arena_reset_reconciles_allocation_counters_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_heap_arena_reset(&mut emitter);
            let asm = emitter.output();
            let heap_reset = asm.rfind("__rt_heap_bins_clear").unwrap();
            let bases = asm.find("_heap_live_bases").unwrap();
            let extent_reset = asm.rfind("_heap_off").unwrap();
            let allocs = asm.find("_gc_allocs").unwrap();
            let frees = asm.find("_gc_frees").unwrap();
            let live = asm.find("_gc_live").unwrap();
            let peak = asm.find("_gc_peak").expect("the live-byte watermark is reset per request");
            assert!(heap_reset < allocs && allocs < frees && frees < live && live < peak, "{name}");
            let startup_limit = asm.find("_heap_limit_startup").expect("the startup ceiling is restored");
            let reset_limit = asm.rfind("_heap_limit").expect("the runtime ceiling is reset");
            assert!(startup_limit < reset_limit, "{name}: the startup ceiling must feed the reset");
            assert!(bases < extent_reset, "{name}: live bases must retire before the extent resets");
            assert!(!asm.contains("__rt_heap_alloc"), "{name}");
        }
    }

    /// Saved C callbacks are released after the static and global owners, whose destructors may
    /// still reach C code that calls one, and before the heap arena is reset.
    #[test]
    fn web_reset_releases_extern_callbacks_after_global_destructors() {
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let mut module = Module::new(target);
        module.extern_decls.push(crate::ir::ExternDecl {
            name: "signal".into(),
            params: vec![crate::ir::ExternParamDecl {
                name: "handler".into(),
                ir_type: crate::ir::IrType::I64,
                php_type: PhpType::Callable,
                abi: crate::types::ExternAbiType::Callable,
            }],
            return_type: crate::ir::IrType::I64,
            return_php_type: PhpType::Int,
            return_abi: crate::types::ExternAbiType::INT64,
            link_libs: vec![],
        });
        module.data.global_names.push("probe".into());
        let mut data = DataSection::new();
        data.add_comm(ir_global_symbol("probe"), 8);
        let mut emitter = Emitter::new(target);
        emit_web_reset(&mut emitter, &module, &data);
        let asm = emitter.output();
        let release = asm.find(crate::codegen::frame::EXTERN_CALLBACK_RELEASE_LABEL).unwrap();
        let global = asm.rfind(&ir_global_symbol("probe")).unwrap();
        let server = ir_global_symbol("_SERVER");
        let superglobal = asm.find(&server).unwrap();
        let forget = asm.rfind("__rt_web_forget_roots").unwrap();
        let clear = asm.rfind(&server).unwrap();
        let heap = asm.find("__rt_heap_bins_clear").unwrap();
        assert!(global < release && superglobal < release && release < forget, "{asm}");
        assert!(forget < clear && clear < heap, "{asm}");
    }

    /// Every target releases handlers before inventory cleanup and before resetting the heap.
    #[test]
    fn web_handler_reset_precedes_heap_reset_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &Module::new(target), &DataSection::new());
            let asm = emitter.output();
            let borrowed_refs = asm.find("_rt_unmanaged_ref_borrow_top").unwrap();
            let validation_pins = asm.find("_rt_reference_validation_pins_top").unwrap();
            let magic_set_guards = asm.find("_magic_set_guard_head").unwrap();
            let saved_magic_set_guards = asm.find("_fiber_main_saved_magic_set_guard").unwrap();
            let output_level = asm.find("_ob_level").unwrap();
            let print_r_mode = asm.find("_print_r_mode").unwrap();
            let print_r_ptr = asm.find("_print_r_ptr").unwrap();
            let print_r_cap = asm.find("_print_r_cap").unwrap();
            let stream_context = asm.find("_stream_context_options").unwrap();
            let final_output_level = asm.rfind("_ob_level").unwrap();
            let final_print_r_mode = asm.rfind("_print_r_mode").unwrap();
            let final_print_r_ptr = asm.rfind("_print_r_ptr").unwrap();
            let final_print_r_cap = asm.rfind("_print_r_cap").unwrap();
            let final_stream_context = asm.rfind("_stream_context_options").unwrap();
            let inventory = asm.find("__rt_resource_inventory_reset").unwrap();
            let registrations = asm.find("__rt_stream_registry_cleanup").unwrap();
            let wrapper_table = asm.find("_user_wrappers").unwrap();
            let heap = asm.find("_heap_off").unwrap();
            for symbol in ["__rt_core_error_handler_pop", "__rt_core_exception_handler_pop", "_php_error_reporting"] {
                assert!(asm.find(symbol).unwrap() < inventory, "{target:?}: {symbol}");
            }
            assert!(borrowed_refs < inventory, "{target:?}: stale borrow state must clear first");
            assert!(validation_pins < inventory, "{target:?}: stale validation records must clear first");
            assert!(
                magic_set_guards < inventory,
                "{target:?}: stale magic-set guard state must clear first"
            );
            assert!(
                saved_magic_set_guards < inventory,
                "{target:?}: saved main magic-set guard state must clear first"
            );
            for (label, position) in [
                ("_ob_level", output_level),
                ("_print_r_mode", print_r_mode),
                ("_print_r_ptr", print_r_ptr),
                ("_print_r_cap", print_r_cap),
                ("_stream_context_options", stream_context),
            ] {
                assert!(
                    position < inventory,
                    "{target:?}: {label} must clear before cleanup can run destructors"
                );
            }
            assert!(
                inventory < registrations && registrations < wrapper_table && wrapper_table < heap,
                "{target:?}: fd-keyed tables must clear after inventory cleanup and before the heap reset"
            );
            for (label, position) in [
                ("_ob_level", final_output_level),
                ("_print_r_mode", final_print_r_mode),
                ("_print_r_ptr", final_print_r_ptr),
                ("_print_r_cap", final_print_r_cap),
                ("_stream_context_options", final_stream_context),
            ] {
                assert!(
                    inventory < position && position < heap,
                    "{target:?}: {label} must clear again after cleanup and before the heap reset"
                );
            }
            assert!(
                asm.matches("memset").count() >= 3,
                "{target:?}: fixed request-scoped tables must be cleared with memset"
            );
            let fd_tables = elephc_memoir::buffers::fd_tables::emitted_table_count(
                target.platform == Platform::MacOS,
            );
            assert_eq!(
                asm.matches("__rt_fd_table_clear").count(),
                fd_tables,
                "{target:?}: the request reset must clear every growable per-fd table on this target"
            );
            let first_fd_clear = asm.find("__rt_fd_table_clear").unwrap();
            assert!(
                inventory < first_fd_clear && first_fd_clear < heap,
                "{target:?}: per-fd tables must clear after inventory cleanup and before the heap reset"
            );
            assert!(inventory < heap, "{target:?}: handlers need the live request heap");
        }
    }

    /// Request and application shutdown retire managed static cells before resetting their heap.
    #[test]
    fn web_static_reference_bindings_retire_on_every_target() {
        let source = "<?php class WebStaticCellOwner { public static mixed $value = 41; } echo WebStaticCellOwner::$value;";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = crate::codegen::platform::Target::parse(name).unwrap();
            for application in [false, true] {
                let mut module = crate::ir_lower::tests::lower_source_at_for_target(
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

}

/// Resets one function static local: skips uninitialized slots, releases any
/// owned refcounted value, then zeroes the 16-byte value and the init marker so
/// the static's initializer re-runs on the next request.
fn emit_static_local_reset(
    emitter: &mut Emitter,
    record: &StaticLocalRecord,
    labels: &mut LabelGen,
    forget: bool,
) {
    let ty = record.php_type.codegen_repr();
    let skip_label = labels.next("skip_static");
    emitter.comment(&format!("reset static local {}", record.symbol));
    if !forget {
        abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), &record.init_symbol, 0);
        abi::emit_branch_if_int_result_zero(emitter, &skip_label);
        let drain = labels.next("drain_static_local");
        abi::emit_request_owner(emitter, &record.symbol, &ty, &drain, Some(0),
            record.is_ref_cell.then_some(elephc_memoir::cleanup::NativeOwnerRelease::ReferenceCell));
        // A callback may replace the slot. Preserve its marker for the next sweep.
        if record.is_ref_cell || ty == PhpType::Str || abi::refcount_release_helper(&ty).is_some() {
            elephc_memoir::symbol_owners::emit_branch_if_published_owner(
                emitter, &record.symbol, &skip_label, &labels.next("local_empty"));
        }
    }
    // Zero the 16-byte value slot and the init marker so the initializer re-runs.
    abi::emit_store_zero_to_symbol(emitter, &record.symbol, 0);
    abi::emit_store_zero_to_symbol(emitter, &record.symbol, 8);
    abi::emit_store_zero_to_symbol(emitter, &record.init_symbol, 0);

    emitter.label(&skip_label);
}

/// Drains a static property's owners, then restores its uninitialized marker.
fn emit_static_property_release(
    emitter: &mut Emitter,
    symbol: &str,
    php_type: &PhpType,
    labels: &mut LabelGen,
    native_validation: bool,
) {
    let ty = php_type.codegen_repr();
    if native_validation && ty == PhpType::Mixed {
        abi::emit_symbol_address(emitter, abi::int_arg_reg_name(emitter.target, 0), symbol);
        abi::emit_call_label(emitter, elephc_memoir::reference_cells::static_cells::REQUEST_RELEASE);
        return;
    }
    let skip_label = labels.next("skip_prop");
    emitter.comment(&format!("release previous static property value {}", symbol));
    // Typed static properties carry an uninitialized sentinel in the high word
    // until first written. If it is still the sentinel, the value word holds no
    // owned heap pointer, so skip the release entirely.
    abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), symbol, 8);
    emit_branch_if_equals_sentinel(emitter, &skip_label);
    let drain = labels.next("drain_static_property");
    abi::emit_request_owner(emitter, symbol, &ty, &drain,
        Some(UNINITIALIZED_TYPED_PROPERTY_SENTINEL), None);
    emitter.label(&skip_label);
}

/// Releases and zeroes one request superglobal ($_SERVER/$_GET/$_POST), whose
/// assoc-array hash lives in `_eir_global_*` storage. Guarded against a null
/// symbol (the very first request, before the prelude's first assignment) so a
/// null is never released. Zeroing is safe because the prelude reassigns the
/// symbol right after the reset, and `StoreGlobal` does not read the old value.
fn emit_superglobal_reset(emitter: &mut Emitter, symbol: &str, labels: &mut LabelGen) {
    let ty = superglobals::superglobal_type().codegen_repr();
    emitter.comment(&format!("reset request superglobal {}", symbol));
    abi::emit_request_owner(emitter, symbol, &ty, &labels.next("drain_superglobal"), None, None);
}

/// Releases and zeroes one ordinary PHP global, whose storage is a boxed Mixed cell.
fn emit_ordinary_global_reset(
    emitter: &mut Emitter,
    data: &DataSection,
    name: &str,
    symbol: &str,
    labels: &mut LabelGen,
    forget: bool,
) {
    // The written marker is request state too: a name defined by one request must not appear
    // in the next request's `$GLOBALS` projection after its payload was released.
    let marker = ir_global_written_symbol(name);
    if data.has_comm(&marker) {
        abi::emit_store_zero_to_symbol(emitter, &marker, 0);
    }
    emitter.comment(&format!("reset ordinary global {}", symbol));
    if forget {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    } else {
        abi::emit_request_owner(emitter, symbol, &PhpType::Mixed, &labels.next("drain_global"), None, None);
    }
}

/// Branches to `label` when the integer result register equals the uninitialized
/// typed-property sentinel, so an unwritten typed property is skipped.
fn emit_branch_if_equals_sentinel(emitter: &mut Emitter, label: &str) {
    let scratch = abi::temp_int_reg(emitter.target);
    abi::emit_load_int_immediate(emitter, scratch, UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(                                                // compare the property marker with the uninitialized sentinel
                &format!("cmp {}, {}", abi::int_result_reg(emitter), scratch)
            );
            emitter.instruction(&format!("b.eq {}", label));                    // skip the release when the property was never written
        }
        Arch::X86_64 => {
            emitter.instruction(                                                // compare the property marker with the uninitialized sentinel
                &format!("cmp {}, {}", abi::int_result_reg(emitter), scratch)
            );
            emitter.instruction(&format!("je {}", label));                      // skip the release when the property was never written
        }
    }
}

/// Resets the concat-buffer write offset to its process-start base (zero), so the
/// 64KB `_concat_buf` does not exhaust across many requests. `_concat_off` is
/// `.comm`-zero-initialized and nothing sets it nonzero at startup, so zero is the
/// correct base; the handler then captures this fresh base for its frame.
fn emit_concat_offset_reset(emitter: &mut Emitter) {
    emitter.comment("reset the concat-buffer write offset for the next request");
    elephc_memoir::strings::concat_cursor::emit_reset(emitter);
}
