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
//! - `__rt_web_release_roots` (also called by the request epilogue) empties each slot before
//!   releasing its old owner and repeats its pass while a destructor republishes into a slot,
//!   the same one included; the reset ends with `__rt_web_forget_roots` and sets
//!   `_web_output_discard` while it can run destructors (terminal writes only; capture works).
//! - Each reset step opens with a `web-reset step:` marker comment the ordering tests read.
//! - Function statics are zeroed (value + marker) so their initializers re-run.
//!   Raw static properties retain their old words until their initializers re-run.
//!   Optional managed Mixed bindings detach their cell and restore the uninitialized marker.

use crate::codegen::abi;
use crate::codegen::data_section::{DataSection, StaticLocalRecord};
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;
use crate::codegen_support::fd_tables::FdTable;
use crate::codegen_support::runtime::data::WEB_OUTPUT_DISCARD;
use crate::codegen::UNINITIALIZED_TYPED_PROPERTY_SENTINEL;
use crate::ir::Module;
use crate::names::{ir_global_symbol, ir_global_written_symbol};
use super::runtime_metadata::static_properties_hosting_last;
use crate::superglobals;
use crate::types::PhpType;

mod application;

/// Minimal frame: just the x29/x30 footer (AArch64) or `push rbp` (x86_64),
/// which keeps the stack 16-byte aligned across the runtime helper calls.
const RESET_FRAME_SIZE: usize = 16;

/// Frame of the roots routines: the footer, two local slots for the release pass loop, and the
/// owner taken out of a slot while it is released (padded to keep the stack 16-byte aligned).
const ROOTS_FRAME_SIZE: usize = 48;

/// Frame slot set when a release pass found a live static local or global.
const ROOTS_RELEASED_SLOT: usize = 8;

/// Frame slot counting the release passes still allowed.
const ROOTS_PASSES_LEFT_SLOT: usize = 16;

/// Frame slot holding the owner taken out of a static local or global while it is released.
const ROOTS_TAKEN_OWNER_SLOT: usize = 24;

/// Bound on the release passes: a destructor that republishes a value every time it runs stops
/// being chased here, and the final forget pass of `__rt_web_reset` zeroes what it left.
const ROOTS_MAX_PASSES: i64 = 16;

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

/// Prefix of the marker comment each `__rt_web_reset` step emits; tests read the step order
/// from these markers instead of from symbol names other code may also mention.
const RESET_STEP_MARKER: &str = "web-reset step: ";

/// Emits the unique marker comment that opens one `__rt_web_reset` step.
fn emit_reset_step(emitter: &mut Emitter, step: &str) {
    emitter.comment(&format!("{RESET_STEP_MARKER}{step}"));
}

/// Routine that runs one cycle collection with any destructor throw contained and dropped.
pub(super) const WEB_COLLECT_CYCLES_LABEL: &str = "__rt_web_collect_cycles";

