//! Purpose:
//! Retires application-worker roots while keeping PHP cleanup callbacks and catches valid.
//!
//! Called from:
//! - The generated application lifecycle shutdown entry.
//!
//! Key details:
//! - Each root is detached before protected release, including throwing destructors.
//! - Superglobals stay valid arrays until PHP callbacks finish.
//! - The process owns the final arena reclamation; live exception frames are never reset.

use super::*;

/// Finishes all root releases before returning a possible cleanup exception to the PHP adapter.
pub(super) fn emit(emitter: &mut Emitter, module: &Module, data: &DataSection) {
    let entry = emitter.target.extern_symbol("elephc_web_application_shutdown_cleanup");
    emitter.label_global(&entry);
    abi::emit_frame_prologue(emitter, 64);
    // A worker-mode application runs register_shutdown_function() callbacks once, when the worker
    // ends, while every application owner is still alive.
    abi::emit_shutdown_functions_call(emitter, false);
    let scope = Scope { arm: 0, x86: 16 };
    let value = abi::int_result_reg(emitter);
    scope.begin(emitter);
    // -- detach persistent roots before their destructors can reenter application code --
    for (index, record) in data.static_locals().iter().enumerate() {
        let skip = format!("__rt_web_app_shutdown_static_{index}");
        abi::emit_load_symbol_to_reg(emitter, value, &record.init_symbol, 0);
        abi::emit_branch_if_int_result_zero(emitter, &skip);
        abi::emit_store_zero_to_symbol(emitter, &record.init_symbol, 0);
        release_with(emitter, scope, &record.symbol, record.release_helper(), Slot::Local);
        emitter.label(&skip);
    }
    let (properties, hosting) = static_properties_hosting_last(module);
    for (index, (symbol, ty)) in properties.into_iter().chain(hosting).enumerate() {
        if module.required_runtime_features.native_reference_validation && ty.codegen_repr() == PhpType::Mixed {
            abi::emit_symbol_address(emitter, value, &symbol);
            scope.call(emitter, "__rt_reference_static_mixed_release", false);
            continue;
        }
        let skip = format!("__rt_web_app_shutdown_property_{index}");
        abi::emit_load_symbol_to_reg(emitter, value, &symbol, 8);
        super::super::emit_branch_if_equals_sentinel(emitter, &skip);
        release(emitter, scope, &symbol, &ty.codegen_repr(), Slot::Property);
        emitter.label(&skip);
    }
    for name in &module.data.global_names {
        if !superglobals::is_superglobal(name) && !module.extern_globals.contains_key(name) {
            // The heap kind tells a plain box from the reference cell of a by-reference global.
            release(emitter, scope, &ir_global_symbol(name), &PhpType::Iterable, Slot::Global);
        }
    }
    if crate::codegen::context::module_uses_pcntl_signal_handlers(module) {
        scope.call(emitter, "__rt_pcntl_release_handlers", false);
    }
    // -- retire registrations while every callback still sees live superglobal containers --
    for kind in ["error", "exception"] {
        let again = format!("__rt_web_app_shutdown_{kind}_handler");
        emitter.label(&again);
        scope.call(emitter, &format!("__rt_core_{kind}_handler_pop"), false);
        for suffix in ["stack", "value", "callable", "context", "context_release"] {
            abi::emit_load_symbol_to_reg(emitter, value, &format!("_php_{kind}_handler_{suffix}"), 0);
            abi::emit_branch_if_int_result_nonzero(emitter, &again);
        }
    }
    // Allow final cycle collection once no persistent owner points at an incomplete object.
    scope.finish(emitter);
    scope.call(emitter, REQUEST_CLEANUP, false);
    if module.required_runtime_features.mbstring || module.required_runtime_features.eval_bridge {
        scope.call(emitter, "__rt_mbstring_release_catalog", false);
    }
    scope.call(emitter, "__rt_stream_registry_cleanup", false);
    scope.call(emitter, "__rt_strtok_release", false);
    scope.call(emitter, "__rt_include_path_release", false);
    scope.call(emitter, "__rt_time_limit_release", false);
    scope.call(emitter, "__rt_assert_reset", false);
    scope.call(emitter, "__rt_highlight_release", false);
    // The bootstrap's `{main}` bound the startup `assert.callback` once for every request.
    scope.call(emitter, "__rt_assert_callback_release_startup", false);
    scope.call(emitter, "__rt_error_clear_last", false);
    if crate::codegen::frame::module_binds_extern_callbacks(module) {
        // Native registrations remain callable until every PHP/resource destructor has finished.
        scope.call(emitter, crate::codegen::frame::EXTERN_CALLBACK_RELEASE_LABEL, false);
        // Retiring the last native lease can detach cycles and resources captured by callbacks.
        scope.call(emitter, "__rt_gc_collect_cycles_explicit", false);
        scope.call(emitter, "__rt_web_inventory_prune", false);
    }
    // The log closes last: the destructors of the cycles a callback held may still use it.
    scope.call(emitter, "__rt_syslog_release", false);
    // -- preserve a pending Throwable until the generated PHP catch can log it --
    finish_or_throw(emitter, scope, "__rt_web_app_shutdown_clean");
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// Storage shape of a root symbol cleared by the shutdown entry.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    /// Static-local value slot: payload word plus a second word that is zeroed.
    Local,
    /// Static property slot: payload word plus an uninitialized-property sentinel word.
    Property,
    /// Ordinary global: a single 8-byte pointer to a `Mixed` box or its reference cell
    /// (`.comm sym, 8, 8`).
    Global,
}

/// Clears one symbol before releasing its single owned payload under the shutdown scope.
///
/// A global owns exactly eight bytes, so the word at offset 8 belongs to whichever symbol the
/// linker placed next (on Linux that can be an unrelated native-callback descriptor slot) and
/// must never be written for it.
fn release(emitter: &mut Emitter, scope: Scope, symbol: &str, ty: &PhpType, slot: Slot) {
    let helper = if *ty == PhpType::Str { Some("__rt_heap_free_safe") }
        else { abi::refcount_release_helper(ty) };
    release_with(emitter, scope, symbol, helper, slot);
}

/// Detaches one symbol-backed owner, then retires it through `helper` inside the cleanup scope.
fn release_with(emitter: &mut Emitter, scope: Scope, symbol: &str, helper: Option<&str>, slot: Slot) {
    let Some(helper) = helper else { return };
    abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), symbol, 0);
    abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    match slot {
        Slot::Property => {
            let marker = abi::secondary_scratch_reg(emitter);
            abi::emit_load_int_immediate(emitter, marker, UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
            abi::emit_store_reg_to_symbol(emitter, marker, symbol, 8);
        }
        Slot::Local => abi::emit_store_zero_to_symbol(emitter, symbol, 8),
        Slot::Global => {}
    }
    scope.call(emitter, helper, false);
}
