//! Purpose:
//! Provides the public type-system entry point used by the compile pipeline.
//! Re-exports type models, signatures, schemas, call-argument planning, warnings, and checker results.
//!
//! Called from:
//! - `crate::pipeline::compile()`
//!
//! Key details:
//! - `check()` runs after name resolution and before optimization/codegen so later passes receive canonical type metadata.

/// Type checking module.
pub mod checker;
/// The shared syntactic test for a spelling of the `unserialize` builtin.
pub use elephc_resolver::hydration;
/// Trait flattening and resolution.
pub use elephc_resolver::types_traits as traits;
/// Array key type inference, normalization, and PHP integer/string coercion rules.
pub use elephc_core::array_keys;
/// Profile-aware normalization of statically keyed mixed array literals.
pub use elephc_resolver::array_literals;
/// Whether an un-hinted declaration returns one of its untyped parameters; shared so the
/// checker and EIR lowering cannot disagree about the recorded return type (issue #576).
pub use elephc_core::dynamic_params;
/// Array storage-representation conversions shared by checking and lowering.
pub use elephc_core::array_storage;
/// `(array)` cast classification shared by checking and lowering.
mod array_cast;
/// Call argument planning: named, positional, and spread semantics.
pub use elephc_core::call_args;
/// Shared detection of lazy lexical errors in normalized default expression trees.
pub use elephc_resolver::deferred_defaults;
/// Fiber/stack introspection for async and coroutine analysis.
pub mod fibers;
/// C FFI type mapping utilities.
pub use elephc_core::ffi;
/// PHP parameter-binding rules: coercive scalar binding and callable-name strings.
pub use elephc_core::param_binding;
/// Runtime instance checks admitted at class-like boundaries for `mixed` sources.
pub use elephc_core::object_boundary;
/// PHP type spelling shared by parameter and property diagnostics.
pub use elephc_core::diagnostic_names;
/// Target-aware `ext/pcntl` integer constants shared by checker and codegen.
pub use elephc_core::pcntl_constants;
/// PHP type model and type environment for tracking variable types.

pub use elephc_core::object_operators;
/// Return-to-argument storage alias summaries used by ownership lowering.
pub use elephc_core::return_alias;
pub use elephc_core::return_boundary;
pub use return_boundary::declared_int_return_requires_validation;
/// Type checker result types and the `check` entry point.
pub mod result;
/// Shared builtin Reflection ancestry for public metadata property write handlers.
pub use elephc_core::reflection_properties;
pub use elephc_core::method_order;
/// Class, interface, enum, and FFI schema definitions.
pub use elephc_core::schema;
/// Function signature representation and builtin signature helpers.
///
/// Crate-visible because the descriptor variadic storage contract
/// (`signatures::descriptor_variadic_container` and its predicates) has to be asked the SAME
/// question by the checker, by EIR lowering, and by the runtime callable invoker. A contract
/// three layers must agree on cannot be re-spelled behind a narrow re-export in each of them.
pub use elephc_core::signatures;
/// The compiler's view over the shared builtin class catalog.
pub use elephc_core::builtin_classes;
/// The compiler's view over the shared global-constant catalog.
pub use elephc_core::predefined_constants;
/// `defined('Class::CONST')` existence lookup over class/interface/enum metadata.
pub use elephc_core::defined;
/// Type checker diagnostics and warnings.
pub use elephc_core::warnings;

pub use array_literals::{fold_spreadless_mixed_array_literal, php_float_array_key};
pub use array_keys::{
    array_key_contiguity_is_unproven, array_key_type_from_value_type,
    empty_array_key_requires_hash_storage, is_php_integer_array_key,
    merge_array_key_types, nonempty_array_key_forces_hash_storage,
    nonempty_array_key_stays_in_range, normalized_array_key_type,
    parse_php_string_offset_literal, static_array_key_forces_hash_storage,
};
pub use array_cast::{array_cast_result_type, php_cast_result_type, ArrayCast};
pub use array_storage::{
    array_storage_conversion, binds_packed_argument_to_hash, binds_packed_reference_argument,
    is_written_reference_array_param, join_array_storage_conversion,
    packed_argument_hash_storage, packed_reference_argument_storage,
};
pub use elephc_core::ffi_types::{width_spelling_hint, width_type_from_type_expr};
pub use ffi::{
    align_up, ctype_field_layout, ctype_to_abi_type, ctype_to_php_type, packed_type_layout,
    packed_type_size,
    ExternAbiType, ScalarWidth,
};
pub use elephc_core::value_model::{PhpType, TypeEnv};
pub use elephc_core::value_model::{
    eir_value_php_type, is_nullable_pointer_type, is_pointer_element_indexed_array,
    is_unboxed_scalar_type,
    box_tagged_scalar_array_elements,
    merge_local_pointer_targets, merge_pointer_elements, mixed_box_php_type,
    nullable_pointer_union_member, pointer_element_read_type, pointer_param_display,
};
pub use return_alias::{
    collect_return_alias_summaries, summarize_callable_return_alias, ReturnAliasSummaries,
    ReturnArgAlias,
};
pub use result::{
    ElementValueViews, LocalValueReadTypes, LoopStorageTypes, PromotableArrays,
};
pub use checker::CheckOptions;
// `check_with_target` is superseded by `check_with_target_and_options` on the
// production compile path; it stays public for tests that don't need `CheckOptions`.
#[allow(unused_imports)]
pub use result::{check_with_options_and_bounds, check_with_target, check_with_target_and_bounds};
pub use result::{check_with_target_and_options, ArrayPushPropertyPlan, CheckResult, ThrowAccessInfo, ThrowAccessKind};
pub use schema::{constructor_owner, visible_class_name};
pub use schema::{
    class_declares_private_property, class_inherits_from,
    property_name_shadows_ancestor_private_slot, resolve_property_name,
    scope_shares_class_hierarchy, PropertyNameResolution,
};
pub use schema::{
    AttrArgEntry, AttrArgValue, AttrKey, ClassInfo, EnumCaseInfo, EnumCaseValue, EnumInfo,
    ExternClassInfo, ExternFieldInfo, ExternFunctionSig, InterfaceInfo, NarrowedVtableSlot,
    PackedClassInfo, PackedFieldInfo, PropertyHookContract,
};
pub use schema::{ClassBindingFacts, TraitCollisionDefault};
pub use schema::{collect_attribute_args, collect_attribute_names};
pub use defined::{
    class_like_constant_is_defined, class_like_constant_scope_error,
    defined_late_static_member,
};
pub use signatures::{
    builtin_call_sig, callable_wrapper_sig, first_class_callable_builtin_sig,
};
pub use signatures::FunctionSig;