/// Emits `__rt_web_collect_cycles`: one explicit cycle collection under a protected cleanup
/// call. The request epilogue calls it once the roots and the eval context are released, and
/// the reset calls it again as a backstop. Both run for every program: what a cycle can hold
/// is not only an object with a destructor but also a stream whose close finalizes a zlib
/// block, a TLS session or a user wrapper, and the reset's collection was unconditional before.
/// The reset runs before the handler arms any exception record, so a destructor throw escaping
/// the collector would end the worker; the routine drops the throw instead, as the epilogue
/// drops the throws of the destructors its other cleanups run.
///
/// The protected call is also where a cycle destructor's `exit()` lands: the throw helper aims
/// an exit at the oldest record before `_web_exit_handler`, which is this call's. The exit
/// unwound the collector without restoring its in-flight flags, and php runs no destructor
/// after it, so the routine then clears those flags, turns destruction off (the next reset
/// turns it back on) and tells the bridge the exit was answered.
fn emit_web_collect_cycles_routine(emitter: &mut Emitter) {
    let scope = crate::codegen_support::runtime::CleanupScope { arm: 0, x86: 16 };
    if emitter.target.arch == Arch::AArch64 {
        emitter.raw(".align 2");
    }
    emitter.blank();
    emitter.comment(&format!("--- runtime: {WEB_COLLECT_CYCLES_LABEL} ---"));
    emitter.label_global(WEB_COLLECT_CYCLES_LABEL);
    abi::emit_frame_prologue(emitter, ROOTS_FRAME_SIZE);
    // `begin` arms the pending flag; `finish` hands the collector its normal suppression state
    // back before the call, as the application request end does.
    scope.begin(emitter);
    scope.finish(emitter);
    scope.call(emitter, "__rt_gc_collect_cycles_explicit", false);
    scope.finish(emitter);
    let done = "__rt_web_collect_cycles_done";
    abi::emit_branch_if_int_result_zero(emitter, done);
    let value = abi::int_result_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, value, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    let exit_check = "__rt_web_collect_cycles_exit_check";
    abi::emit_branch_if_int_result_zero(emitter, exit_check);
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label(exit_check);
    emitter.bl_c("elephc_web_exit_pending");
    abi::emit_branch_if_int_result_zero(emitter, done);
    for symbol in crate::codegen_support::runtime::GC_IN_FLIGHT_FLAGS {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
    abi::emit_store_imm_to_symbol(emitter, crate::codegen_support::runtime::data::DESTRUCTORS_OFF, 0, 1);
    emitter.bl_c("elephc_web_handle_uncaught_exception");
    emitter.label(done);
    abi::emit_frame_restore(emitter, ROOTS_FRAME_SIZE);
    abi::emit_return(emitter);
}

/// Emits the `__rt_web_reset` routine for the module.
///
/// Always emitted in `--web` builds, even without statics, to reset shared request state.
/// Runs before the handler body's static-property/enum initializers, so it must
/// release previous owners; managed bindings also detach their cell before PHP cleanup.
pub(super) fn emit_web_reset(emitter: &mut Emitter, module: &Module, data: &DataSection) {
    let mut labels = LabelGen::new();
    emit_web_roots_routine(emitter, module, data, &mut labels, false);
    emit_web_roots_routine(emitter, module, data, &mut labels, true);
    emit_web_collect_cycles_routine(emitter);
    if emitter.target.arch == Arch::AArch64 {
        emitter.raw(".align 2");
    }
    emitter.blank();
    emitter.comment("--- runtime: web per-request state reset ---");
    emitter.label_global("__rt_web_reset");
    abi::emit_frame_prologue(emitter, RESET_FRAME_SIZE);

    // The request this reset ends already sent its response, and the one about to run has not
    // started: anything a destructor below prints belongs to neither, so it is dropped instead
    // of reaching the next response. Only the terminal write is dropped: a destructor's own
    // `ob_start()`/`ob_get_clean()` or `print_r($x, true)` still captures what it prints.
    emit_reset_step(emitter, "discard-output");
    abi::emit_store_imm_to_symbol(emitter, WEB_OUTPUT_DISCARD, 0, 1);
    // The previous request's handler installed the `fclose()` closer, which can run a user
    // wrapper's `stream_close()` or a filter's `onClose()`. No exception handler is armed here,
    // so a throw from one would end the worker: a stream the reset releases is closed bare, as
    // before the closer existed, and the handler installs the closer again after this reset.
    abi::emit_store_zero_to_symbol(emitter, crate::codegen_support::runtime::data::WEB_STREAM_CLOSE_SLOT, 0);
    // A collection or deep release an exit() abandoned outside the epilogue phases leaves the
    // collector's in-flight flags set; clear them before the reset releases or collects anything.
    for symbol in crate::codegen_support::runtime::GC_IN_FLIGHT_FLAGS {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
    // A request cannot legitimately finish inside a boxed-array callback or reference validation.
    // Clear both stack-backed registries before reset cleanup can run user destructors, so a
    // failed request never leaves readers scanning its retired native stack.
    abi::emit_store_zero_to_symbol(emitter, "_rt_unmanaged_ref_borrow_top", 0);
    abi::emit_store_zero_to_symbol(emitter, "_rt_reference_validation_pins_top", 0);
    // A normal or throwing `__set` call unlinks its stack-backed recursion node locally. The web
    // reset is the final backstop for non-Throwable request escapes, before the retired request
    // stack can be reused and before any reset destructor performs another property write.
    abi::emit_store_zero_to_symbol(emitter, "_magic_set_guard_head", 0);
    abi::emit_store_zero_to_symbol(emitter, "_fiber_main_saved_magic_set_guard", 0);
    // The remaining transient owners point into the request heap. Clear them before the static
    // and global cleanup below can run user destructors: a destructor that echoes, throws, or
    // performs an HTTP call must never observe a previous request's buffer or callback state.
    emit_reset_step(emitter, "early-transient-clears");
    emit_output_buffer_reset(emitter);
    emit_print_r_capture_reset(emitter);
    emit_transient_pointer_reset(emitter);
    if super::context::module_uses_pcntl_signal_handlers(module) {
        abi::emit_call_label(emitter, "__rt_pcntl_release_handlers");
    }
    // The static locals and ordinary globals are released first, as the request's epilogue
    // already did; this call only reaches what a first request or an application worker left.
    emit_reset_step(emitter, "release-roots");
    abi::emit_call_label(emitter, "__rt_web_release_roots");
    emit_reset_step(emitter, "static-properties");
    let (static_properties, hosting_tables) = static_properties_hosting_last(module);
    for (symbol, php_type) in static_properties {
        emit_static_property_release(emitter, &symbol, &php_type, &mut labels,
            module.required_runtime_features.native_reference_validation);
    }
    // Request superglobals ($_SERVER/$_GET/$_POST) live in `_eir_global_*` symbol
    // storage and are reassigned by the web prelude every request. Reset them here
    // so stale request arrays are gone before the next prelude builds replacements.
    emit_reset_step(emitter, "superglobals");
    for name in superglobals::SUPERGLOBALS {
        emit_superglobal_reset(emitter, &ir_global_symbol(name), &mut labels);
    }
    // A hosted extension ends the previous request (RSHUTDOWN) once its destructors have run,
    // while the tables and callbacks it may still call back into are alive; the tables go right
    // after, as php-src frees request memory after RSHUTDOWN, in the main epilogue's order.
    if super::block_emit::module_hosts_php_ext(module) {
        let symbol = emitter.target.extern_symbol(super::block_emit::HOSTED_REQUEST_SHUTDOWN);
        abi::emit_call_label(emitter, &symbol);
    }
    for (symbol, php_type) in hosting_tables {
        emit_static_property_release(emitter, &symbol, &php_type, &mut labels,
            module.required_runtime_features.native_reference_validation);
    }
    // Last owner teardown, as in the main epilogue: a destructor above, or an engine object a
    // hosting table released, may still reach C code that calls a saved callback.
    if super::frame::module_binds_extern_callbacks(module) {
        abi::emit_call_label(emitter, super::frame::EXTERN_CALLBACK_RELEASE_LABEL);
    }

    // Clear every lazy enum case slot so request N+1 re-materializes its cases on
    // demand instead of reusing request N's object. This keeps the pre-existing
    // per-request lifecycle: the handler prologue used to re-run the eager enum
    // initializers and overwrite each slot every request, so a case object never
    // spanned two requests. Carrying the pointer over instead would be a new
    // hazard, because the per-request local cleanup can release a case that
    // reached a top-level local.
    emit_reset_step(emitter, "enum-slots");
    super::enum_singletons::emit_enum_slot_resets(emitter, module);

    // Every root of the previous request is released above, so an object that only a
    // reference cycle keeps alive is garbage. PHP destructs it at request shutdown; a
    // collection here runs its destructor (a PDO connection closes) before the arena
    // wipe, instead of leaking its native resources into the next request.
    // A shutdown function registered after the request's run (by a destructor) never runs, as in
    // php-src; drop its owners while their destructors can still run, and rearm the queue.
    emit_reset_step(emitter, "shutdown-functions");
    abi::emit_call_label(emitter, "__rt_shutdown_release");
    // php-src drops the tick functions and resets the tick counter at the end of each request.
    // The handler epilogue does so inside the request; this is the backstop for the paths that
    // skip it.
    abi::emit_call_label(emitter, "__rt_tick_release");
    // The request's epilogue already collected its cycles; this backstop reaches what a
    // destructor run since then left, under a protected call: no handler is armed this early,
    // so a destructor throw must not unwind out of the reset.
    emit_reset_step(emitter, "cycle-collection");
    abi::emit_call_label(emitter, WEB_COLLECT_CYCLES_LABEL);

    emit_concat_offset_reset(emitter);
    emit_reset_step(emitter, "core-handlers");
    emit_core_handler_reset(emitter);
    emit_reset_step(emitter, "resource-inventory");
    abi::emit_call_label(emitter, "__rt_resource_inventory_reset");
    abi::emit_call_label(emitter, "__rt_stream_registry_cleanup");
    // The string `strtok()` holds lives in the arena reset below: forget it first.
    abi::emit_call_label(emitter, "__rt_strtok_release");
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
    // php-src's date extension frees the request's default timezone (`DATEG(timezone)`) at
    // RSHUTDOWN, so the next request starts from the startup default again.
    emit_reset_step(emitter, "timezone");
    abi::emit_call_label(emitter, "__rt_tz_request_reset");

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
    // and all later cleanup has finished consuming them. No step from here on runs PHP code,
    // so nothing can publish a request pointer after these clears (and a stream opened here
    // would never be closed: its inventory node lives in the arena reset below).
    // A destructor above may have stored a new value into a static local or a global the
    // release pass had already emptied: forget those slots (their storage goes with the arena),
    // so the next request never reads, or releases again, a reclaimed pointer.
    emit_reset_step(emitter, "forget-roots");
    abi::emit_call_label(emitter, "__rt_web_forget_roots");
    emit_reset_step(emitter, "final-transient-clears");
    emit_output_buffer_reset(emitter);
    emit_print_r_capture_reset(emitter);
    emit_transient_pointer_reset(emitter);
    emit_reset_step(emitter, "request-tables");
    emit_extension_request_state_reset(emitter);
    emit_cstr_buffer_reset(emitter);
    if module.required_runtime_features.native_reference_validation {
        let entry = emitter.target.extern_symbol("__elephc_reference_sources_reset_v1");
        abi::emit_call_label(emitter, &entry);
        abi::emit_branch_if_int_result_nonzero(emitter, "__rt_reference_sources_failure");
    }
    emit_reset_step(emitter, "heap-arena");
    emit_heap_arena_reset(emitter);
    emit_reset_step(emitter, "restore-output");
    abi::emit_store_zero_to_symbol(emitter, WEB_OUTPUT_DISCARD, 0);
    // Every owner of the previous request is gone: destruction may run again (an exit() in a
    // request-end destructor had turned it off for the rest of that request's teardown).
    abi::emit_store_zero_to_symbol(emitter, crate::codegen_support::runtime::data::DESTRUCTORS_OFF, 0);
    if module.web_application {
        abi::emit_store_imm_to_symbol(emitter, "_gc_candidates_enabled", 0, 1);
        abi::emit_symbol_address(emitter, abi::int_result_reg(emitter), "__rt_web_candidate_roots");
        abi::emit_store_reg_to_symbol(emitter, abi::int_result_reg(emitter), "_gc_candidate_root_scan_fn", 0);
    }
    abi::emit_call_label(emitter, "__rt_gc_request_start");

    abi::emit_frame_restore(emitter, RESET_FRAME_SIZE);
    abi::emit_return(emitter);
    if module.web_application {
        application::emit(emitter, module, data);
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
    abi::emit_frame_prologue(emitter, ROOTS_FRAME_SIZE);
    let pass = labels.next("roots_pass");
    if !forget {
        // A destructor one pass runs can store a new value into a slot the pass already
        // released (a static local or a global): pass again until one releases nothing, so the
        // republished owners die in this request too instead of outliving the arena reset.
        abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), ROOTS_MAX_PASSES);
        abi::store_at_offset(emitter, abi::int_result_reg(emitter), ROOTS_PASSES_LEFT_SLOT);
        emitter.label(&pass);
        abi::emit_store_zero_to_local_slot(emitter, ROOTS_RELEASED_SLOT);
    }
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
    }
    if !forget {
        let done = labels.next("roots_settled");
        let result = abi::int_result_reg(emitter);
        abi::load_at_offset(emitter, result, ROOTS_RELEASED_SLOT);
        abi::emit_branch_if_int_result_zero(emitter, &done);
        abi::load_at_offset(emitter, result, ROOTS_PASSES_LEFT_SLOT);
        match emitter.target.arch {
            Arch::AArch64 => emitter.instruction("sub x0, x0, #1"),             // one release pass fewer is still allowed
            Arch::X86_64 => emitter.instruction("sub rax, 1"),                  // one release pass fewer is still allowed
        }
        abi::store_at_offset(emitter, result, ROOTS_PASSES_LEFT_SLOT);
        abi::emit_branch_if_int_result_nonzero(emitter, &pass);
        emitter.label(&done);
    }
    abi::emit_frame_restore(emitter, ROOTS_FRAME_SIZE);
    abi::emit_return(emitter);
}

