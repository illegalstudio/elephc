//! Function-pointer hook slots installed by the root crate, covering the few
//! `codegen_support::runtime` items the extracted emit-side modules need
//! (fiber layout offsets and exception guard emitters).

use std::sync::atomic::{AtomicUsize, Ordering};

use elephc_abi::emit::Emitter;

macro_rules! hook {
    ($name:ident : $ty:ty) => {
        pub mod $name {
            use super::*;
            static SLOT: AtomicUsize = AtomicUsize::new(0);
            pub fn set(f: $ty) {
                SLOT.store(f as usize, Ordering::Release);
            }
            pub fn get() -> $ty {
                let addr = SLOT.load(Ordering::Acquire);
                assert!(addr != 0, "hook `{}` not installed", stringify!($name));
                unsafe { std::mem::transmute(addr) }
            }
        }
    };
}

hook! { fiber_callable_offset: fn() -> i32 }
hook! { fiber_start_arg_count_offset: fn() -> i32 }
hook! { fiber_start_args_offset: fn() -> i32 }
hook! { exception_guard: fn(&mut Emitter, usize, usize) }
hook! { exception_unguard: fn(&mut Emitter, usize, usize) }
hook! { curl_abi_slots: fn() -> &'static [(&'static str, &'static str)] }
hook! { eval_runtime_bridge_libraries: fn() -> Vec<&'static str> }
hook! { builtin_wrapper_supported_at_arity: fn(&str, Option<&elephc_core::value_model::PhpType>, crate::runtime_features::RuntimeFeatures, Option<usize>) -> bool }
hook! { emit_lazy_stack_limit_init: fn(&mut Emitter, &str) }
hook! { emit_stack_limit_init_call: fn(&mut Emitter) }

hook! {
    assemble_runtime_file: fn(elephc_core::platform::Target, &std::path::Path, &std::path::Path) -> Result<(), String>
}

hook! {
    generate_runtime_with_features_mode: fn(usize, elephc_core::platform::Target, elephc_core::runtime_features::RuntimeFeatures, bool, bool) -> String
}

hook! { eval_runtime_builtin_ids: fn() -> Vec<elephc_builtin_contract::RuntimeBuiltinId> }
hook! { runtime_builtin_spec_id: fn(elephc_builtin_contract::RuntimeBuiltinId) -> elephc_builtin_contract::BuiltinId }
hook! { all_supported_builtin_function_names: fn() -> Vec<&'static str> }
hook! { supported_builtin_function_names_for_profile: fn(bool) -> Vec<&'static str> }
hook! { generate_user_asm_from_ir: fn(&elephc_ir::Module, bool, bool) -> Result<String, String> }
hook! {
    lower_source_at_for_target: fn(&str, &std::path::Path, &std::path::Path, elephc_core::platform::Target) -> elephc_ir::Module
}
hook! { enable_native_reference_validation: fn(&mut elephc_ir::Module) -> Result<(), String> }
hook! { fixture_library_asm: fn(elephc_abi::emit::Emitter, Option<crate::cdylib::LibraryApm>) -> String }

/// Installed-helper wrappers so call sites read like direct function calls.
pub fn eval_runtime_builtin_ids() -> Vec<elephc_builtin_contract::RuntimeBuiltinId> {
    eval_runtime_builtin_ids::get()()
}
pub fn runtime_builtin_spec_id(id: elephc_builtin_contract::RuntimeBuiltinId) -> elephc_builtin_contract::BuiltinId {
    runtime_builtin_spec_id::get()(id)
}
pub fn all_supported_builtin_function_names() -> Vec<&'static str> {
    all_supported_builtin_function_names::get()()
}
pub fn supported_builtin_function_names_for_profile(strict_php: bool) -> Vec<&'static str> {
    supported_builtin_function_names_for_profile::get()(strict_php)
}
pub fn generate_user_asm_from_ir(module: &elephc_ir::Module, gc_stats: bool, heap_debug: bool) -> Result<String, String> {
    generate_user_asm_from_ir::get()(module, gc_stats, heap_debug)
}
pub fn lower_source_at_for_target(
    source: &str,
    main_file_path: &std::path::Path,
    parent: &std::path::Path,
    target: elephc_core::platform::Target,
) -> elephc_ir::Module {
    lower_source_at_for_target::get()(source, main_file_path, parent, target)
}
pub fn enable_native_reference_validation(module: &mut elephc_ir::Module) -> Result<(), String> {
    enable_native_reference_validation::get()(module)
}
pub fn generate_runtime_with_features(
    heap_size: usize,
    target: elephc_core::platform::Target,
    features: crate::runtime_features::RuntimeFeatures,
) -> String {
    generate_runtime_with_features_mode::get()(heap_size, target, features, false, false)
}
pub fn generate_runtime_with_features_pic(
    heap_size: usize,
    target: elephc_core::platform::Target,
    features: crate::runtime_features::RuntimeFeatures,
    pic: bool,
) -> String {
    generate_runtime_with_features_mode::get()(heap_size, target, features, pic, pic)
}
/// Test-only fixture: the cdylib shim assembly used by the sysv alignment test.
pub fn fixture_library_asm(emitter: elephc_abi::emit::Emitter, apm: Option<crate::cdylib::LibraryApm>) -> String {
    fixture_library_asm::get()(emitter, apm)
}

hook! { phpext_signature_runtime_supported: fn(elephc_ir::RuntimeFnId) -> bool }
hook! { phpext_is_exported_class: fn(&elephc_ir::Module, &str) -> bool }
hook! { phpext_is_allocation_helper: fn(&elephc_ir::Function) -> bool }
