//! Purpose:
//! Exposes shared target, runtime, metadata, and assembly support used by EIR code generation.
//!
//! Called from:
//! - `crate::codegen` and the compile pipeline.
//!
//! Key details:
//! - Keeps this module as a narrow API surface; state and class-inventory logic live in dedicated modules.

pub(crate) mod abi;
pub(crate) mod apm_init;
pub(crate) mod arrays;
pub(crate) mod attribute_string;
pub(crate) mod bcmath;
pub(crate) mod callable_descriptor;
pub(crate) mod callable_dispatch;
pub(crate) mod callable_invoker_args;
pub(crate) mod callable_lookup;
pub(crate) mod cdylib;
pub(crate) mod compilation_context;
pub(crate) mod data_section;
pub(crate) mod declaration_order;
mod driver_support;
pub(crate) mod dynamic_new;
mod emitted_classes;
pub(crate) mod curl;
pub(crate) mod backtrace_tail;
pub(crate) mod emit;
pub(crate) mod fd_tables;
pub(crate) mod hash_crypto;
pub(crate) mod iconv_bridge;
pub(crate) mod interface_wrappers;
pub(crate) mod mbstring_query;
pub(crate) mod phar_stream;
pub(crate) mod random;
/// Platform module.
pub mod platform;
mod prescan;
mod program_usage;
pub(crate) mod ref_markers;
pub(crate) mod reflection;
pub(crate) mod runtime;
mod runtime_features;
pub(crate) mod sentinels;
pub(crate) mod source_method_adapters;
pub(crate) mod stream_filters;
pub(crate) mod tls;
pub(crate) mod throwable_layout;
pub(crate) mod try_handlers;
pub(crate) mod object_template;
mod value_boxing;
pub(crate) mod visibility;
mod wrappers;

pub(crate) use arrays::{array_entry_runtime_tag, emit_array_value_type_stamp};
pub(crate) use compilation_context::{
    compile_is_web_sapi, compile_php_version, compile_target, fatal_error_backtraces_enabled, html_errors_enabled,
    linked_extensions, loaded_extension_names, memory_limit_bytes, open_basedir_roots,
    opcache_api_restricted, opcache_manifest_len, throwable_message_boxed,
};
pub use compilation_context::{
    autoload_rule_count, display_errors_mode, ini_bool, ini_overrides,
    parse_startup_memory_limit_bytes, set_autoload_rule_count, set_compile_profile,
    set_compile_target, set_ini_overrides, set_linked_extensions, set_opcache_api_restricted,
    set_opcache_manifest_len, set_throwable_message_boxed, startup_display_errors,
};
pub(crate) use compilation_context::{
    assertion_startup_diagnostics, startup_assertion_texts, startup_assertion_values,
    ASSERT_DIRECTIVES, startup_include_path, startup_max_execution_time, startup_memory_limit_value, startup_time_limit_seconds,
};
pub(crate) use declaration_order::{
    declared_class_names, declared_interface_names, declared_trait_names,
};
pub use declaration_order::prepare_declared_name_order;
pub(crate) use driver_support::generate_phpext_runtime;
pub(crate) use driver_support::{emit_write_current_string_stderr, emit_write_literal_stderr};
#[allow(unused_imports)]
pub use driver_support::{
    generate_runtime, generate_runtime_with_features, generate_runtime_with_features_mode,
    generate_runtime_with_features_pic,
};
use emitted_classes::collect_emitted_class_names;
pub(crate) use prescan::{collect_constants, stmt_declares_scanned_constant};
pub use runtime_features::{LinkRequirement, RuntimeFeatures};
pub(crate) use runtime_features::{is_phar_bridge_backed_class_name, is_regex_iterator_name};
pub use runtime_features::{
    force_runtime_features_for_flag, link_requirements_for_runtime_features,
    runtime_features_for_program_and_classes,
};
pub(crate) use sentinels::NULL_SENTINEL;
pub(crate) use value_boxing::{
    emit_box_current_php_return_as_mixed,
    emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed,
    emit_box_runtime_payload_as_mixed, emit_release_pushed_refcounted_temp_after_array_push,
    container_value_tag, mixed_unbox_payload_reg, packed_layout_symbol, runtime_value_tag,
    REFERENCE_CELL_VALUE_TAG,
};
pub(crate) use wrappers::{
    emit_callback_wrapper, emit_extern_callback_trampoline, emit_fiber_wrapper,
    DeferredCallbackWrapper, DeferredExternCallbackTrampoline, DeferredFiberWrapper,
};