/// Records, in the roots routine's frame, that the current pass found a live slot.
fn emit_mark_root_released(emitter: &mut Emitter) {
    let scratch = abi::int_result_reg(emitter);
    abi::emit_load_int_immediate(emitter, scratch, 1);
    abi::store_at_offset(emitter, scratch, ROOTS_RELEASED_SLOT);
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
    for symbol in [
        "_ob_level",
        "_ob_in_handler",
        "_ob_flushing",
        "_ob_implicit_flush",
    ] {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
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
    abi::emit_store_zero_to_symbol(emitter, "_print_r_mode", 0);
    abi::emit_store_zero_to_symbol(emitter, "_print_r_off", 0);
    abi::emit_store_zero_to_symbol(emitter, "_print_r_ptr", 0);
    abi::emit_store_zero_to_symbol(emitter, "_print_r_cap", 0);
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
    for symbol in [
        "_stream_context_options",
        "_stream_notification_callback",
        "_exc_value",
        "_exc_handler_top",
        "_exc_call_frame_top",
        "_hash_write_guard_top",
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
        "_ser_value_counter",
        "_ser_legacy_active",
        "_unser_legacy_active",
        "_ser_obj_count",
        "_unser_count",
        "_unser_active",
        // An aborted unserialize() (a throwing `__wakeup`/`__unserialize`, an exit) leaves its
        // parser context, its deferred hydration owners and its `allowed_classes` list behind;
        // all of them point into the arena the reset reclaims.
        "_unser_context",
        "_unser_temporaries",
        "_unser_allowed_list",
        "_unser_allowed_list_mixed",
        "_unser_depth",
        // An aborted var_dump() walk leaves its indentation and its recursion stack depth.
        "_vd_indent",
        "_vd_seen_n",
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
    for (symbol, byte_len) in crate::codegen_support::runtime::data::WEB_RESET_FIXED_TABLES {
        emit_zero_symbol_bytes(emitter, symbol, byte_len);
    }
    // Read-ahead entries own libc blocks: free them before the entries are zeroed below, so a
    // leaked filtered stream neither leaks its block nor hands buffered bytes to the next request.
    abi::emit_call_label(emitter, "__rt_ra_release_all");
    // Growable per-fd tables: zero every allocated entry, keeping the block for reuse.
    for table in FdTable::ALL {
        if !table.exists_on(emitter.target) {
            continue;
        }
        let arg = abi::int_arg_reg_name(emitter.target, 0);
        abi::emit_symbol_address(emitter, arg, table.symbol());
        abi::emit_call_label(emitter, "__rt_fd_table_clear");
    }
    // The clear above also dropped the standard streams' php:// marks; restore them.
    crate::codegen_support::fd_tables::emit_mark_standard_streams(emitter);
}

/// Zero-fills one request-state symbol through libc `memset`.
///
/// The tables above are up to 4 KiB each and run on every web request. A byte-at-a-time loop
/// would add thousands of generated instructions and stores per request; one optimized libc call
/// keeps the reset proportional to its actual size. `__rt_web_reset` already owns a 16-byte frame,
/// so the call site keeps the C ABI's stack alignment on every supported target.
fn emit_zero_symbol_bytes(emitter: &mut Emitter, symbol: &str, byte_len: usize) {
    debug_assert!(byte_len > 0);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x0", symbol);
            abi::emit_load_int_immediate(emitter, "x1", 0);
            abi::emit_load_int_immediate(emitter, "x2", byte_len as i64);
            emitter.bl_c("memset");
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "rdi", symbol);
            emitter.instruction("xor esi, esi");                                // zero-fill byte for the memset call
            abi::emit_load_int_immediate(emitter, "rdx", byte_len as i64);
            emitter.bl_c("memset");
        }
    }
}

