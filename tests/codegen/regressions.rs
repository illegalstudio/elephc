//! Purpose:
//! Groups the regressions integration test submodules into the parent suite.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Submodules group focused fixtures for scalars and regex, arrays, syntax edges, closures and refs, string memory, symbol collisions, pinned fixes for issues main already resolves, and related suites.

use crate::support::*;

#[path = "regressions/scalars_and_regex.rs"]
mod scalars_and_regex;
#[path = "regressions/arrays.rs"]
mod arrays;
#[path = "regressions/syntax_edges.rs"]
mod syntax_edges;
#[path = "regressions/closures_and_refs.rs"]
mod closures_and_refs;
#[path = "regressions/string_memory.rs"]
mod string_memory;
#[path = "regressions/pinned_fixed_issues.rs"]
mod pinned_fixed_issues;
#[path = "regressions/builtins_misc.rs"]
mod builtins_misc;
#[path = "regressions/php_src_parity.rs"]
mod php_src_parity;
#[path = "regressions/concat_buffer_args.rs"]
mod concat_buffer_args;
#[path = "regressions/param_inference.rs"]
mod param_inference;
#[path = "regressions/method_array_assoc_param.rs"]
mod method_array_assoc_param;
#[path = "regressions/borrowed_array_widening.rs"]
mod borrowed_array_widening;
#[path = "regressions/mixed_method_dispatch.rs"]
mod mixed_method_dispatch;
#[path = "regressions/switch_and_float_params.rs"]
mod switch_and_float_params;
#[path = "regressions/loose_comparison_batch.rs"]
mod loose_comparison_batch;
#[path = "regressions/deep_comparison.rs"]
mod deep_comparison;
#[path = "regressions/loose_comparison_ref_cells.rs"]
mod loose_comparison_ref_cells;
#[path = "regressions/loose_comparison_callable_values.rs"]
mod loose_comparison_callable_values;
#[path = "regressions/loose_comparison_checker_flow.rs"]
mod loose_comparison_checker_flow;
#[path = "regressions/return_this_ownership.rs"]
mod return_this_ownership;
#[path = "regressions/symbol_collisions.rs"]
mod symbol_collisions;
#[path = "regressions/fixed_issue_behaviour.rs"]
mod fixed_issue_behaviour;
#[path = "regressions/fixed_issue_leaks.rs"]
mod fixed_issue_leaks;
#[path = "regressions/large_runtime_outputs.rs"]
mod large_runtime_outputs;
#[path = "regressions/closure_suppressed_returns.rs"]
mod closure_suppressed_returns;
#[path = "regressions/soundness_constructor_args.rs"]
mod soundness_constructor_args;
#[path = "regressions/soundness_declared_returns.rs"]
mod soundness_declared_returns;
#[path = "regressions/soundness_dispatch_returns.rs"]
mod soundness_dispatch_returns;
#[path = "regressions/soundness_recursive_params.rs"]
mod soundness_recursive_params;
#[path = "regressions/soundness_redeclared_slots.rs"]
mod soundness_redeclared_slots;
#[path = "regressions/soundness_return_joins.rs"]
mod soundness_return_joins;
#[path = "regressions/soundness_try_catch_join.rs"]
mod soundness_try_catch_join;
#[path = "regressions/soundness_variadic_elements.rs"]
mod soundness_variadic_elements;
