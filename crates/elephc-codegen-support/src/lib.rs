//! Emit-side support modules extracted from the root crate's `codegen_support`:
//! wrapper trampolines, stream filters, program usage analysis, callable
//! descriptors, value boxing, sentinels and small ABI-adjacent helpers.

pub use elephc_abi::{abi, emit};
pub use elephc_core::platform;
pub use elephc_core::platform::{Arch, Platform, Target};
pub use runtime_features::{LinkRequirement, RuntimeFeatures};
pub use sentinels::{CALLABLE_HEAP_KIND, NULL_SENTINEL, x86_64_heap_kind_word};
pub use value_boxing::{
    emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed,
};
pub use runtime::exceptions::guards;
pub use arrays::emit_array_value_type_stamp;
pub use elephc_core::compile_context::{ASSERT_DIRECTIVES, HIGHLIGHT_DIRECTIVES};

pub mod exports;
pub mod doctor;
pub mod init;
pub mod php_ext;
pub mod apm_init;
pub mod arrays;
pub mod bcmath;
pub mod callable_dispatch;
pub mod callable_descriptor;
pub mod callable_invoker_args;
pub mod cdylib;
pub mod curl;
pub mod declaration_order;
pub mod driver_support;
pub mod dynamic_new;
pub mod emitted_classes;
pub mod fd_tables;
pub mod hash_crypto;
pub mod iconv_bridge;
pub mod interface_wrappers;
pub mod mbstring_query;
pub mod phpinfo_table;
pub mod phar_stream;
pub mod prescan;
pub mod program_usage;
pub mod runtime;
pub mod runtime_features;
pub mod runtime_hooks;
pub mod source_method_adapters;
pub mod random;
pub mod reflection;
pub mod sentinels;
pub mod stream_filters;
pub mod throwable_layout;
pub mod tls;
pub mod try_handlers;
pub mod value_boxing;
pub mod visibility;
pub mod wrappers;

pub mod runtime_cache;

pub mod linker;

pub mod link_plan;

pub mod link_planning;

pub mod bundles;

#[cfg(test)]
#[ctor::ctor]
fn install_test_hook_stubs() {
    elephc_core::hooks::phpext_abi_header::set(|| Default::default());
    elephc_core::hooks::phpext_header_names::set(|| Default::default());
    elephc_core::hooks::phpext_macros_header::set(|| Default::default());
    elephc_core::hooks::phpext_signature_validate::set(|_0, _1, _2| Err(elephc_core::errors::CompileError::new(elephc_chopper::syntax::span::Span::new(0, 0), "test stub")));
    crate::runtime_hooks::assemble_runtime_file::set(|_0, _1, _2| Err(String::new()));
    crate::runtime_hooks::builtin_wrapper_supported_at_arity::set(|_0, _1, _2, _3| Default::default());
    crate::runtime_hooks::emit_lazy_stack_limit_init::set(|_0, _1| ());
    crate::runtime_hooks::emit_stack_limit_init_call::set(|_0| ());
    crate::runtime_hooks::eval_runtime_bridge_libraries::set(|| Vec::new());
    crate::runtime_hooks::exception_guard::set(|_0, _1, _2| ());
    crate::runtime_hooks::exception_unguard::set(|_0, _1, _2| ());
    crate::runtime_hooks::fiber_callable_offset::set(|| Default::default());
    crate::runtime_hooks::fiber_start_arg_count_offset::set(|| Default::default());
    crate::runtime_hooks::fiber_start_args_offset::set(|| Default::default());
    crate::runtime_hooks::generate_runtime_with_features_mode::set(|_0, _1, _2, _3, _4| String::new());
    crate::runtime_hooks::phpext_is_allocation_helper::set(|_0| Default::default());
    crate::runtime_hooks::phpext_is_exported_class::set(|_0, _1| Default::default());
    crate::runtime_hooks::phpext_signature_runtime_supported::set(|_0| Default::default());
}
