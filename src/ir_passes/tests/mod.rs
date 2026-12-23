//! Purpose:
//! Unit tests for Phase 06 IR-level passes, built on hand-constructed EIR.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Functions are built with `crate::ir::Builder` so the tests exercise the
//!   real IR data model without going through AST lowering.

mod array_fill_loop_test;
mod array_map_sum_add_int_sink_test;
mod array_get_bounds_test;
mod array_sum_loop_test;
mod branch_simplify_test;
mod borrowed_receiver_roots_test;
mod boxed_narrowing_test;
mod bounded_mixed_counter_test;
mod bounded_mixed_counter_consumers_test;
mod bounded_mixed_counter_seed_test;
mod buffer_access_test;
mod buffer_property_reuse_test;
mod buffer_property_loops_test;
mod buffer_object_loops_test;
mod abs_int_sink_test;
mod json_decode_count_sink_test;
mod json_encode_len_sink_test;
mod sqrt_add_int_sink_test;
mod strpos_int_sink_test;
mod array_sum_int_direct_test;
mod array_sum_int_sink_test;
mod checked_int_sink_test;
mod checked_int_sink_bound_test;
mod checked_numeric_chain_test;
mod clobber_test;
mod concat_reset_test;
mod typed_container_concat_reset_test;
mod const_fold_test;
mod count_hoist_test;
mod cse_test;
mod dead_inst_test;
mod dead_store_test;
mod dominance_test;
mod driver_test;
mod fresh_mixed_transfer_test;
mod owned_temporary_transfer_test;
mod guard_facts_test;
mod identity_arith_test;
mod inline_test;
mod method_inline_test;
mod numeric_closure_calls_test;
mod integer_range_test;
mod integer_range_checked_bound_test;
mod integer_range_regression_test;
mod immutable_local_loads_test;
mod intervals_test;
mod licm_test;
mod liveness_test;
mod loops_test;
mod loop_optimize_test;
mod mem2reg_test;
mod peephole_test;
mod tagged_box_test;
mod array_operator_operands_test;
mod raw_promotable_loop_test;
mod lazy_boxed_accumulator_test;
mod regalloc_edges_test;
mod regalloc_test;
mod rematerialize_test;
mod receiver_value_alias_test;

mod tail_call_test;
