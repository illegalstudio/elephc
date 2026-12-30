//! Purpose:
//! IR-level analyses and transformations over EIR functions. Phase 06 starts
//! here with liveness analysis, the foundation for the linear-scan register
//! allocator. Scalar promotion, peephole, CSE, and LICM live alongside it.
//!
//! Called from:
//! - `crate::pipeline::compile()` after AST-to-EIR lowering, before codegen.
//!
//! Key details:
//! - Passes are either read-only analyses that produce sidecar tables (e.g.
//!   liveness, allocation) or in-place transformations driven by the fixed-point
//!   `driver`, which re-validates each function after every pass in debug/test
//!   builds.

pub mod allocation;
pub mod array_fill_loop;
pub mod array_map_sum_add_int_sink;
pub mod array_get_bounds;
pub mod abs_int_sink;
pub mod array_filter_count_hoist;
pub mod array_map_sum_cache;
pub mod array_sum_int_bounds;
pub mod array_sum_int_direct;
pub mod array_sum_int_sink;
pub mod standard_trim_len_sink;
pub mod string_len_sink;
pub mod json_decode_count_sink;
pub mod json_encode_len_sink;
pub mod sqrt_add_int_sink;
pub mod sqrt_sum_loop;
pub mod json_decode_count_hoist;
pub mod parse_url_count_sink;
pub mod inet_pton_len_sink;
pub mod strip_tags_len_sink;
pub mod strpos_int_sink;
pub mod count_chars_count_sink;
pub mod str_split_count_sink;
pub mod base64_decode_len_sink;
pub mod mb_catalog_count_sink;
pub mod mb_detect_order_single_sink;
pub mod gz_len_hoist;
pub mod gz_literal_roundtrip_len_sink;
pub mod hash_algos_count_hoist;
pub mod hash_const_sink;
pub mod iconv_mime_literal_sink;
pub mod iconv_position_const_sink;
pub mod mb_parse_str_literal_sink;
pub mod mb_strlen_const_local_sink;
pub mod openssl_cbc_len_sink;
pub mod openssl_cipher_iv_length_const_sink;
pub mod mb_strstr_len_const_sink;
pub mod mb_numericentity_len_sink;
pub mod mb_strimwidth_len_sink;
pub mod strstr_len_sink;
pub mod token_get_all_count_hoist;
pub mod array_sum_loop;
pub mod boxed_narrowing;
pub mod bounded_mixed_counter;
pub mod array_operator_operands;
pub mod raw_promotable_loop;
pub mod lazy_boxed_accumulator;
pub mod branch_simplify;
pub mod borrowed_receiver_roots;
pub mod receiver_local_roots;
pub mod buffer_access;
pub mod buffer_property_reuse;
pub mod buffer_property_loops;
pub mod buffer_property_receivers;
pub mod guarded_buffer_prefix;
pub mod guard_facts;
pub mod by_ref_alias;
pub mod checked_int_sink;
pub mod checked_numeric_chain;
pub mod cfg;
pub mod clobber;
pub mod concat_reset;
pub mod const_fold;
pub mod count_hoist;
pub mod cse;
pub mod dead_inst;
pub mod dead_store;
pub mod dominance;
pub mod driver;
pub mod fresh_mixed_transfer;
pub mod identity_arith;
pub mod inline;
pub mod numeric_closure_calls;
pub mod induction;
pub mod loop_optimize;
pub mod loop_cfg;
pub mod integer_range;
pub mod immutable_local_loads;
pub mod intervals;
pub mod licm;
pub mod local_scope;
pub mod liveness;
pub mod loops;
pub mod mem2reg;
pub mod numeric_domain;
pub mod peephole;
pub mod pure_mbstring_calls;
pub mod regalloc;
pub mod rematerialize;
pub mod rewrite;
pub mod tail_call;

#[cfg(test)]
pub mod tests;

pub use allocation::{Allocation, Location};
pub use cfg::has_back_edge;
pub use dominance::{compute_dominance, DominanceInfo};
pub use array_operator_operands::guard_array_operator_operands;
pub use driver::optimize_module;
pub use intervals::{build_intervals, LiveInterval};
pub use liveness::{compute_liveness, LivenessInfo};
pub use cfg::successors;
pub use bounded_mixed_counter::prove_integer_slots;
pub use by_ref_alias::address_escaping_slots;
pub use liveness::terminator_uses;
pub use loops::{compute_loops, LoopInfo, NaturalLoop};
pub use regalloc::allocate_registers;
pub use rematerialize::ScalarConstant;
