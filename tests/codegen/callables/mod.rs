//! Purpose:
//! Groups the callables integration test submodules into the parent suite.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Submodules group focused fixtures for closures, closure array-literal returns, expr calls, language features, constants and system, state and variadics, argument introspection, callable strings, compiler-generated local visibility, callable dispatch branch reach, shared boxed-callable selectors, methods callable only from their class scope, where descriptor thunks land relative to their caller, untyped parameters that receive a closure beside another kind of value, runtime unpacks into variadic builtins, functions called through a name known only at run time, and static-method callable arrays and named `call_user_func*()` arguments.

mod boxed_calls;
mod callable_param_merge;
mod shared_boxed_dispatch;
mod shared_selectors;
mod branch_reach;
mod callable_strings;
mod declared_callable_values;
mod scope_method_callables;
mod closure_array_returns;
mod closure_call_returns;
mod closure_binding_scopes;
mod closures;
mod dynamic_first_class;
mod closure_factory_forms;
mod property_callable_metadata;
mod expr_calls;
mod runtime_name_calls;
mod callable_array_dispatch;
mod func_args;
mod language_features;
mod constants_and_system;
mod core_reflection;
mod core_hook_introspection;
mod core_spread_regressions;
mod core_error_regressions;
mod core_last_error;
mod core_ini_config;
mod core_time_limit;
mod core_process_info;
mod core_time_sleep;
mod core_process_title;
mod core_syslog;
mod core_assert;
mod core_forward_static_call;
mod core_shutdown_functions;
mod core_tick_functions;
mod core_warning_fragments;
mod core_reflection_regressions;
mod core_native_subclasses;
mod core_inventory_regressions;
mod core_backtrace_regressions;
mod core_generated_local_visibility;
mod core_runtime_introspection;
mod state_and_variadics;
mod method_runtime_spreads;
mod thunk_layout;
mod pipe;
mod untyped_closure_params;
mod variadic_builtin_spreads;
