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
pub(crate) mod hydration;
/// Trait flattening and resolution.
pub mod traits;
/// Array key type inference, normalization, and PHP integer/string coercion rules.
mod array_keys;
/// Profile-aware normalization of statically keyed mixed array literals.
mod array_literals;
/// Whether an un-hinted declaration returns one of its untyped parameters; shared so the
/// checker and EIR lowering cannot disagree about the recorded return type (issue #576).
pub mod dynamic_params;
/// Array storage-representation conversions shared by checking and lowering.
mod array_storage;
/// `(array)` cast classification shared by checking and lowering.
mod array_cast;
/// Call argument planning: named, positional, and spread semantics.
pub(crate) mod call_args;
/// Shared detection of lazy lexical errors in normalized default expression trees.
pub(crate) mod deferred_defaults;
/// Fiber/stack introspection for async and coroutine analysis.
pub(crate) mod fibers;
/// `ext/filter` validation identifiers, flags, and static option parsing.
///
/// The identifiers themselves are catalogued; this module is the compiler's own lookup table
/// for folding a `FILTER_*` literal and for parsing the static `options` array, which the
/// catalog has no shape for.
/// C FFI type mapping utilities.
mod ffi;
/// PHP parameter-binding rules: coercive scalar binding and callable-name strings.
pub(crate) mod param_binding;
/// Runtime instance checks admitted at class-like boundaries for `mixed` sources.
pub(crate) mod object_boundary;
/// PHP type spelling shared by parameter and property diagnostics.
pub(crate) mod diagnostic_names;
/// Target-aware `ext/pcntl` integer constants shared by checker and codegen.
pub(crate) mod pcntl_constants;
/// Late-static `static::method()` targets that only descendants declare.
pub(crate) mod late_static_dispatch;
/// PHP type model and type environment for tracking variable types.
mod model;
pub(crate) mod object_operators;
/// Return-to-argument storage alias summaries used by ownership lowering.
mod return_alias;
mod return_boundary;
pub(crate) use return_boundary::declared_int_return_requires_validation;
/// Type checker result types and the `check` entry point.
mod result;
/// Shared builtin Reflection ancestry for public metadata property write handlers.
pub(crate) mod reflection_properties;
pub(crate) mod method_order;
/// Class, interface, enum, and FFI schema definitions.
mod schema;

pub(crate) mod instanceof_intersection;
/// `assert($x instanceof C)` statements, which narrow `$x` for the code after them.
mod asserted_instanceof;
pub(crate) use asserted_instanceof::asserted_instanceof_condition;

pub(crate) mod private_scope;
/// Function signature representation and builtin signature helpers.
///
/// Crate-visible because the descriptor variadic storage contract
/// (`signatures::descriptor_variadic_container` and its predicates) has to be asked the SAME
/// question by the checker, by EIR lowering, and by the runtime callable invoker. A contract
/// three layers must agree on cannot be re-spelled behind a narrow re-export in each of them.
pub(crate) mod signatures;
/// Target-dependent values of `ICONV_IMPL` / `ICONV_VERSION`.
pub(crate) mod iconv_constants;
/// Version-sensitive integer constants exposed by PHP's tokenizer surface.
pub(crate) mod token_constants;
/// The compiler's view over the shared builtin class catalog.
pub(crate) mod builtin_classes;
/// The compiler's view over the shared global-constant catalog.
pub(crate) mod predefined_constants;
/// `defined('Class::CONST')` existence lookup over class/interface/enum metadata.
mod defined;
/// Type checker diagnostics and warnings.
mod warnings;