/// Type checks the program after name resolution. Returns `CheckResult` with type
/// metadata, function/class/interface/enum info, warnings, required libraries, and the
/// internal `Mixed` type for heterogeneous assoc-array values. Runs before optimization/codegen.
#[allow(dead_code)]
pub fn check(
    program: &elephc_chopper::syntax::parser::ast::Program,
) -> Result<CheckResult, elephc_core::errors::CompileError> {
    result::check(program)
}

/// Type checks the program on the host platform with explicit `CheckOptions`
/// (e.g. `--strict-locals`). See `check` for the default-options behavior.
#[allow(dead_code)]
pub fn check_with_options(
    program: &elephc_chopper::syntax::parser::ast::Program,
    options: CheckOptions,
) -> Result<CheckResult, elephc_core::errors::CompileError> {
    result::check_with_options(program, options)
}

/// The checker/EIR scope key of the top-level program body.
///
/// `#` is never part of a PHP identifier, so no user function (not even one named `main`) can
/// share this key, its loop storage facts, or its promotable-array walk state.
pub use elephc_core::scope_names::{
    loop_storage_scope_is_within, nested_loop_storage_scope, TOP_LEVEL_SCOPE,
};
#[allow(unused_imports)]
pub use elephc_core::scope_names::CLOSURE_SCOPE_SEPARATOR;

#[cfg(test)]
#[ctor::ctor]
fn install_test_hook_stubs() {
    use elephc_core::hooks;
    hooks::install_prelude_hooks::set(|| ());
    hooks::builtin_callable_takes_callback_params::set(|_| false);
    hooks::strict_php_hidden_builtin_for_profile::set(elephc_builtins::checker_builtins::catalog::strict_php_hidden_builtin_for_profile);
    hooks::strict_php_hidden_builtin::set(elephc_builtins::checker_builtins::catalog::strict_php_hidden_builtin);
    hooks::is_php_visible_builtin_function_for_profile::set(|_, _| true);
    hooks::is_php_visible_builtin_function_for_target::set(|_, _, _| true);
    hooks::builtin_registry_lookup_exists::set(|name| elephc_builtins::registry::lookup(name).is_some());
    hooks::canonical_builtin_function_name::set(elephc_builtins::checker_builtins::canonical_builtin_function_name);
    hooks::fold_constant_expression::set(|e| e);
    hooks::fold_stmt::set(|s| s);
    hooks::float_key_is_silent::set(|_| false);
    hooks::timezone_version_string::set(String::new);
    hooks::active_fold_target::set(|| None);
    hooks::active_fold_user_function_exists::set(|_| false);
    hooks::namespace_fallback_resolve_call::set(|_, _, _| None);
    hooks::namespace_fallback_resolve_name::set(|n| n);
    hooks::strict_php_is_enabled::set(|| false);
    hooks::parse_literal_fragment::set(elephc_resolver::eval_aot::parse_literal_fragment);
    hooks::builtin_function_sig::set(elephc_builtins::registry::function_sig);
    hooks::fold_block::set(|stmts| stmts);
    hooks::fold_callable_body::set(|body, _| body);
    hooks::active_target_guard_condition::set(|| false);
    hooks::builtin_lookup_or_callback_param::set(|_| false);
    hooks::compiler_only_builtin::set(elephc_builtins::checker_builtins::catalog::compiler_only_builtin);
    hooks::builtin_registry_first_class_callable_sig::set(elephc_builtins::registry::first_class_callable_sig);
    hooks::builtin_result_is_proven_independent::set(|_| false);
}
