//! Installs the `elephc_core::hooks` slots that let `elephc-preludes` call back into
//! root-only facilities (name resolver, type checker, builtin registry, opcache directives).

use elephc_core::hooks;

/// Installs every hook. Called once from `builtins::registry::registry()` and at the top of
/// `pipeline::compile`; idempotent.
fn install_prelude_hooks_slot() {
    install_prelude_hooks();
}

pub fn install_prelude_hooks() {
    use hooks::*;
    install_prelude_hooks::set(install_prelude_hooks_slot as fn());
    resolve::set(crate::name_resolver::resolve);
    resolve_with_additional_global_symbols::set(crate::name_resolver::resolve_with_additional_global_symbols);
    is_additional_global_symbol::set(crate::name_resolver::is_additional_global_symbol);
    class_names_in_module::set(crate::types::builtin_classes::class_names_in_module);
    is_class_like_in_modules::set(crate::types::builtin_classes::is_class_like_in_modules);
    builtin_function_sig::set(crate::builtins::registry::function_sig);
    builtin_callable_takes_callback_params::set(|name| {
        crate::builtins::registry::lookup(name).is_some_and(|definition| {
            !crate::builtins::registry::callback_parameter_indices(definition).is_empty()
                || matches!(definition.spec.semantics.argument_lowering,
                    elephc_core::builtin_semantics::BuiltinArgumentLowering::XmlHandlerSetter)
                || definition.return_type == elephc_core::value_model::PhpType::Callable
        })
    });
    builtin_callback_param_indices::set(|name| {
        crate::builtins::registry::lookup(name).map(|definition| {
            if matches!(definition.spec.semantics.argument_lowering,
                elephc_core::builtin_semantics::BuiltinArgumentLowering::XmlHandlerSetter)
            {
                (1..definition.params.len()).collect()
            } else {
                crate::builtins::registry::callback_parameter_indices(definition)
            }
        })
    });
    builtin_is_xml_handler_setter::set(|name| {
        crate::builtins::registry::lookup(name).is_some_and(|definition| {
            matches!(definition.spec.semantics.argument_lowering,
                elephc_core::builtin_semantics::BuiltinArgumentLowering::XmlHandlerSetter)
        })
    });
    plan_call_args_normalized::set(|sig, args, span, trim, allow| {
        crate::types::call_args::plan_call_args(sig, args, span, trim, allow)
            .ok()
            .map(|plan| plan.normalized_args().to_vec())
    });
    hooks::plan_call_args_projected::set(|sig, args, span, trim, allow| {
        crate::types::call_args::plan_call_args(sig, args, span, trim, allow)
            .ok()
            .map(|plan| hooks::PlannedCallArgs {
                normalized: plan.normalized_args().to_vec(),
                has_spread: plan.has_spread_args(),
            })
    });
    body_contains_yield::set(crate::types::checker::yield_validation::body_contains_yield);
    strict_php_is_enabled::set(crate::strict_php::is_enabled);
    check_file_with_mode::set(crate::strict_php::check_file_with_mode);
    parse_ini_quantity::set(crate::opcache::directives::parse_ini_quantity);
    opcache_cache_enabled_with_overrides::set(crate::opcache::state::opcache_cache_enabled_with_overrides);
    rt_status_key::set(|name| match name {
        "RT_STAT_HITS" => crate::opcache::rt_status_keys::RT_STAT_HITS,
        "RT_STAT_MISSES" => crate::opcache::rt_status_keys::RT_STAT_MISSES,
        "RT_STAT_SCRIPT_COUNT" => crate::opcache::rt_status_keys::RT_STAT_SCRIPT_COUNT,
        "RT_STAT_USED_MEMORY" => crate::opcache::rt_status_keys::RT_STAT_USED_MEMORY,
        "RT_STAT_CACHE_FULL" => crate::opcache::rt_status_keys::RT_STAT_CACHE_FULL,
        "RT_STAT_MANUAL_RESTARTS" => crate::opcache::rt_status_keys::RT_STAT_MANUAL_RESTARTS,
        "RT_STAT_LAST_RESTART_TIME" => crate::opcache::rt_status_keys::RT_STAT_LAST_RESTART_TIME,
        "RT_STAT_RESTART_PENDING" => crate::opcache::rt_status_keys::RT_STAT_RESTART_PENDING,
        "RT_STAT_BLACKLIST_MISSES" => crate::opcache::rt_status_keys::RT_STAT_BLACKLIST_MISSES,
        "RT_STAT_BLACKLIST_COUNT" => crate::opcache::rt_status_keys::RT_STAT_BLACKLIST_COUNT,
        "RT_SCRIPT_HITS" => crate::opcache::rt_status_keys::RT_SCRIPT_HITS,
        "RT_SCRIPT_MEMORY" => crate::opcache::rt_status_keys::RT_SCRIPT_MEMORY,
        "RT_SCRIPT_LAST_USED" => crate::opcache::rt_status_keys::RT_SCRIPT_LAST_USED,
        "RT_SCRIPT_TIMESTAMP" => crate::opcache::rt_status_keys::RT_SCRIPT_TIMESTAMP,
        "RT_SCRIPT_REVALIDATE" => crate::opcache::rt_status_keys::RT_SCRIPT_REVALIDATE,
        other => panic!("unknown rt_status_keys constant {other}"),
    });
    parse_literal_fragment::set(crate::eval_aot::planning::parse_literal_fragment);
    plan_literal_fragment_requires_bridge::set(|value, strict| {
        crate::eval_aot::planning::plan_literal_fragment_with_static_calls(value, strict, |_, _| false)
            .requires_runtime_eval_bridge()
    });
    startup_include_path::set(crate::codegen_support::startup_include_path);
    startup_max_execution_time::set(crate::codegen_support::startup_max_execution_time);
    startup_memory_limit_value::set(crate::codegen_support::startup_memory_limit_value);
    startup_assertion_texts::set(crate::codegen_support::startup_assertion_texts);
    startup_highlight_texts::set(crate::codegen_support::startup_highlight_texts);
    open_basedir_roots::set(crate::codegen_support::open_basedir_roots);
    html_errors_enabled::set(crate::codegen_support::html_errors_enabled);
    program_references::set(crate::opcache_prelude::detect::program_references);
    program_declares::set(crate::opcache_prelude::detect::program_declares);
    program_declares_global::set(crate::opcache_prelude::detect::program_declares_global);
    program_has_bridge_eval::set(crate::opcache_prelude::detect::program_has_bridge_eval);
    docblock_apply::set(crate::docblock::apply);
    conditional_apply::set(crate::conditional::apply);
    goto_lower_program::set(crate::goto_lowering::lower_program);
    ini_helper_declarations::set(crate::opcache_prelude::env_ini::ini_helper_declarations);
    env_override_declarations::set(crate::opcache_prelude::env_ini::env_override_declarations);
    pgsql_native_names_scan::set(|program| {
        crate::magic_constants::walker::walk_program(program, &mut crate::pgsql_legacy_names::NativeNames)
    });
    ini_module_known_declaration::set(crate::opcache_prelude::cli_ini::ini_module_known_declaration);
    elephc_codegen_support::runtime_hooks::fiber_callable_offset::set(|| {
        crate::codegen_support::runtime::FIBER_CALLABLE_OFFSET
    });
    elephc_codegen_support::runtime_hooks::fiber_start_arg_count_offset::set(|| {
        crate::codegen_support::runtime::FIBER_START_ARG_COUNT_OFFSET
    });
    elephc_codegen_support::runtime_hooks::fiber_start_args_offset::set(|| {
        crate::codegen_support::runtime::FIBER_START_ARGS_OFFSET
    });
    elephc_codegen_support::runtime_hooks::exception_guard::set(
        crate::codegen_support::runtime::exception_guards::guard,
    );
    elephc_codegen_support::runtime_hooks::exception_unguard::set(
        crate::codegen_support::runtime::exception_guards::unguard,
    );
    elephc_codegen_support::runtime_hooks::curl_abi_slots::set(
        crate::codegen_support::runtime::curl_abi_slots,
    );
    elephc_codegen_support::runtime_hooks::eval_runtime_bridge_libraries::set(
        crate::builtins::registry::eval_runtime_bridge_libraries,
    );
    elephc_codegen_support::runtime_hooks::builtin_wrapper_supported_at_arity::set(
        builtin_wrapper_supported_at_arity_impl,
    );
    elephc_codegen_support::runtime_hooks::emit_lazy_stack_limit_init::set(
        crate::codegen::stack_guard::emit_lazy_stack_limit_init,
    );
    elephc_codegen_support::runtime_hooks::emit_stack_limit_init_call::set(
        crate::codegen::stack_guard::emit_stack_limit_init_call,
    );
    elephc_codegen_support::runtime_hooks::generate_runtime_with_features_mode::set(
        crate::codegen_support::driver_support::generate_runtime_with_features_mode,
    );
    elephc_codegen_support::runtime_hooks::assemble_runtime_file::set(
        |target, asm, obj| crate::linker::assemble_runtime_file(target, asm, obj),
    );
    elephc_codegen_support::runtime_hooks::eval_runtime_builtin_ids::set(|| {
        crate::builtins::registry::eval_runtime_builtin_ids().collect()
    });
    elephc_codegen_support::runtime_hooks::runtime_builtin_spec_id::set(|id| {
        crate::builtins::registry::lookup_runtime_builtin(id).spec.id()
    });
    elephc_codegen_support::runtime_hooks::all_supported_builtin_function_names::set(
        crate::types::checker::builtins::catalog::all_supported_builtin_function_names,
    );
    elephc_codegen_support::runtime_hooks::supported_builtin_function_names_for_profile::set(
        crate::types::checker::builtins::catalog::supported_builtin_function_names_for_profile,
    );
    elephc_codegen_support::runtime_hooks::generate_user_asm_from_ir::set(|module, gc, heap| {
        crate::codegen::generate_user_asm_from_ir(module, gc, heap).map_err(|e| format!("{e:?}"))
    });
    #[cfg(test)]
    elephc_codegen_support::runtime_hooks::lower_source_at_for_target::set(
        crate::ir_lower_oracle_tests::lower_source_at_for_target,
    );
    elephc_codegen_support::runtime_hooks::enable_native_reference_validation::set(|module| {
        crate::ir_lower::enable_native_reference_validation(module).map_err(|e| format!("{e:?}"))
    });
    #[cfg(test)]
    elephc_codegen_support::runtime_hooks::fixture_library_asm::set(
        crate::codegen_support::c_entry_tests::fixture_library_asm,
    );
    hooks::write_artifact::set(crate::pipeline::write_artifact);
    hooks::fold_constant_expression::set(crate::optimize::fold_constant_expression);
    hooks::float_key_is_silent::set(crate::optimize::fold::float_key_is_silent);
    hooks::strict_php_hidden_builtin::set(
        crate::types::checker::builtins::catalog::strict_php_hidden_builtin,
    );
    hooks::is_php_visible_builtin_function_for_profile::set(
        crate::types::checker::builtins::catalog::is_php_visible_builtin_function_for_profile,
    );
    hooks::is_php_visible_builtin_function_for_target::set(
        crate::types::checker::builtins::catalog::is_php_visible_builtin_function_for_target,
    );
    hooks::fold_block::set(crate::optimize::control::fold::fold_block);
    hooks::try_prune_match_expr::set(crate::optimize::control::switch::try_prune_match_expr);
    hooks::fold_callable_body::set(|body, refs| {
        crate::optimize::target_guards::fold_callable_body(body, refs.into_iter())
    });
    hooks::builtin_registry_lookup_exists::set(|name| {
        crate::builtins::registry::lookup(name).is_some()
    });
    hooks::fold_stmt::set(crate::optimize::control::fold::fold_stmt);
    hooks::namespace_fallback_resolve_call::set(crate::optimize::namespace_fallbacks::resolve_call);
    hooks::namespace_fallback_resolve_name::set(crate::optimize::namespace_fallbacks::resolve_name);
    hooks::active_fold_target::set(crate::optimize::active_fold_target);
    hooks::active_fold_user_function_exists::set(crate::optimize::active_fold_user_function_exists);
    hooks::active_target_guard_condition::set(crate::optimize::active_target_guard_condition);
    hooks::builtin_classes_has_native_dimensions::set(crate::types::builtin_classes::has_native_dimensions);
    hooks::phpext_abi_header::set(|| crate::phpext::embedded_headers::ABI_HEADER);
    hooks::phpext_macros_header::set(|| crate::phpext::embedded_headers::MACROS_HEADER);
    hooks::phpext_header_names::set(|| crate::phpext::embedded_headers::HEADER_NAMES);
    elephc_ir::set_reference_arg_is_boxed_hook(|function, inst, slot| {
        crate::codegen::ReferenceArgumentStorage::new(function).is_boxed(inst, slot)
    });
    hooks::compiler_only_builtin::set(crate::types::checker::builtins::catalog::compiler_only_builtin);
    hooks::builtin_lookup_or_callback_param::set(|name| {
        crate::builtins::registry::lookup(name).is_none_or(|definition| {
            definition.params.iter().any(|(parameter, _)| parameter == "callback")
        })
    });
    hooks::builtin_registry_first_class_callable_sig::set(crate::builtins::registry::first_class_callable_sig);
    hooks::builtin_registry_function_sig::set(crate::builtins::registry::function_sig);
    hooks::builtin_result_is_proven_independent::set(|name| {
        use crate::builtins::semantics::BuiltinResultOwnership;
        crate::builtins::registry::lookup(name.trim_start_matches('\\'))
            .is_some_and(|def| {
                matches!(
                    def.spec.semantics.result_ownership,
                    BuiltinResultOwnership::Fresh
                        | BuiltinResultOwnership::Independent
                        | BuiltinResultOwnership::NonHeap
                )
            })
    });
    hooks::phpext_signature_validate::set(crate::phpext::signature::validate);
    elephc_codegen_support::runtime_hooks::phpext_signature_runtime_supported::set(
        crate::phpext::signature::runtime_supported,
    );
    elephc_codegen_support::runtime_hooks::phpext_is_exported_class::set(
        crate::phpext::class_helpers::is_exported_class,
    );
    elephc_codegen_support::runtime_hooks::phpext_is_allocation_helper::set(
        crate::phpext::class_helpers::is_allocation_helper,
    );
    hooks::timezone_version_string::set(|| {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shared/tz/version.data")).trim().to_string()
    });
    hooks::canonical_builtin_function_name::set(
        crate::types::checker::builtins::canonical_builtin_function_name,
    );
    hooks::strict_php_hidden_builtin_for_profile::set(
        crate::types::checker::builtins::catalog::strict_php_hidden_builtin_for_profile,
    );
}

fn builtin_wrapper_supported_at_arity_impl(
    name: &str, source_arg_ty: Option<&crate::types::PhpType>,
    features: crate::codegen_support::runtime_features::RuntimeFeatures, arity: Option<usize>,
) -> bool {
    let name = crate::names::php_symbol_key(name.trim_start_matches('\\'));
    let Some(def) = crate::builtins::registry::lookup(&name) else {
        return false;
    };
    match def.spec.semantics.callable {
        crate::builtins::semantics::BuiltinCallablePolicy::Dynamic(accepts) => {
            accepts(source_arg_ty)
        }
        crate::builtins::semantics::BuiltinCallablePolicy::DynamicRuntime(target) => {
            (!target.uses_mbstring_runtime() || features.mbstring || features.eval_bridge)
                && target.callable_accepts_arity(source_arg_ty, arity)
        }
        crate::builtins::semantics::BuiltinCallablePolicy::DirectOnly(_)
        | crate::builtins::semantics::BuiltinCallablePolicy::StaticOnly(_) => false,
    }
}