pub(crate) use array_literals::{fold_spreadless_mixed_array_literal, php_float_array_key};
pub(crate) use array_keys::{
    array_key_contiguity_is_unproven, array_key_type_from_value_type,
    empty_array_key_requires_hash_storage, is_php_integer_array_key,
    merge_array_key_types, nonempty_array_key_forces_hash_storage,
    nonempty_array_key_stays_in_range, normalized_array_key_type,
    parse_php_string_offset_literal, static_array_key_forces_hash_storage,
};
pub(crate) use array_cast::{array_cast_result_type, php_cast_result_type, ArrayCast};
pub(crate) use array_storage::{
    array_storage_conversion, binds_packed_argument_to_hash, binds_packed_reference_argument,
    is_written_reference_array_param, join_array_storage_conversion,
    packed_argument_hash_storage, packed_reference_argument_storage,
};
pub use ffi::{
    align_up, ctype_field_layout, ctype_to_abi_type, ctype_to_php_type, packed_type_layout,
    packed_type_size, width_spelling_hint, width_type_from_type_expr,
    ExternAbiType, ScalarWidth,
};
pub use model::{PhpType, TypeEnv};
pub(crate) use model::{
    eir_value_php_type, is_nullable_pointer_type, is_pointer_element_indexed_array,
    is_unboxed_scalar_type,
    box_tagged_scalar_array_elements,
    merge_local_pointer_targets, merge_pointer_elements, mixed_box_php_type,
    nullable_pointer_union_member, pointer_element_read_type, pointer_param_display,
};
pub(crate) use return_alias::{
    collect_return_alias_summaries, summarize_callable_return_alias, DispatchFoldKey,
    ReturnAliasSummaries, ReturnArgAlias,
};
pub(crate) use result::{
    ElementValueViews, LocalValueReadTypes, LoopStorageTypes, PromotableArrays,
};
pub use checker::CheckOptions;
// `check_with_target` is superseded by `check_with_target_and_options` on the
// production compile path; it stays public for tests that don't need `CheckOptions`.
#[allow(unused_imports)]
pub use result::{check_with_options_and_bounds, check_with_target, check_with_target_and_bounds};
pub use result::{check_with_target_and_options, ArrayPushPropertyPlan, CheckResult, ThrowAccessInfo, ThrowAccessKind};
pub use schema::{constructor_owner, private_property_init_thunk_classes, visible_class_name};
pub use schema::{
    class_declares_private_property, class_inherits_from, object_payload_size,
    property_name_shadows_ancestor_private_slot, resolve_property_name,
    scope_shares_class_hierarchy, PropertyNameResolution,
};
pub use schema::{
    AttrArgEntry, AttrArgValue, AttrKey, ClassInfo, EnumCaseInfo, EnumCaseValue, EnumInfo,
    ExternClassInfo, ExternFieldInfo, ExternFunctionSig, InterfaceInfo, NarrowedVtableSlot,
    PackedClassInfo, PackedFieldInfo, PropertyHookContract,
};
pub use schema::{ClassBindingFacts, OwnedReferenceSlot, PropertyReferenceGuard, TraitCollisionDefault};
pub(crate) use schema::{collect_attribute_args, collect_attribute_names};
pub(crate) use defined::{
    class_like_constant_is_defined, class_like_constant_scope_error,
    defined_late_static_member,
};
pub(crate) use signatures::{
    builtin_call_sig, callable_wrapper_sig, first_class_callable_builtin_sig,
};
pub use signatures::FunctionSig;

/// Type checks the program after name resolution. Returns `CheckResult` with type
/// metadata, function/class/interface/enum info, warnings, required libraries, and the
/// internal `Mixed` type for heterogeneous assoc-array values. Runs before optimization/codegen.
#[allow(dead_code)]
pub fn check(
    program: &crate::parser::ast::Program,
) -> Result<CheckResult, crate::errors::CompileError> {
    result::check(program)
}

/// Type checks the program on the host platform with explicit `CheckOptions`
/// (e.g. `--strict-locals`). See `check` for the default-options behavior.
#[allow(dead_code)]
pub fn check_with_options(
    program: &crate::parser::ast::Program,
    options: CheckOptions,
) -> Result<CheckResult, crate::errors::CompileError> {
    result::check_with_options(program, options)
}

/// Whether `class_name` can be a userspace stream filter: it or an ancestor is a class
/// `stream_filter_register()` names, or extends `php_user_filter`. With a registration that names
/// its class at run time (`registered` is `None`), any class can. The checker and the EIR metadata
/// keep the filter contract's raw-argument ABI for such a class only.
pub(crate) fn is_user_filter_class(
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
    registered: Option<&crate::fast_hash::FastSet<String>>,
    class_name: &str,
) -> bool {
    let Some(registered) = registered else {
        return true;
    };
    let mut current = Some(class_name);
    let mut depth = 0;
    while let Some(name) = current {
        let name = name.trim_start_matches('\\');
        if name.eq_ignore_ascii_case("php_user_filter")
            || registered.contains(&crate::names::php_symbol_key(name))
        {
            return true;
        }
        depth += 1;
        if depth > 64 {
            return false;
        }
        current = classes.get(name).and_then(|info| info.parent.as_deref());
    }
    false
}

/// The checker/EIR scope key of the top-level program body.
///
/// `#` is never part of a PHP identifier, so no user function (not even one named `main`) can
/// share this key, its loop storage facts, or its promotable-array walk state.
pub(crate) const TOP_LEVEL_SCOPE: &str = "#main";

/// Returns the stable checker/EIR scope key for a closure nested at `span`.
pub(crate) fn nested_loop_storage_scope(parent: &str, span: crate::span::Span) -> String {
    format!("{}{CLOSURE_SCOPE_SEPARATOR}{}:{}", parent, span.line, span.col)
}

/// Reserved boundary between a body scope and one of its lexical closure scopes.
const CLOSURE_SCOPE_SEPARATOR: &str = "::closure@";

/// Matches one body or its lexical closures without matching a similarly named body.
pub(crate) fn loop_storage_scope_is_within(scope: &str, parent: &str) -> bool {
    scope.strip_prefix(parent)
        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(CLOSURE_SCOPE_SEPARATOR))
}