/// Restores the growable C-string buffers to their inline storage before the
/// request heap is reclaimed, so the next request cannot reuse a heap pointer
/// that now belongs to a different allocation.
fn emit_cstr_buffer_reset(emitter: &mut Emitter) {
    let scratch = abi::symbol_scratch_reg(emitter);
    abi::emit_symbol_address(emitter, scratch, "_cstr_buf");
    abi::emit_store_reg_to_symbol(emitter, scratch, "_cstr_base", 0);
    abi::emit_store_imm_to_symbol(emitter, "_cstr_cap", 0, 4096);
    abi::emit_symbol_address(emitter, scratch, "_cstr_buf2");
    abi::emit_store_reg_to_symbol(emitter, scratch, "_cstr2_base", 0);
    abi::emit_store_imm_to_symbol(emitter, "_cstr2_cap", 0, 4096);
}

/// Drains both handler stacks and their eval owners while the request heap is still valid.
fn emit_core_handler_reset(emitter: &mut Emitter) {
    let again = "__rt_web_reset_core_handlers";
    emitter.label(again);
    for kind in ["error", "exception"] {
        let next = format!("__rt_web_reset_{kind}_handler");
        emitter.label(&next);
        abi::emit_call_label(emitter, &format!("__rt_core_{kind}_handler_pop"));
        abi::emit_load_symbol_to_reg(
            emitter, abi::int_result_reg(emitter), &format!("_php_{kind}_handler_stack"), 0,
        );
        abi::emit_branch_if_int_result_nonzero(emitter, &next);
    }
    // The final pop can restore a bottom registration. Destructors can also
    // register a handler of either kind, so drain again until all owners are gone.
    for kind in ["error", "exception"] {
        for suffix in ["stack", "value", "callable", "context", "context_release"] {
            abi::emit_load_symbol_to_reg(
                emitter, abi::int_result_reg(emitter), &format!("_php_{kind}_handler_{suffix}"), 0,
            );
            abi::emit_branch_if_int_result_nonzero(emitter, again);
        }
    }
    abi::emit_store_zero_to_symbol(emitter, "_php_error_handler_mask", 0);
    abi::emit_load_int_immediate(
        emitter, abi::int_result_reg(emitter),
        crate::codegen::compile_php_version().error_reporting_mask(),
    );
    abi::emit_store_reg_to_symbol(emitter, abi::int_result_reg(emitter), "_php_error_reporting", 0);
    let reporting_change = emitter.target.extern_symbol(crate::codegen_support::runtime::REPORTING_TEXT_INVALIDATED);
    abi::emit_store_zero_to_symbol(emitter, &reporting_change, 0);
}

