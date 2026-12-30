//! Purpose:
//! Exposes shared target, runtime, metadata, and assembly support used by EIR code generation.
//!
//! Called from:
//! - `crate::codegen` and the compile pipeline.
//!
//! Key details:
//! - Keeps this module as a narrow API surface; state and class-inventory logic live in dedicated modules.

pub use elephc_abi::abi;
#[cfg(test)]
mod abi_oracle_tests;
pub use elephc_codegen_support::apm_init;
pub use elephc_codegen_support::arrays;
pub use elephc_codegen_support::bcmath;
pub use elephc_codegen_support::callable_descriptor;
pub use elephc_codegen_support::callable_dispatch;
pub use elephc_codegen_support::callable_invoker_args;
pub use elephc_codegen_support::cdylib;
#[cfg(test)]
mod cdylib_tests;
#[cfg(test)]
pub(crate) mod c_entry_tests;
pub use elephc_core::compilation_context;
pub use elephc_core::data_section;
pub use elephc_codegen_support::declaration_order;
pub use elephc_codegen_support::driver_support;
pub use elephc_codegen_support::dynamic_new;
pub use elephc_codegen_support::emitted_classes;
pub use elephc_codegen_support::curl;
pub use elephc_abi::emit;
pub use elephc_codegen_support::fd_tables;
pub use elephc_codegen_support::hash_crypto;
pub use elephc_codegen_support::iconv_bridge;
pub use elephc_codegen_support::interface_wrappers;
pub use elephc_codegen_support::mbstring_query;
pub use elephc_codegen_support::phar_stream;
pub use elephc_codegen_support::random;
/// Platform module.
pub mod platform;
pub use elephc_codegen_support::prescan;
#[cfg(test)]
mod prescan_tests;
pub use elephc_codegen_support::program_usage;
pub use elephc_codegen_support::reflection;
pub use elephc_codegen_support::runtime;
pub use elephc_codegen_support::runtime_features;
#[cfg(test)]
#[cfg(test)]
mod runtime_hook_oracle_tests;
#[cfg(test)]
mod runtime_throwable_previous_tests;
#[cfg(test)]
mod runtime_features_tests;
pub use elephc_codegen_support::source_method_adapters;
pub use elephc_codegen_support::stream_filters;
pub use elephc_codegen_support::tls;
pub use elephc_codegen_support::throwable_layout;
#[cfg(test)]
mod throwable_layout_tests;
pub use elephc_codegen_support::try_handlers;
pub use elephc_codegen_support::value_boxing;
pub use elephc_codegen_support::visibility;
pub use elephc_codegen_support::wrappers;

pub use arrays::emit_array_value_type_stamp;
pub use compilation_context::{
    compile_is_web_sapi, compile_php_version, html_errors_enabled,
    linked_extensions, linked_stream_readers,
    open_basedir_roots, opcache_api_restricted, opcache_manifest_len, CORE_LOADED_EXTENSIONS,
};
pub use compilation_context::{
    display_errors_mode,
    autoload_rule_count, ini_bool, ini_overrides, parse_startup_memory_limit_bytes,
    set_autoload_rule_count, set_compile_profile, set_compile_target, set_ini_overrides,
    set_linked_extensions, set_linked_stream_readers, set_opcache_api_restricted,
    set_opcache_manifest_len, LinkedStreamReaders,
};
pub use compilation_context::{
    startup_assertion_texts,
    startup_highlight_texts, startup_include_path, startup_max_execution_time, startup_memory_limit_value, startup_time_limit_seconds,
};
pub use declaration_order::{
    declared_class_names, declared_interface_names, declared_trait_names,
};
pub use declaration_order::prepare_declared_name_order;
pub use driver_support::generate_phpext_runtime;
pub use driver_support::{emit_write_current_string_stderr, emit_write_literal_stderr};
#[allow(unused_imports)]
pub use driver_support::{
    generate_runtime, generate_runtime_with_features, generate_runtime_with_features_mode,
    generate_runtime_with_features_pic,
};
pub use prescan::{collect_constants};
pub use runtime_features::{LinkRequirement, RuntimeFeatures};
pub use runtime_features::is_phar_bridge_backed_class_name;
pub use runtime_features::{
    force_runtime_features_for_flag, link_requirements_for_runtime_features,
    runtime_features_for_program_and_classes,
};
pub use elephc_codegen_support::sentinels;
#[cfg(test)]
mod sentinels_lint_tests;
pub use value_boxing::{
    emit_box_current_php_return_as_mixed,
    emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed,
    emit_box_runtime_payload_as_mixed, emit_release_pushed_refcounted_temp_after_array_push,
    container_value_tag, mixed_unbox_payload_reg, runtime_value_tag, REFERENCE_CELL_VALUE_TAG,
};
pub use wrappers::{
    emit_callback_wrapper, emit_extern_callback_trampoline, emit_fiber_wrapper,
    DeferredCallbackWrapper, DeferredExternCallbackTrampoline, DeferredFiberWrapper,
};
