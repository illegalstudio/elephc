//! Purpose:
//! End-to-end codegen test binary for `eval()` and the Magician interpreter bridge.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - The codegen suite is split into six `codegen_tests_*` binaries by domain so a library edit
//!   recompiles them in parallel; test names keep the `codegen::<module>::` path, and CI selects
//!   the family with `binary(/^codegen_tests_/)`.
//! - Each binary mounts the shared runner helpers; the ones a domain never calls are expected.

#[allow(dead_code)]
#[path = "support/managed_pcre2.rs"]
mod managed_pcre2_support;

#[allow(dead_code, unused_imports, unused_macros)]
#[path = "codegen/support/mod.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/locals_retype_fixtures.rs"]
mod locals_retype_fixtures;

mod codegen {
    mod eval;
    mod eval_generics;
    mod eval_builtin_parity;
    mod eval_callable_ref_errors;
    mod eval_callables;
    mod eval_callback_receiver_ownership;
    mod eval_closures;
    mod eval_constructors;
    mod eval_reflection_invocation;
    mod eval_global_scope;
    mod eval_escape_guard;
    mod eval_fragment_constructs;
    mod eval_scope_access_mask;
    mod eval_native_catalog;
    mod eval_undefined_functions;
    mod eval_deferred_catalog;
    mod eval_native_string_context;
    mod eval_property_name_lifetimes;
    mod eval_reference_returns;
    mod eval_runtime_bridge;
    mod eval_static_targets;
    mod eval_nul_byte_paths;
    mod eval_cross_context_types;
    mod eval_global_sync;
    mod eval_filter_var;
    mod eval_interface_returns;
    mod eval_native_method_retention;
    mod eval_parse_str;
    mod eval_protected_callbacks;
    mod eval_runtime_symbol_links;
    mod eval_framework_idioms;
    mod eval_framework_boundaries;
    mod eval_dynamic_properties;
    mod eval_reference_properties;
    mod eval_native_method_errors;
    mod eval_foreach_object;
    mod eval_compiled_foreach;
    mod eval_fragment_diagnostics;
    mod eval_scope_lifetimes;
    mod eval_heredoc;
    mod eval_reflection_property_values;
}