/// Restores request-local cycle-collector controls and counters to process-start defaults.
fn emit_gc_state_reset(emitter: &mut Emitter) {
    emitter.comment("reset cycle collector controls and counters for the next request");
    abi::emit_call_label(emitter, "__rt_gc_drop_pins");
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 1);
    abi::emit_store_reg_to_symbol(
        emitter,
        abi::int_result_reg(emitter),
        "_gc_enabled",
        0,
    );
    for symbol in crate::codegen_support::runtime::GC_IN_FLIGHT_FLAGS {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
    for symbol in [
        "_gc_pending_throw",
        "_free_pending",
        "_cmp_guard_obj",
        "_cmp_guard_depth",
        "_gc_runs",
        "_gc_collected",
        "_gc_safe_point_credit",
        "_gc_safe_point_live_limit",
    ] {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
}

/// Resets the PHP heap arena to a pristine bump-only state: `_heap_off = 0`, an empty
/// ordered free list, and empty exact size-class bins. Emitted as the final step of the
/// per-request `__rt_web_reset`, so the whole arena is reclaimed at once after every
/// refcounted per-request value has already been released above. Valid only under
/// `--web` full-reset semantics — nothing in the PHP arena legitimately survives a
/// request; Rust-side state (the PDO persistent-connection pool, bridge result cells)
/// lives outside `_heap_buf` and is unaffected.
fn emit_heap_arena_reset(emitter: &mut Emitter) {
    emitter.comment("reset the PHP heap arena to pure-bump allocation for the next request");
    crate::codegen_support::runtime::emit_heap_live_bases_reset(emitter);
    abi::emit_store_zero_to_symbol(emitter, "_heap_off", 0);
    abi::emit_store_zero_to_symbol(emitter, "_heap_free_list", 0);
    abi::emit_call_label(emitter, "__rt_heap_bins_clear");
    // A request that called `ini_set('memory_limit', …)` moved `_heap_limit`; the next
    // request must start from the compile-time ceiling again, exactly like PHP's INI reset.
    abi::emit_load_symbol_to_reg(
        emitter,
        abi::int_result_reg(emitter),
        "_heap_limit_startup",
        0,
    );
    abi::emit_store_reg_to_symbol(
        emitter,
        abi::int_result_reg(emitter),
        "_heap_limit",
        0,
    );
    // Bulk reclamation also retires every block that remained after typed cleanup.
    // Keep cumulative allocation totals, but do not carry their live footprint into a new arena.
    let value = abi::int_result_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, value, "_gc_allocs", 0);
    abi::emit_store_reg_to_symbol(emitter, value, "_gc_frees", 0);
    abi::emit_store_zero_to_symbol(emitter, "_gc_live", 0);
    // Bridge allocations are released by their owners' destructors, but a request that dies
    // mid-call must not leave its charge behind for the next one.
    abi::emit_store_zero_to_symbol(emitter, "_bridge_live", 0);
    // `memory_get_peak_usage()` is per request in PHP, so its watermark starts over with the arena.
    abi::emit_store_zero_to_symbol(emitter, "_gc_peak", 0);
    abi::emit_store_zero_to_symbol(emitter, "_bridge_peak", 0);
    abi::emit_store_zero_to_symbol(emitter, "_gc_peak_all", 0);
    abi::emit_store_zero_to_symbol(emitter, "_bridge_live_max", 0);
}

