//! Purpose:
//! Emits request boundaries for an application-owned PHP heap without bulk reclamation.
//!
//! Called from:
//! - `super::emit_web_reset()` for application lifecycle builds only.
//!
//! Key details:
//! - Application globals and statics remain ordinary owning roots.
//! - Each request detaches its superglobals before releasing them.
//! - Resumable cleanup finishes every release before propagating a destructor exception.

use super::*;
use crate::codegen_support::runtime::CleanupScope as Scope;

mod resources;
mod ambient;
mod shutdown;
mod roots;

/// Routine that releases a request's state but leaves the system logger it opened to the caller.
const REQUEST_CLEANUP: &str = "__rt_web_application_request_cleanup";

/// Ends `scope` and throws the exception it kept, if any; otherwise execution goes on at `clean`
/// with the 64-byte frame still in place.
fn finish_or_throw(emitter: &mut Emitter, scope: Scope, clean: &str) {
    scope.finish(emitter);
    abi::emit_branch_if_int_result_zero(emitter, clean);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_jump(emitter, "__rt_throw_current");
    emitter.label(clean);
}

/// Emits the adapter's three native no-argument boundary functions.
pub(super) fn emit(emitter: &mut Emitter, module: &Module, data: &DataSection) {
    roots::emit(emitter, module, data);
    let visited = emitter.target.extern_symbol("__elephc_web_gc_visited");
    emitter.label_global(&visited);
    elephc_memoir::gc_candidates::emit_load_application_work(emitter);
    abi::emit_return(emitter);
    let cost = emitter.target.extern_symbol("__elephc_web_gc_rebuild_cost");
    emitter.label_global(&cost);
    elephc_memoir::gc_candidates::emit_load_rebuild_cost(emitter);
    abi::emit_return(emitter);
    let cache = emitter.target.extern_symbol("elephc_web_application_cache_roots");
    emitter.label_global(&cache);
    abi::emit_frame_prologue(emitter, 16);
    abi::emit_call_label(emitter, "__rt_gc_proofs_refresh");
    abi::emit_call_label(emitter, "__rt_gc_clear_candidate_anchors");
    elephc_memoir::gc_candidates::emit_finish_host_refresh(emitter);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
    resources::emit(emitter);
    ambient::emit(emitter);
    emitter.blank();
    let begin = emitter.target.extern_symbol("elephc_web_application_request_begin");
    emitter.label_global(&begin);
    abi::emit_frame_prologue(emitter, RESET_FRAME_SIZE);
    abi::emit_call_label(emitter, "__rt_web_ambient_reset");
    // -- every request starts at the startup include_path, max_execution_time, assertion and
    // highlight directives, as the mbstring settings below do; an application lifecycle never
    // arms the time limit's timer --
    abi::emit_call_label(emitter, "__rt_include_path_release");
    abi::emit_call_label(emitter, "__rt_time_limit_release");
    abi::emit_call_label(emitter, "__rt_assert_reset");
    abi::emit_call_label(emitter, "__rt_highlight_release");
    // -- restore scalar request controls without disturbing application ownership or active catches --
    for symbol in [
        "_json_active_flags", "_json_active_depth", "_json_indent_depth",
        "_json_validate_idx", "_json_validate_ptr", "_json_validate_len",
        "_json_decode_assoc", "_json_error_source_ptr", "_json_error_source_len",
        "_json_error_candidate_ptr", "_json_error_location_active", "_json_last_error",
        "_preg_last_error", "_preg_exec_error",
        "_json_error_line", "_json_error_column", "_json_error_scan_count", "_json_error_scan_bytes",
    ] {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
    elephc_memoir::values::wire_reference_state::emit_clear_operation_state(emitter);
    for symbol in [
        "_php_backtrace_next_line",
        "_http_active_host_ptr", "_http_active_proxy_ptr",
    ] {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
    elephc_memoir::gc_control::emit_enable_automatic_collection(emitter);
    if module.required_runtime_features.mbstring || module.required_runtime_features.eval_bridge {
        abi::emit_call_label(emitter, "__rt_mbstring_request_reset");
    }
    if module.required_runtime_features.eval_bridge {
        let restart = emitter.target.extern_symbol("__elephc_eval_opcache_apply_restart");
        abi::emit_call_label(emitter, &restart);
    }
    emit_concat_offset_reset(emitter);
    abi::emit_call_label(emitter, "__rt_gc_request_start");
    abi::emit_frame_restore(emitter, RESET_FRAME_SIZE);
    abi::emit_return(emitter);

    let cleanup = Scope { arm: 0, x86: 16 };
    let end = emitter.target.extern_symbol("elephc_web_application_request_end");
    emitter.label_global(&end);
    abi::emit_frame_prologue(emitter, 64);
    cleanup.begin(emitter);
    // An open scope suspends the collector, and the routine below collects the request's cycles.
    cleanup.finish(emitter);
    cleanup.call(emitter, REQUEST_CLEANUP, false);
    // The system logger a request opened closes with that request, as php-src's request
    // shutdown does since GH-24308, after the destructors that may still have logged.
    cleanup.call(emitter, "__rt_syslog_release", false);
    finish_or_throw(emitter, cleanup, "__rt_web_application_request_ended");
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);

    // -- the worker shutdown calls this one directly: more destructors log after it --
    emitter.label_global(REQUEST_CLEANUP);
    abi::emit_frame_prologue(emitter, 64);
    cleanup.begin(emitter);
    cleanup.call(emitter, "__rt_ob_flush_all", false);
    cleanup.call(emitter, "__rt_web_ambient_reset", false);
    for name in superglobals::SUPERGLOBALS {
        let symbol = ir_global_symbol(name);
        elephc_memoir::symbol_owners::emit_publish_owner(
            emitter,
            |emitter, previous| abi::emit_load_symbol_to_reg(emitter, previous, &symbol, 0),
            |emitter| {
                // Keep every typed Hash slot valid while destructors read or replace superglobals.
                abi::emit_load_int_immediate(
                    emitter,
                    abi::int_arg_reg_name(emitter.target, 0),
                    0,
                );
                abi::emit_load_int_immediate(
                    emitter,
                    abi::int_arg_reg_name(emitter.target, 1),
                    7,
                );
                abi::emit_call_label(emitter, "__rt_hash_new");
                abi::emit_store_reg_to_symbol(
                    emitter,
                    abi::int_result_reg(emitter),
                    &symbol,
                    0,
                );
            },
        );
        cleanup.call(emitter, "__rt_decref_hash", false);
    }
    for (index, symbol) in elephc_memoir::interop::cstr_scratch::base_symbols().enumerate() {
        elephc_memoir::symbol_owners::emit_drain_symbol_owner(
            emitter,
            symbol,
            &format!("__rt_web_application_cstr_scratch_{index}"),
            elephc_memoir::symbol_owners::PublishedDestructor::None,
            |emitter| abi::emit_store_zero_to_symbol(emitter, symbol, 0),
            |emitter| cleanup.call(emitter, elephc_memoir::buffers::owned_bytes::SAFE_RELEASE_SYMBOL, false),
        );
    }
    elephc_memoir::strings::capture_buffer::emit_take_raw_buffer(emitter);
    cleanup.call(emitter, elephc_memoir::buffers::owned_bytes::SAFE_RELEASE_SYMBOL, false);
    emit_cstr_buffer_reset(emitter);
    emit_print_r_capture_reset(emitter);
    if module.required_runtime_features.eval_bridge {
        cleanup.call(emitter, super::DISCARD_EVAL_OUTPUT, false);
    }
    emit_output_buffer_reset(emitter);
    // Collector callbacks need the real owner graph after every request root is detached.
    cleanup.finish(emitter);
    cleanup.call(emitter, "__rt_gc_collect_cycles_explicit", false);
    cleanup.call(emitter, "__rt_gc_proofs_refresh_pending", false);
    cleanup.call(emitter, "__rt_web_inventory_prune", false);
    if module.required_runtime_features.eval_bridge {
        cleanup.call(emitter, super::DISCARD_EVAL_OUTPUT, false);
    }
    if module.extern_decls.iter().any(|d| d.name == "elephc_pg_ini_boot") {
        let pg_end = emitter.target.extern_symbol("elephc_pg_request_end");
        cleanup.call(emitter, &pg_end, false);
    }
    // Intl keeps a default locale and a last-error text per worker thread; drop both after the
    // destructors ran so nothing of this request is visible to the next one.
    if crate::codegen::frame::module_links_intl_bridge(module) {
        let intl_reset = emitter.target.extern_symbol("elephc_intl_request_reset");
        cleanup.call(emitter, &intl_reset, false);
    }
    finish_or_throw(emitter, cleanup, "__rt_web_application_request_clean");
    emit_concat_offset_reset(emitter);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);

    shutdown::emit(emitter, module, data);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::Target;

    /// Native callback owners retire after PHP and resource destructors on every supported ABI.
    #[test]
    fn application_shutdown_releases_extern_callbacks_after_resources() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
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
            emit(&mut emitter, &module, &data);
            let assembly = emitter.output();
            let entry = assembly.find(&format!("{}:\n", target.extern_symbol("elephc_web_application_shutdown_cleanup"))).unwrap();
            let shutdown = &assembly[entry..];
            let release = shutdown.find(crate::codegen::frame::EXTERN_CALLBACK_RELEASE_LABEL).unwrap();
            let global = shutdown.find(&ir_global_symbol("probe")).unwrap();
            let resources = shutdown.find("__rt_stream_registry_cleanup").unwrap();
            assert!(global < resources && resources < release, "{name}: {shutdown}");
            let released = &shutdown[release..];
            let collect = released.find("__rt_gc_collect_cycles_explicit").unwrap();
            let prune = released.find("__rt_web_inventory_prune").unwrap();
            assert!(collect < prune, "{name}: {released}");
            // The destructors of the cycles a callback held may still log.
            let log = shutdown.find("__rt_syslog_release").unwrap();
            assert!(release + prune < log, "{name}: {shutdown}");
        }
    }

    /// Shutdown clears an ordinary global's single 8-byte slot without touching the next symbol.
    #[test]
    fn application_shutdown_never_writes_past_an_eight_byte_global() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut module = Module::new(target);
            module.data.global_names.push("probe".into());
            let mut data = DataSection::new();
            data.add_comm(ir_global_symbol("probe"), 8);
            let mut emitter = Emitter::new(target);
            emit(&mut emitter, &module, &data);
            let assembly = emitter.output();
            let entry = assembly.find(&format!("{}:\n", target.extern_symbol("elephc_web_application_shutdown_cleanup"))).unwrap();
            let shutdown = &assembly[entry..];
            let global = shutdown.find(&ir_global_symbol("probe")).unwrap();
            let end = shutdown[global..].find("__rt_cleanup_call").map_or(shutdown.len(), |at| global + at);
            let body = &shutdown[global..end];
            // The GC suppression flag is restored from the stack at offset eight.
            // Check both the occupied and empty paths, excluding only stack operands.
            for line in body.lines().filter(|line| !line.contains("[sp,") && !line.contains("[rsp")) {
                assert!(!line.contains("#8]") && !line.contains("+ 8]") && !line.contains("+8]"),
                    "{name}: unexpected second global word in {line}\n{body}");
            }
        }
    }

    /// A linked PgSql worker cleans pooled connections after PHP destructors have run.
    #[test]
    fn application_request_retires_pgsql_transactions_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut module = Module::new(target);
            module.extern_decls.push(crate::ir::ExternDecl {
                name: "elephc_pg_ini_boot".into(),
                params: vec![],
                return_type: crate::ir::IrType::I64,
                return_php_type: PhpType::Int,
                return_abi: crate::types::ExternAbiType::INT64,
                link_libs: vec!["elephc_pgsql".into()],
            });
            let mut emitter = Emitter::new(target);
            emit(&mut emitter, &module, &DataSection::new());
            let assembly = emitter.output();
            let begin = assembly.find(&format!("{}:\n", target.extern_symbol("elephc_web_application_request_end"))).unwrap();
            let request = &assembly[begin..];
            let collect = request.find("__rt_gc_collect_cycles_explicit").unwrap();
            let pg_end = request.find(&target.extern_symbol("elephc_pg_request_end")).unwrap();
            assert!(pg_end > collect, "{name}");
        }
    }

    /// A worker linking the Intl bridge resets its per-thread Intl state at request end, after
    /// the destructors ran, and an Intl-free worker never references the reset symbol.
    #[test]
    fn application_request_resets_intl_state_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let reset = target.extern_symbol("elephc_intl_request_reset");
            let mut module = Module::new(target);
            module.extern_decls.push(crate::ir::ExternDecl {
                name: "elephc_intl_open".into(),
                params: vec![],
                return_type: crate::ir::IrType::I64,
                return_php_type: PhpType::Int,
                return_abi: crate::types::ExternAbiType::INT64,
                link_libs: vec!["elephc_intl".into()],
            });
            let mut emitter = Emitter::new(target);
            emit(&mut emitter, &module, &DataSection::new());
            let assembly = emitter.output();
            let begin = assembly.find(&format!("{}:\n", target.extern_symbol("elephc_web_application_request_end"))).unwrap();
            let request = &assembly[begin..];
            let collect = request.find("__rt_gc_collect_cycles_explicit").unwrap();
            let at = request.find(&reset).unwrap_or_else(|| panic!("{name}: reset not emitted"));
            assert!(at > collect, "{name}");

            let mut plain = Emitter::new(target);
            emit(&mut plain, &Module::new(target), &DataSection::new());
            assert!(!plain.output().contains(&reset), "{name}: an Intl-free worker must not link the reset");
        }
    }

    /// Every supported ABI retains the arena and emits protected cleanup before cycle collection.
    #[test]
    fn application_boundaries_preserve_heap_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit(&mut emitter, &Module::new(target), &DataSection::new());
            let assembly = emitter.output();
            let begin = assembly.find(&format!("{}:\n", target.extern_symbol("elephc_web_application_request_begin"))).unwrap();
            let end = assembly.find(&format!("{}:\n", target.extern_symbol("elephc_web_application_shutdown_cleanup"))).unwrap();
            let request = &assembly[begin..end];
            assert!(!request.contains("_heap_off"), "{name}");
            assert!(!request.contains("_heap_free_list"), "{name}");
            assert!(!request.contains("_gc_live"), "{name}");
            assert!(request.contains("__rt_cleanup_call"), "{name}");
            assert!(request.find("__rt_decref_hash").unwrap() < request.find("__rt_gc_collect_cycles_explicit").unwrap(), "{name}");
            assert!(request.contains("__rt_web_inventory_prune"), "{name}");
            let cleanup = assembly.find(&format!("{}:\n", target.extern_symbol("elephc_web_application_request_end"))).unwrap();
            let cleanup = &assembly[cleanup..end];
            let capture = &cleanup[cleanup.find("_print_r_ptr").unwrap()..];
            assert!(capture.find("__rt_heap_free_safe").unwrap() < capture.find("_print_r_cap").unwrap(),
                "{name}: the growable capture must be freed before resetting its capacity");
            assert!(!cleanup.contains("_print_r_base"), "{name}: removed print_r buffer symbol");
        }
    }
}
