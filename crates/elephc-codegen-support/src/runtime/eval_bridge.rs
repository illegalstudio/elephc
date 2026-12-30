//! Purpose:
//! Emits C-ABI wrappers used by the optional `elephc-magician` bridge crate.
//! Adapts Rust staticlib calls to elephc's internal runtime value helper ABI.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` when `RuntimeFeatures.eval` is enabled.
//!
//! Key details:
//! - Exported wrapper labels use platform C-symbol mangling because they are
//!   referenced from Rust object files, while internal `__rt_*` calls keep the
//!   existing assembly ABI.
//! - Native eval fragments share value wrappers but never emit Rust scope adapters.

use elephc_abi::abi;
use elephc_abi::emit::Emitter;
use elephc_core::platform::Arch;
use crate::runtime_features::RuntimeFeatures;
use crate::runtime::UNCAUGHT_EXIT_STATUS;
use crate::sentinels::emit_branch_if_null_container;

const EVAL_RUNTIME_TAG_MIXED: i64 = 7;
const INVOKER_ARG_REF_CELL_TAG: i64 = 11;

/// Builds the x86_64 instruction that installs the Mixed heap-kind marker.
fn x86_64_mixed_heap_kind_instruction() -> String {
    format!("mov r10, 0x{:x}", crate::sentinels::x86_64_heap_kind_word(5))
}

/// Emits every eval value wrapper required by `libelephc-magician`.
pub fn emit_eval_bridge_runtime(emitter: &mut Emitter, features: RuntimeFeatures) {
    emit_eval_value_runtime(emitter, features);
    emit_object_clone_shallow_eval_export(emitter);
    emit_magic_set_guard_eval_exports(emitter);
    scope_release::emit(emitter);
    owner_frames::emit(emitter);
    register_rows::emit(emitter);
}

/// Emits self-contained value wrappers shared by native eval fragments and Magician.
pub fn emit_eval_value_runtime(emitter: &mut Emitter, features: RuntimeFeatures) {
    emitter.blank();
    emitter.comment("--- runtime: eval bridge value wrappers ---");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_wrappers(emitter, features),
        Arch::X86_64 => emit_x86_64_wrappers(emitter, features),
    }
    emit_gc_lifecycle_wrappers(emitter);
    release_boundary::emit(emitter);
    bit_not::emit(emitter);
    array_reference_query::emit_array_entry_reference_query(emitter);
    resources::emit_resource_inventory_wrapper(emitter);
    backtrace::emit_backtrace_entry_wrapper(emitter);
    lifecycle::emit(emitter);
    output::emit(emitter);
    debug::emit(emitter);
    array_next_index::emit(emitter);
    native_reference_cells::emit(emitter);
    callable_adapter::emit(emitter);
    spl_storage_write::emit(emitter);
    if features.mbstring || features.eval_bridge { string_literal::emit(emitter); }
}

/// Emits the boxed shallow-clone adapter shared by Magician and PHP 8.5 `clone()`.
pub fn emit_object_clone_shallow_runtime(emitter: &mut Emitter, native_validation: bool) {
    emitter.blank();
    emitter.comment("--- runtime: boxed object shallow clone ---");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_object_clone_shallow_wrapper(emitter, native_validation),
        Arch::X86_64 => emit_x86_64_object_clone_shallow_wrapper(emitter, native_validation),
    }
}

/// Exposes the native clone adapter through the C ABI expected by Magician.
fn emit_object_clone_shallow_eval_export(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_value_object_clone_shallow");
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("b __rt_object_clone_shallow_boxed"), // tail-call the native clone adapter through the eval C export
        Arch::X86_64 => emitter.instruction("jmp __rt_object_clone_shallow_boxed"), // tail-call the native clone adapter through the eval C export
    }
}

/// Exposes the shared native `__set` recursion guard through Magician's C ABI.
fn emit_magic_set_guard_eval_exports(emitter: &mut Emitter) {
    let branch = match emitter.target.arch {
        Arch::AArch64 => "b",
        Arch::X86_64 => "jmp",
    };
    for (wrapper, target) in [
        ("__elephc_eval_magic_set_guard_push", "__rt_magic_set_guard_push"),
        ("__elephc_eval_magic_set_guard_pop", "__rt_magic_set_guard_pop"),
    ] {
        label_c_global(emitter, wrapper);
        emitter.instruction(&format!("{branch} {target}"));                     // tail-call the internal guard without changing its assembly ABI
    }
}