#[cfg(test)]
mod handler_reset_tests {
    use super::*;
    use crate::codegen::platform::{Platform, Target};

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
            let callbacks = assembly.find("__rt_resource_inventory_reset").unwrap();
            let reset = assembly.find("__elephc_reference_sources_reset_v1").unwrap();
            let heap = assembly.find("__rt_heap_bins_clear").unwrap();
            assert!(callbacks < reset && reset < heap, "{name}");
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
        let superglobal = asm.rfind(&ir_global_symbol("_SERVER")).unwrap();
        let heap = asm.find("__rt_heap_bins_clear").unwrap();
        assert!(global < release && superglobal < release && release < heap, "{asm}");
    }

    /// Splits the `__rt_web_reset` routine into its marked steps, in emission order, each with
    /// the assembly it emits up to the next marker.
    fn reset_steps(asm: &str) -> Vec<(String, String)> {
        let body = asm.split_once("__rt_web_reset:").expect("reset routine").1;
        let mut steps: Vec<(String, String)> = Vec::new();
        for line in body.lines() {
            if let Some((_, step)) = line.split_once(RESET_STEP_MARKER) {
                steps.push((step.trim().to_string(), String::new()));
            } else if let Some((_, text)) = steps.last_mut() {
                text.push_str(line);
                text.push('\n');
            }
        }
        steps
    }

    /// Returns the position of the step named `name`, failing when the reset never emits it.
    fn step_index(steps: &[(String, String)], name: &str) -> usize {
        steps.iter().position(|(step, _)| step == name).unwrap_or_else(|| panic!("missing step {name}"))
    }

    /// Every target runs the reset steps in their required order: output is discarded first,
    /// the transient pointers clear before any destructor can run, the destructor-running steps
    /// come before the resource inventory, the forget pass and the final clears follow every
    /// step that can run PHP code, and the heap arena goes last.
    #[test]
    fn web_reset_steps_run_in_order_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut module = Module::new(target);
            module.required_runtime_features.eval_bridge = true;
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &module, &DataSection::new());
            let steps = reset_steps(&emitter.output());
            let order = [
                "discard-output", "early-transient-clears", "release-roots", "static-properties",
                "superglobals", "enum-slots", "shutdown-functions", "cycle-collection", "core-handlers",
                "resource-inventory", "timezone", "forget-roots", "final-transient-clears",
                "request-tables", "heap-arena", "restore-output",
            ];
            let positions: Vec<usize> = order.iter().map(|step| step_index(&steps, step)).collect();
            assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "{name}: {:?}",
                steps.iter().map(|(step, _)| step.as_str()).collect::<Vec<_>>());
            assert_eq!(steps.len(), order.len(), "{name}: every step is checked");
        }
    }

    /// Both transient clears zero every request pointer and counter, the early one before any
    /// destructor runs and the final one after the last step that can run PHP code.
    #[test]
    fn web_reset_clears_transient_state_twice_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &Module::new(target), &DataSection::new());
            let steps = reset_steps(&emitter.output());
            for step in ["early-transient-clears", "final-transient-clears"] {
                let text = &steps[step_index(&steps, step)].1;
                for symbol in [
                    "_ob_level", "_ob_in_handler", "_print_r_mode", "_print_r_ptr", "_print_r_cap",
                    "_stream_context_options", "_exc_value", "_unser_active", "_unser_context",
                    "_unser_temporaries", "_unser_allowed_list", "_unser_allowed_list_mixed",
                    "_unser_depth", "_vd_indent", "_vd_seen_n",
                ] {
                    let cleared = text.lines().any(|line| line.contains(symbol)
                        && !line.contains(&format!("{symbol}_")));
                    assert!(cleared, "{name}: {step} must clear {symbol}");
                }
            }
            let tables = &steps[step_index(&steps, "request-tables")].1;
            for (symbol, _) in crate::codegen_support::runtime::data::WEB_RESET_FIXED_TABLES {
                let at = tables.find(symbol).unwrap_or_else(|| panic!("{name}: {symbol} not cleared"));
                assert!(tables[at..].contains("memset"), "{name}: {symbol} is cleared with memset");
            }
            let fd_tables = crate::codegen_support::fd_tables::FdTable::ALL
                .iter()
                .filter(|table| table.exists_on(target))
                .count();
            assert_eq!(tables.matches("__rt_fd_table_clear").count(), fd_tables,
                "{name}: the request reset must clear every growable per-fd table on this target");
            let early = &steps[step_index(&steps, "early-transient-clears")].1;
            for symbol in ["_rt_unmanaged_ref_borrow_top", "_magic_set_guard_head"] {
                assert!(!early.contains(symbol), "{name}: {symbol} clears in the registry prelude");
            }
            let discard = &steps[step_index(&steps, "discard-output")].1;
            for symbol in [
                "_rt_unmanaged_ref_borrow_top", "_rt_reference_validation_pins_top",
                "_magic_set_guard_head", "_fiber_main_saved_magic_set_guard",
            ] {
                assert!(discard.contains(symbol), "{name}: {symbol} clears before any destructor");
            }
            let handlers = &steps[step_index(&steps, "core-handlers")].1;
            for symbol in ["__rt_core_error_handler_pop", "__rt_core_exception_handler_pop", "_php_error_reporting"] {
                assert!(handlers.contains(symbol), "{name}: {symbol} runs before the inventory cleanup");
            }
            assert!(steps[step_index(&steps, "heap-arena")].1.contains("_heap_off"), "{name}");
        }
    }

    /// Output a reset-time destructor prints is discarded: the reset raises the web discard flag
    /// first and lowers it only after the heap arena reset, once no PHP code can run. It never
    /// touches the fatal-report route, whose discard would also defeat `ob_*` and `print_r`
    /// capture (the route is checked before the capture branches; the web flag after them).
    #[test]
    fn web_reset_discards_output_while_destructors_can_run() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &Module::new(target), &DataSection::new());
            let asm = emitter.output();
            assert!(!asm.contains("_rt_fatal_route"), "{name}: the reset must not borrow the fatal route");
            let steps = reset_steps(&asm);
            assert!(steps[step_index(&steps, "discard-output")].1.contains(WEB_OUTPUT_DISCARD), "{name}");
            assert!(steps[step_index(&steps, "restore-output")].1.contains(WEB_OUTPUT_DISCARD), "{name}");
            for (step, text) in &steps {
                if step != "discard-output" && step != "restore-output" {
                    assert!(!text.contains(WEB_OUTPUT_DISCARD), "{name}: {step} must not touch the flag");
                }
            }
        }
    }

    /// Before releasing anything, the reset uninstalls the `fclose()` closer (a user wrapper's
    /// `stream_close()` would run with no handler armed, and a throw would end the worker) and
    /// clears the collector's in-flight flags (an exit() that abandoned a collection outside the
    /// epilogue would make the backstop return at once). It turns destruction back on only in
    /// its last step, so an exit() in a request-end destructor keeps every later destructor of
    /// that request's teardown from running, the reset's own releases included.
    #[test]
    fn web_reset_closes_bare_clears_the_collector_and_restores_destruction_last() {
        let slot = crate::codegen_support::runtime::data::WEB_STREAM_CLOSE_SLOT;
        let off = crate::codegen_support::runtime::data::DESTRUCTORS_OFF;
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &Module::new(target), &DataSection::new());
            let steps = reset_steps(&emitter.output());
            let first = &steps[step_index(&steps, "discard-output")].1;
            assert!(first.contains(slot), "{name}: the closer is uninstalled before any release");
            for flag in crate::codegen_support::runtime::GC_IN_FLIGHT_FLAGS {
                assert!(first.contains(flag), "{name}: {flag} clears before the backstop collection");
            }
            assert!(step_index(&steps, "discard-output") < step_index(&steps, "cycle-collection"), "{name}");
            assert!(steps[step_index(&steps, "restore-output")].1.contains(off), "{name}");
            for (step, text) in &steps {
                if step != "restore-output" {
                    assert!(!text.contains(off), "{name}: {step} must not turn destruction back on");
                }
            }
        }
    }

    /// A cycle destructor's `exit()` lands in the collection routine's protected call (the
    /// oldest record before `_web_exit_handler`), never at the handler's exit landing: after the
    /// call the routine asks the bridge whether an exit is unwinding and, if so, clears the
    /// collector's in-flight flags, turns destruction off and answers the exit, on every target.
    #[test]
    fn web_collect_cycles_answers_an_exit_that_lands_in_its_protected_call() {
        let off = crate::codegen_support::runtime::data::DESTRUCTORS_OFF;
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &Module::new(target), &DataSection::new());
            let asm = emitter.output();
            let routine = asm.split_once(&format!("{WEB_COLLECT_CYCLES_LABEL}:")).unwrap().1
                .split_once("__rt_web_reset:").unwrap().0;
            let call = routine.find("__rt_cleanup_call").expect("protected collection");
            let pending = routine.find("elephc_web_exit_pending").unwrap_or_else(|| panic!("{name}: exit check"));
            let answered = routine.find("elephc_web_handle_uncaught_exception").unwrap_or_else(|| panic!("{name}: exit answer"));
            let disabled = routine.find(off).unwrap_or_else(|| panic!("{name}: destruction off"));
            assert!(call < pending && pending < disabled && disabled < answered, "{name}");
            let exit_path = &routine[pending..answered];
            for flag in crate::codegen_support::runtime::GC_IN_FLIGHT_FLAGS {
                assert!(exit_path.contains(flag), "{name}: the exit path clears {flag}");
            }
        }
    }

    /// The release routine repeats its pass while a pass found a live slot (a destructor may
    /// republish into a slot already released), bounded; the forget routine releases nothing.
    #[test]
    fn web_release_roots_repeats_until_a_pass_releases_nothing() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut module = Module::new(target);
            module.data.global_names.push("probe".into());
            let mut data = DataSection::new();
            data.add_comm(ir_global_symbol("probe"), 8);
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &module, &data);
            let asm = emitter.output();
            let release = asm.split_once("__rt_web_release_roots:").unwrap().1
                .split_once("__rt_web_forget_roots:").unwrap().0;
            let pass = release.lines().find(|line| line.trim_start().starts_with("__rt_web_reset_roots_pass_"))
                .expect("pass label").trim().trim_end_matches(':').to_string();
            let back_edge = release.lines().filter(|line| line.contains(&pass)).count();
            assert_eq!(back_edge, 2, "{name}: the pass label and one branch back to it");
            assert!(release.contains(&format!("#{ROOTS_MAX_PASSES}")) || release.contains(&format!(", {ROOTS_MAX_PASSES}")),
                "{name}: the passes are bounded");
            let forget = asm.split_once("__rt_web_forget_roots:").unwrap().1
                .split_once(&format!("{WEB_COLLECT_CYCLES_LABEL}:")).unwrap().0;
            assert!(!forget.contains("__rt_decref"), "{name}: forgetting releases nothing");
            assert!(!forget.contains("roots_pass"), "{name}: forgetting runs one pass");
        }
    }

    /// Every program collects cycles at the request end and again in the reset: a stream only a
    /// cycle keeps alive must be closed like `fclose()` closes it even when no class declares a
    /// destructor. The collection is protected and drops a destructor throw.
    #[test]
    fn web_cycle_collection_runs_for_every_program_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_web_reset(&mut emitter, &Module::new(target), &DataSection::new());
            let asm = emitter.output();
            let routine = asm.split_once(&format!("{WEB_COLLECT_CYCLES_LABEL}:")).unwrap().1
                .split_once("__rt_web_reset:").unwrap().0;
            assert!(routine.contains("__rt_cleanup_call"), "{name}: the collection is protected");
            assert!(routine.contains("__rt_decref_any"), "{name}: a destructor throw is dropped");
            let steps = reset_steps(&asm);
            assert!(steps[step_index(&steps, "cycle-collection")].1.contains(WEB_COLLECT_CYCLES_LABEL), "{name}");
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
    // Guard on the init marker: a zero marker means the initializer never ran
    // this process, so the value slot is still all-zero `.comm` storage and there
    // is nothing to release or zero. This also keeps us from releasing garbage.
    abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), &record.init_symbol, 0);
    abi::emit_branch_if_int_result_zero(emitter, &skip_label);

    if !forget {
        emit_mark_root_released(emitter);
        if record.is_ref_cell {
            // The slot owns a managed cell, whatever type its payload has.
            let cell = abi::int_result_reg(emitter);
            abi::emit_load_symbol_to_reg(emitter, cell, &record.symbol, 0);
            abi::store_at_offset(emitter, cell, ROOTS_TAKEN_OWNER_SLOT);
        } else {
            emit_take_symbol_owner(emitter, &record.symbol, &ty);
        }
    }
    // Zero the 16-byte value slot and the init marker so the initializer re-runs. This happens
    // before the release below: a destructor that stores into this same static then publishes a
    // fresh owner the next pass releases, instead of one this reset would wipe.
    abi::emit_store_zero_to_symbol(emitter, &record.symbol, 0);
    abi::emit_store_zero_to_symbol(emitter, &record.symbol, 8);
    abi::emit_store_zero_to_symbol(emitter, &record.init_symbol, 0);
    if !forget {
        if record.is_ref_cell {
            abi::load_at_offset(emitter, abi::int_result_reg(emitter), ROOTS_TAKEN_OWNER_SLOT);
            abi::emit_call_label(emitter, "__rt_reference_cell_release");
        } else {
            emit_release_taken_owner(emitter, &ty);
        }
    }

    emitter.label(&skip_label);
}

