//! Purpose:
//! Unit tests for Phase 06 IR-level passes, built on hand-constructed EIR.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Functions are built with `elephc_ir::Builder` so the tests exercise the
//!   real IR data model without going through AST lowering.

pub mod array_fill_loop_test;
pub mod array_map_sum_add_int_sink_test;
pub mod array_get_bounds_test;
pub mod array_sum_loop_test;
pub mod branch_simplify_test;
pub mod bounded_mixed_counter_test;
pub mod bounded_mixed_counter_consumers_test;
pub mod bounded_mixed_counter_seed_test;
pub mod buffer_access_test;
pub mod buffer_property_reuse_test;
pub mod buffer_property_loops_test;
pub mod abs_int_sink_test;
pub mod json_decode_count_sink_test;
pub mod json_encode_len_sink_test;
pub mod sqrt_add_int_sink_test;
pub mod strpos_int_sink_test;
pub mod array_sum_int_direct_test;
pub mod array_sum_int_sink_test;
pub mod checked_int_sink_test;
pub mod checked_int_sink_bound_test;
pub mod checked_numeric_chain_test;
pub mod clobber_test;
pub mod concat_reset_test;
pub mod typed_container_concat_reset_test;
pub mod const_fold_test;
pub mod count_hoist_test;
pub mod cse_test;
pub mod dead_inst_test;
pub mod dead_store_test;
pub mod dominance_test;
pub mod driver_test;
pub mod fresh_mixed_transfer_test;
pub mod guard_facts_test;
pub mod identity_arith_test;
pub mod inline_test;
pub mod numeric_closure_calls_test;
pub mod integer_range_test;
pub mod integer_range_checked_bound_test;
pub mod integer_range_regression_test;
pub mod immutable_local_loads_test;
pub mod intervals_test;
pub mod licm_test;
pub mod liveness_test;
pub mod loops_test;
pub mod loop_optimize_test;
pub mod mem2reg_test;
pub mod peephole_test;
pub mod tagged_box_test;
pub mod regalloc_edges_test;
pub mod regalloc_test;
pub mod receiver_value_alias_test;