pub mod aarch64_values_classes;
pub mod aarch64_arrays;
#[cfg(test)]
pub mod key_normalization_tests;
pub mod array_iter_value;
pub mod array_next_index;
pub mod reference_values;
pub mod native_reference_cells;
pub mod callable_adapter;
pub mod register_rows;
pub mod spl_storage_write;
pub mod lifecycle;
pub mod output;
pub mod debug;
pub mod mbstring;
pub mod string_literal;
pub mod aarch64_casts;
pub mod aarch64_numeric;
pub mod aarch64_compare;
pub mod aarch64_output;
pub mod x86_64_values_classes;
pub mod x86_64_arrays;
pub mod x86_64_casts;
pub mod x86_64_numeric;
pub mod x86_64_compare;
pub mod x86_64_output;
pub mod raw_object_helpers;
pub mod array_reference_query;
pub mod aarch64_reflection_names;
pub mod aarch64_reflection_members;
pub mod x86_64_reflection_names;
pub mod x86_64_reflection_members;
pub mod reflection_name_tables;
pub mod reflection_class_flags;
pub mod aarch64_clone;
pub mod x86_64_clone;
pub mod clone_rejections;
pub mod runtime_builtin_dispatch;
pub mod serialization;
pub mod memory;
pub mod resources;
pub mod backtrace;
pub mod gc_boundary;
pub mod release_boundary;
pub mod bit_not;
pub mod scope_release;
pub mod owner_frames;

#[allow(unused_imports)]
use aarch64_values_classes::*;
#[allow(unused_imports)]
use aarch64_arrays::*;
#[allow(unused_imports)]
use aarch64_casts::*;
#[allow(unused_imports)]
use aarch64_numeric::*;
#[allow(unused_imports)]
use aarch64_compare::*;
#[allow(unused_imports)]
use aarch64_output::*;
#[allow(unused_imports)]
use x86_64_values_classes::*;
#[allow(unused_imports)]
use x86_64_arrays::*;
#[allow(unused_imports)]
use x86_64_casts::*;
#[allow(unused_imports)]
use x86_64_numeric::*;
#[allow(unused_imports)]
use x86_64_compare::*;
#[allow(unused_imports)]
use x86_64_output::*;
#[allow(unused_imports)]
use raw_object_helpers::*;
#[allow(unused_imports)]
use aarch64_reflection_names::*;
#[allow(unused_imports)]
use aarch64_reflection_members::*;
#[allow(unused_imports)]
use x86_64_reflection_names::*;
#[allow(unused_imports)]
use x86_64_reflection_members::*;
#[allow(unused_imports)]
use reflection_name_tables::*;
#[allow(unused_imports)]
use reflection_class_flags::*;
#[allow(unused_imports)]
use aarch64_clone::*;
#[allow(unused_imports)]
use x86_64_clone::*;
#[allow(unused_imports)]
use clone_rejections::*;
#[allow(unused_imports)]
use runtime_builtin_dispatch::*;

/// Emits ARM64 C-ABI wrappers around the internal mixed value helpers.
fn emit_aarch64_wrappers(emitter: &mut Emitter, features: RuntimeFeatures) {
    emit_aarch64_values_classes(emitter);
    emit_aarch64_arrays(emitter);
    array_iter_value::emit(emitter);
    reference_values::emit(emitter);
    emit_aarch64_casts(emitter);
    emit_aarch64_numeric(emitter);
    emit_aarch64_compare(emitter);
    emit_aarch64_output(emitter);
    emit_aarch64_runtime_builtin_dispatch(emitter, features);
    memory::emit_boundaries(emitter);
    serialization::emit_boundaries(emitter);
}

/// Emits Linux x86_64 C-ABI wrappers around the internal mixed value helpers.
fn emit_x86_64_wrappers(emitter: &mut Emitter, features: RuntimeFeatures) {
    emit_x86_64_values_classes(emitter);
    emit_x86_64_arrays(emitter);
    array_iter_value::emit(emitter);
    reference_values::emit(emitter);
    emit_x86_64_casts(emitter);
    emit_x86_64_numeric(emitter);
    emit_x86_64_compare(emitter);
    emit_x86_64_output(emitter);
    emit_x86_64_runtime_builtin_dispatch(emitter, features);
    memory::emit_boundaries(emitter);
    serialization::emit_boundaries(emitter);
}

/// Emits a global label with platform C-symbol mangling.
fn label_c_global(emitter: &mut Emitter, name: &str) {
    let symbol = emitter.target.extern_symbol(name);
    emitter.label_global(&symbol);
}

/// Exposes GC controls, bounding collection exceptions before returning to Rust.
fn emit_gc_lifecycle_wrappers(emitter: &mut Emitter) {
    gc_boundary::emit_gc_collection_boundary(emitter);
    let branch = match emitter.target.arch {
        Arch::AArch64 => "b",
        Arch::X86_64 => "jmp",
    };
    for (wrapper, target) in [
        ("__elephc_eval_gc_disable", "__rt_gc_disable"),
        ("__elephc_eval_gc_enable", "__rt_gc_enable"),
        ("__elephc_eval_gc_enabled", "__rt_gc_enabled"),
        ("__elephc_eval_gc_mem_caches", "__rt_gc_mem_caches"),
        ("__elephc_eval_gc_status_metric", "__rt_gc_status_metric"),
    ] {
        label_c_global(emitter, wrapper);
        emitter.instruction(&format!("{branch} {target}"));                     // non-collecting controls return through their internal runtime helper
    }
}