/// Releases the previous value of one refcounted static class property without
/// zeroing it: the handler body's re-run initializer overwrites both the value
/// and the typed-property sentinel after this reset, so only the old owner needs
/// releasing to avoid a per-request leak. Skips the uninitialized sentinel so a
/// sentinel is never released as if it were a heap pointer. Optional managed Mixed
/// bindings instead detach their cell and restore the marker before its child cleanup.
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
        abi::emit_call_label(emitter, "__rt_reference_static_mixed_release");
        return;
    }
    let skip_label = labels.next("skip_prop");
    emitter.comment(&format!("release previous static property value {}", symbol));
    // Typed static properties carry an uninitialized sentinel in the high word
    // until first written. If it is still the sentinel, the value word holds no
    // owned heap pointer, so skip the release entirely.
    abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), symbol, 8);
    emit_branch_if_equals_sentinel(emitter, &skip_label);
    emit_release_symbol_value(emitter, symbol, &ty);
    emitter.label(&skip_label);
}

/// Releases and zeroes one request superglobal ($_SERVER/$_GET/$_POST), whose
/// assoc-array hash lives in `_eir_global_*` storage. Guarded against a null
/// symbol (the very first request, before the prelude's first assignment) so a
/// null is never released. Zeroing is safe because the prelude reassigns the
/// symbol right after the reset, and `StoreGlobal` does not read the old value.
fn emit_superglobal_reset(emitter: &mut Emitter, symbol: &str, labels: &mut LabelGen) {
    let ty = superglobals::superglobal_type().codegen_repr();
    let skip_label = labels.next("skip_superglobal");
    emitter.comment(&format!("reset request superglobal {}", symbol));
    abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), symbol, 0);
    abi::emit_branch_if_int_result_zero(emitter, &skip_label);
    emit_release_symbol_value(emitter, symbol, &ty);
    abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    emitter.label(&skip_label);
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
    let ty = PhpType::Mixed;
    let skip_label = labels.next("skip_global");
    // The written marker is request state too: a name defined by one request must not appear
    // in the next request's `$GLOBALS` projection after its payload was released.
    let marker = ir_global_written_symbol(name);
    if data.has_comm(&marker) {
        abi::emit_store_zero_to_symbol(emitter, &marker, 0);
    }
    emitter.comment(&format!("reset ordinary global {}", symbol));
    abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), symbol, 0);
    abi::emit_branch_if_int_result_zero(emitter, &skip_label);
    if !forget {
        emit_mark_root_released(emitter);
        emit_take_symbol_owner(emitter, symbol, &ty);
    }
    // Empty the slot before its old owner dies: a destructor that assigns this same global again
    // publishes a fresh owner the next pass releases.
    abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    if !forget {
        emit_release_taken_owner(emitter, &ty);
    }
    emitter.label(&skip_label);
}

