//! Purpose:
//! Groups the object-oriented PHP integration test submodules into the parent suite.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Submodules group focused fixtures for instanceof, traits, inheritance, interfaces, class modifiers and properties, and related suites.

use crate::support::*;

#[path = "oop/instanceof.rs"]
mod instanceof;
#[path = "oop/traits.rs"]
mod traits;
#[path = "oop/inheritance.rs"]
mod inheritance;
#[path = "oop/final_class_dispatch.rs"]
mod final_class_dispatch;
#[path = "oop/interfaces.rs"]
mod interfaces;
#[path = "oop/modifiers_and_properties.rs"]
mod modifiers_and_properties;
#[path = "oop/lexical_property_defaults.rs"]
mod lexical_property_defaults;
#[path = "oop/nested_default_review.rs"]
mod nested_default_review;
mod nested_default_grok_scope;
mod nested_default_review_boundaries;
mod nested_default_compound_review;
mod nested_default_numeric_review;
#[path = "oop/readonly_initialization.rs"]
mod readonly_initialization;
#[path = "oop/readonly_native_properties.rs"]
mod readonly_native_properties;
#[path = "oop/callables/mod.rs"]
mod callables;
#[path = "oop/union_types.rs"]
mod union_types;
#[path = "oop/relative_types.rs"]
mod relative_types;
#[path = "oop/constructor_owner.rs"]
mod constructor_owner;
#[path = "oop/anonymous_classes.rs"]
mod anonymous_classes;
#[path = "oop/intersection_types.rs"]
mod intersection_types;
#[path = "oop/dynamic_dispatch.rs"]
mod dynamic_dispatch;
#[path = "oop/optional_parameter_widening.rs"]
mod optional_parameter_widening;
#[path = "oop/return_representation_override.rs"]
mod return_representation_override;
#[path = "oop/array_access_override.rs"]
mod array_access_override;
#[path = "oop/misc.rs"]
mod misc;
#[path = "oop/attributes.rs"]
mod attributes;
#[path = "oop/reflection_array_constants.rs"]
mod reflection_array_constants;
#[path = "oop/reflection_static_lifetimes.rs"]
mod reflection_static_lifetimes;
#[path = "oop/constants.rs"]
mod constants;
#[path = "oop/abstract_properties.rs"]
mod abstract_properties;
#[path = "oop/property_hooks.rs"]
mod property_hooks;
#[path = "oop/datetime.rs"]
mod datetime;
#[path = "oop/datetime_lazy_evaluation.rs"]
mod datetime_lazy_evaluation;
#[path = "oop/datetime_static_returns.rs"]
mod datetime_static_returns;
#[path = "oop/reflection_properties.rs"]
mod reflection_properties;
#[path = "oop/reflection_functions.rs"]
mod reflection_functions;
#[path = "oop/reflection_materialized_slots.rs"]
mod reflection_materialized_slots;
#[path = "oop/reflection_methods.rs"]
mod reflection_methods;
#[path = "oop/reflection_construction.rs"]
mod reflection_construction;
#[path = "oop/class_relation_names.rs"]
mod class_relation_names;

/// A property write whose receiver is statically `mixed` or an object union.
mod mixed_receiver_property_writes;
#[path = "oop/static_receiver_lifetime.rs"]
mod static_receiver_lifetime;
#[path = "oop/static_receiver_dynamic.rs"]
mod static_receiver_dynamic;
#[path = "oop/receiver_class_callables.rs"]
mod receiver_class_callables;
#[path = "oop/reflection_attribute_filter.rs"]
mod reflection_attribute_filter;
#[path = "oop/reflection_to_string.rs"]
mod reflection_to_string;
#[path = "oop/reflection_union_type.rs"]
mod reflection_union_type;
#[path = "oop/reflection_to_string_review.rs"]
mod reflection_to_string_review;
#[path = "oop/reflection_to_string_fallbacks.rs"]
mod reflection_to_string_fallbacks;
#[path = "oop/readonly_setter_review.rs"]
mod readonly_setter_review;
#[path = "oop/readonly_store_box_review.rs"]
mod readonly_store_box_review;

#[path = "oop/magic_cached_properties.rs"]
mod magic_cached_properties;

/// Compiles a reflection-dump fixture and removes PHP's absolute `@@` source lines.
///
/// The fixture runs from a fresh temp directory, so its absolute path is not a stable
/// expectation. The migrated php-src corpus asserts the same line through an EXPECTF `%s`
/// wildcard; these older unit fixtures keep their exact shape without it.
pub(super) fn compile_reflection_dump(source: &str) -> String {
    let output = compile_and_run(source);
    let ends_with_newline = output.ends_with('\n');
    let mut result = output
        .lines()
        .filter(|line| !line.trim_start().starts_with("@@ "))
        .collect::<Vec<_>>()
        .join("\n");
    if ends_with_newline {
        result.push('\n');
    }
    result
}

#[path = "oop/reflection_argument_checks.rs"]
mod reflection_argument_checks;
#[path = "oop/reflection_builtin_invocation.rs"]
mod reflection_builtin_invocation;
#[path = "oop/reflection_declarations.rs"]
mod reflection_declarations;
#[path = "oop/throwable_traces.rs"]
mod throwable_traces;
#[path = "oop/reflection_live_state.rs"]
mod reflection_live_state;
#[path = "oop/reflection_versions.rs"]
mod reflection_versions;
#[path = "oop/runtime_class_dispatch.rs"]
mod runtime_class_dispatch;