/// Moves the owner word of the refcounted value stored at `symbol` (offset 0) into the roots
/// routine's frame, so the caller can empty the slot before the owner is released.
fn emit_take_symbol_owner(emitter: &mut Emitter, symbol: &str, ty: &PhpType) {
    if !owner_needs_release(ty) {
        return;
    }
    let owner = abi::int_result_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, owner, symbol, 0);
    abi::store_at_offset(emitter, owner, ROOTS_TAKEN_OWNER_SLOT);
}

/// Releases the owner [`emit_take_symbol_owner`] moved into the frame, with the release shape
/// [`emit_release_symbol_value`] uses for the same type.
fn emit_release_taken_owner(emitter: &mut Emitter, ty: &PhpType) {
    if !owner_needs_release(ty) {
        return;
    }
    abi::load_at_offset(emitter, abi::int_result_reg(emitter), ROOTS_TAKEN_OWNER_SLOT);
    match ty {
        PhpType::Str => abi::emit_call_label(emitter, "__rt_heap_free_safe"),
        other => abi::emit_decref_if_refcounted(emitter, other),
    }
}

/// Returns whether a slot of this type owns a heap value a release must drop: a string payload,
/// a callable descriptor, or another refcounted kind.
fn owner_needs_release(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Str | PhpType::Callable) || ty.is_refcounted()
}

/// Releases the owned refcounted value currently stored at `symbol` (offset 0).
///
/// Mirrors the function-epilogue cleanup shapes: strings free their payload via
/// the validating heap-free helper, callables release their descriptor, and
/// other refcounted kinds decref through the type-specific helper. Non-refcounted
/// types (int/bool/float/tagged scalar) own no heap value and are a no-op here.
fn emit_release_symbol_value(emitter: &mut Emitter, symbol: &str, ty: &PhpType) {
    match ty {
        PhpType::Str => {
            // Load the string pointer into the result register and free it. The
            // validating free safely ignores null and non-heap pointers.
            abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), symbol, 0);
            abi::emit_call_label(emitter, "__rt_heap_free_safe");
        }
        PhpType::Callable => {
            abi::emit_load_symbol_to_result(emitter, symbol, ty);
            abi::emit_decref_if_refcounted(emitter, ty);
        }
        other if other.is_refcounted() => {
            abi::emit_load_symbol_to_result(emitter, symbol, other);
            abi::emit_decref_if_refcounted(emitter, other);
        }
        _ => {}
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
    abi::emit_store_zero_to_symbol(emitter, "_concat_off", 0);
}
