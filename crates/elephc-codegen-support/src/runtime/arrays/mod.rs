//! Purpose:
//! Collects array, hash, heap, GC, iterable, and Mixed runtime emitters.
//! The module owns re-export wiring for helpers that are emitted by the runtime orchestrator.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` during the array runtime section.
//!
//! Key details:
//! - Array, hash, heap, GC, and Mixed helpers must preserve runtime layout, refcounts, and COW rules before mutating shared storage.
//! - A hash entry that belongs to a PHP reference set carries runtime value tag 11 and a managed
//!   reference cell in `value_lo`; `hash_entry_reference` owns that representation.

#[cfg(test)]
pub mod incref_register_tests;
#[cfg(test)]
pub mod gc_incoming_cache_tests;
#[cfg(test)]
pub mod overwrite_order_tests;

pub mod array_chunk;
pub mod array_chunk_refcounted;
pub mod array_chunk_to_hash;
pub mod call_argument_unpack;
pub mod container_refusal_owner;
pub mod array_count_values;
pub mod array_column;
pub mod array_column_boxed;
pub mod array_column_mixed;
pub mod array_column_ref;
pub mod array_column_str;
pub mod array_combine;
pub mod array_combine_refcounted;
pub mod array_clone_shallow;
pub mod array_diff;
pub mod array_diff_refcounted;
pub mod array_diff_key;
pub mod array_edge_key;
pub mod array_edge_value;
pub mod array_ensure_unique;
pub mod array_take_boxed;
pub mod array_fill;
pub mod array_fill_assoc;
pub mod array_fill_keys;
pub mod array_fill_keys_refcounted;
pub mod array_fill_refcounted;
pub mod array_fill_str;
pub mod array_filter_int_direct;
pub mod array_predicate_boxed;
pub mod array_reduce_int_direct;
pub mod array_flip;
pub mod array_flip_boxed;
pub mod array_flip_string;
pub mod array_free_deep;
pub mod array_get_mixed_key;
pub mod array_grow;
pub mod array_hash_union;
pub mod array_internal_pointer;
pub mod array_intersect;
pub mod array_intersect_hash;
pub mod array_intersect_refcounted;
pub mod array_intersect_key;
pub mod array_is_list;
pub mod array_unbox_slots;
pub mod array_key_exists;
pub mod array_key_exists_mixed_key;
pub mod array_map;
pub mod array_map_boxed;
pub mod array_map_mixed;
pub mod array_map_str;
pub mod array_merge;
pub mod array_merge_boxed;
pub mod array_merge_into;
pub mod array_merge_into_refcounted;
pub mod array_merge_recursive;
pub mod array_merge_refcounted;
pub mod array_multisort;
pub mod array_new;
pub mod array_pad;
pub mod array_pad_refcounted;
pub mod array_product;
pub mod array_numeric_aggregate;
pub mod array_map_sum_probe;
pub mod array_sum_probe_small;
pub mod array_sum_int;
pub mod array_type_check;
pub mod keyed_kernels;
pub mod array_push_int;
pub mod array_push_refcounted;
pub mod array_push_str;
pub mod array_set_callable;
pub mod array_set_int;
pub mod array_set_mixed;
pub mod array_set_mixed_key;
pub mod array_set_refcounted;
pub mod array_set_str;
pub mod mt_uniform;
pub mod random_u32;
pub mod random_uniform;
pub mod random_uniform64;
pub mod array_reduce;
pub mod array_reduce_boxed;
pub mod array_reduce_str;
pub mod array_replace;
pub mod array_replace_recursive;
pub mod array_reverse;
pub mod array_reverse_boxed;
pub mod array_reverse_refcounted;
pub mod array_search;
pub mod array_shift;
pub mod array_slice;
pub mod array_slice_refcounted;
pub mod array_slice_to_hash;
pub mod array_splice;
pub mod array_splice_insert;
pub mod array_splice_refcounted;
pub mod array_slice_str;
pub mod array_splice_str;
pub mod array_strict_eq;
pub mod array_sum;
pub mod array_sum_mixed;
pub mod array_to_hash;
pub mod array_to_hash_reverse;
pub mod array_to_hash_unique;
pub mod hash_to_hash_unique;
pub mod array_to_mixed;
pub mod array_to_pointer_words;
pub mod array_change_key_case;
pub mod array_udiff_uintersect;
pub mod array_union;
pub mod array_unshift;
pub mod array_walk;
pub mod array_walk_boxed;
pub mod array_walk_recursive;
pub mod asort;
pub mod assoc_diff_intersect;
pub mod decref_any;
pub mod decref_array;
pub mod decref_hash;
pub mod decref_mixed;
pub mod decref_object;
pub mod deferred_free;
pub mod eval_array_references;
pub mod gc_candidates;
pub mod gc_collect_cycles;
pub mod gc_host_roots;
pub mod gc_collect_cycles_x86_64;
pub mod gc_control;
pub mod gc_collect_budget;
pub mod memory;
pub mod bridge_memory;
pub mod gc_destructors;
pub mod gc_weak_observers;
pub mod gc_exceptions;
pub mod gc_eval_object_children;
pub mod gc_callable_children;
pub mod gc_object_children;
pub mod gc_frame_children;
pub mod gc_frame_slots;
pub use gc_frame_slots::emit_native_frame_owners;
pub mod gc_mark_reachable;
pub mod gc_mark_stack;
pub mod gc_note_child_ref;
pub mod hash_count;
pub mod hash_append;
pub mod hash_append_error;
pub mod hash_next_index;
pub mod hash_clone_shallow;
pub mod hash_chunk;
pub mod hash_fnv1a;
pub mod hash_free_deep;
pub mod hash_get;
pub mod hash_grow;
pub mod hash_layout;
pub mod hash_pin;
pub mod hash_write_guard;
pub mod hash_array_union;
pub mod hash_key_eq;
pub mod hash_key_hash;
pub mod hash_normalize_key;
pub mod hash_may_have_cyclic_values;
pub mod hash_ensure_unique;
pub mod hash_set_reference_layout;
pub mod hash_entry_reference;
pub mod hash_flip;
pub mod hash_slice;
pub mod hash_insert_owned;
pub mod hash_reindex_dense;
pub mod hash_map;
pub mod hash_iter;
pub mod hash_new;
pub mod hash_set;
pub mod hash_key_compare;
pub mod key_compare_flags;
pub mod hash_sort;
pub mod hash_spread;
pub mod hash_sum_mixed;
pub mod hash_to_mixed;
pub mod hash_union;
pub mod hash_unset;
pub mod heap_alloc;
pub mod heap_live_bases;
pub mod heap_grow_tail;
pub mod heap_consolidate;
pub mod heap_debug_check_live;
pub mod heap_debug_fail;
pub mod heap_debug_report;
pub mod heap_debug_validate_free_list;
pub mod heap_kind;
pub mod heap_free;
pub mod in_array_mixed_int;
pub mod min_max_container;
pub mod natsort;

pub mod deep_cleanup;
pub mod object_free_deep;
pub mod native_reference_source_retirement;
pub mod range;
pub mod incref;
pub mod foreach_non_iterable_warning;
pub mod float_key_to_int;
pub mod nan_bool_coercion_warning;
pub mod iterable_unsupported_kind;
pub mod iterable_write_stdout;
pub mod mixed_abs;
pub mod mixed_bit_not;
pub mod mixed_cast_array;
pub mod mixed_clone;
pub mod mixed_min_max;
pub mod mixed_reuse_int_cell;
pub mod mixed_reference;
pub mod mixed_cast_bool;
pub mod mixed_cast_float;
pub mod mixed_cast_int;
pub mod mixed_intval_base;
pub mod mixed_cast_string;
pub mod mixed_from_value;
pub mod mixed_instanceof;
pub mod mixed_free_deep;
pub mod mixed_count;
pub mod mixed_is_empty;
pub mod mixed_numeric_binops;
pub mod mixed_operator_binops;
pub mod int_checked_binops;
pub mod int_pow_checked;
pub mod mixed_numeric_pow;
pub mod mixed_strict_eq;
pub mod in_array_boxed;
pub mod mixed_unbox;
pub mod mixed_write_stdout;
pub mod refcount;
pub mod shuffle;
pub mod slice_bounds;
pub mod sort_int;
pub mod sort_str;
pub mod undefined_array_key_warning;
pub mod float_compare_slots;
pub mod float_sort;
pub mod merge_sort;
pub mod php_compare_slots;
pub mod usort;
pub mod usort_str;
pub mod value_error;

pub use array_chunk::emit_array_chunk;
/// Emit array chunk helper (split array into chunks).
pub use array_chunk_refcounted::emit_array_chunk_refcounted;
/// Emit refcounted array chunk helper.
pub use array_chunk_to_hash::emit_array_chunk_to_hash;
pub use call_argument_unpack::emit_call_argument_unpack;
/// Emit key-preserving array chunk helper (array_chunk preserve_keys).
pub use array_column::emit_array_column;
pub use array_column_boxed::emit_array_column_boxed;
pub use array_count_values::{emit_array_count_values, ARRAY_COUNT_VALUES_SKIPPED_MESSAGES};
/// Emit array column extraction helper.
pub use array_column_mixed::emit_array_column_mixed;
/// Emit Mixed-type array column helper.
pub use array_column_ref::emit_array_column_ref;
/// Emit refcounted array column helper.
pub use array_column_str::emit_array_column_str;
/// Emit string-only array column helper.
pub use array_combine::emit_array_combine;
/// Emit array combine (keys + values) helper.
pub use array_combine_refcounted::emit_array_combine_refcounted;
/// Emit refcounted array combine helper.
pub use array_clone_shallow::emit_array_clone_shallow;
/// Emit shallow array clone helper.
pub use array_diff::emit_array_diff;
/// Emit array difference helper.
pub use array_diff_refcounted::emit_array_diff_refcounted;
/// Emit refcounted array difference helper.
pub use array_diff_key::emit_array_diff_key;
/// Emit array difference by key helper.
pub use array_edge_key::emit_array_edge_key;
/// Emit array first/last key helper (array_key_first / array_key_last).
pub use array_edge_value::emit_array_edge_value;
/// Emit array first/last value helper (array_first / array_last).
pub use array_internal_pointer::emit_array_ptr_key;
/// Emit the internal-array-pointer key boxing helper (key()).
pub use array_internal_pointer::emit_array_ptr_seek;
/// Emit the internal-array-pointer seek helper (reset/end/next/prev).
pub use array_internal_pointer::emit_array_ptr_value;
/// Emit the internal-array-pointer value boxing helper (current() and friends).
pub use array_ensure_unique::emit_array_ensure_unique;
/// Emit array uniqueness enforcement helper.
pub use array_fill::emit_array_fill;
pub use array_fill_assoc::emit_array_fill_assoc;
/// Emit array fill helper.
pub use array_fill_keys::emit_array_fill_keys;
/// Emit array fill with keys helper.
pub use array_fill_keys_refcounted::emit_array_fill_keys_refcounted;
/// Emit refcounted array fill with keys helper.
pub use array_fill_refcounted::emit_array_fill_refcounted;
/// Emit refcounted array fill helper.
pub use array_fill_str::emit_array_fill_str;
/// Emit storage-neutral array search and filter predicates.
pub use array_filter_int_direct::emit_array_filter_int_direct;
pub use array_predicate_boxed::emit_array_predicate_boxed;
pub use array_reduce_int_direct::emit_array_reduce_int_direct;
/// Emit array find/any/all predicate helper.
pub use array_flip::emit_array_flip;
pub use array_flip_boxed::emit_array_flip_boxed;
/// Emit array flip helper.
pub use array_flip_string::emit_array_flip_string;
/// Emit string-only array flip helper.
pub use hash_flip::{emit_hash_flip, ARRAY_FLIP_SKIPPED_MESSAGES};
pub use hash_slice::emit_hash_slice;
/// Emit associative (hash) array flip helper and its skipped-entry warning table.
pub use hash_map::{emit_hash_map, HashMapResultKind};
/// Emit associative (hash) array map helper and its callback result-kind selector.
pub use array_free_deep::emit_array_free_deep;
/// Emit deep array free helper.
pub use array_grow::emit_array_grow;
/// Emit array grow helper.
pub use heap_grow_tail::emit_heap_grow_tail;
/// Emit heap tail-growth helper.
pub use array_hash_union::emit_array_hash_union;
/// Emit array hash union helper.
pub use array_intersect::emit_array_intersect;
pub use array_intersect_hash::emit_array_intersect_hash;
pub use array_intersect_refcounted::emit_array_intersect_refcounted;
/// Emit array intersection by key helper.
pub use array_intersect_key::emit_array_intersect_key;
/// Emit array list-shape predicate helper (array_is_list).
pub use array_is_list::emit_array_is_list;
/// Emit the boxed-slot to raw-slot indexed array conversion helper.
pub use array_unbox_slots::emit_array_unbox_slots;
/// Emit array key existence check helper.
pub use array_key_exists::emit_array_key_exists;
/// Emit the storage-kind-dispatching presence-only array key existence helper.
pub use array_key_exists_mixed_key::emit_array_key_exists_mixed_key;
/// Emit array map helper.
pub use array_map::emit_array_map;
pub use array_map_boxed::emit_array_map_boxed;
/// Emit mixed-result array map helper.
pub use array_map_mixed::emit_array_map_mixed;
/// Emit string-returning array map helpers.
pub use array_map_str::{emit_array_map_str, emit_array_map_str_owned};
/// Emit array merge helper.
pub use array_merge::emit_array_merge;
/// Emits key-preserving merges of borrowed packed or associative PHP arrays.
pub use array_merge_boxed::emit_array_merge_boxed;
pub use array_take_boxed::emit_array_take_boxed;
/// Emit array merge-into helper.
pub use array_merge_into::emit_array_merge_into;
pub use array_merge_into_refcounted::emit_array_merge_into_refcounted;
/// Emit refcounted merge-into helper.
pub use array_merge_refcounted::emit_array_merge_refcounted;
/// Emit refcounted array merge helper.
pub use array_merge_recursive::{emit_amr_box_value, emit_array_merge_recursive};
/// Emit recursive array merge helpers (array_merge_recursive + scalar-to-list box helper).
pub use array_multisort::emit_array_multisort;
/// Emit array multisort helper (tandem in-place sort of two parallel arrays).
pub use array_new::emit_array_new;
/// Emit new empty array helper.
pub use array_pad::emit_array_pad;
/// Emit array padding helper.
pub use array_pad_refcounted::emit_array_pad_refcounted;
/// Emit refcounted array pad helper.
pub use array_product::emit_array_product;
pub use array_map_sum_probe::emit_array_map_sum_probe_int;
pub use array_sum_probe_small::emit_array_sum_probe_small;
pub use array_sum_int::emit_array_sum_int;
pub use array_type_check::emit_array_type_check;
pub use keyed_kernels::emit_keyed_kernels;
pub use array_numeric_aggregate::{emit_array_numeric_aggregate, ARRAY_AGGREGATE_MESSAGES};
/// Emit array product helper.
pub use array_push_int::emit_array_push_int;
/// Emit integer-optimized array push helper.
pub use array_push_refcounted::emit_array_push_refcounted;
/// Emit refcounted array push helper.
pub use array_push_str::emit_array_push_str;
/// Emit string-optimized array push helper.
pub use array_set_callable::emit_array_set_callable;
pub use array_set_int::emit_array_set_int;
/// Emit scalar indexed-array set helper.
pub use array_set_mixed::emit_array_set_mixed;
/// Emit boxed-Mixed-key indexed/hash array set helper.
pub use array_set_mixed_key::emit_array_set_mixed_key;
pub use array_get_mixed_key::emit_array_get_mixed_key;
/// Emit refcounted indexed-array set helper.
pub use array_set_refcounted::emit_array_set_refcounted;
/// Emit string indexed-array set helper.
pub use array_set_str::emit_array_set_str;
/// Emit random u32 draw helper.
pub use random_u32::emit_random_u32;
/// Emit 32-bit random unsigned integer helper.
pub use random_uniform::emit_random_uniform;
pub use mt_uniform::emit_mt_uniform;
pub use random_uniform64::{emit_random_u64, emit_random_uniform64};
/// Emit uniform random integer helper.
pub use array_reduce::emit_array_reduce;
pub use array_reduce_boxed::emit_array_reduce_boxed;
/// Emit string-array reduce helper.
pub use array_reduce_str::emit_array_reduce_str;
/// Emit array reduce helper.
pub use array_replace::emit_array_replace;
/// Emit array replace helper (right-wins hash merge).
pub use array_replace_recursive::emit_array_replace_recursive;
/// Emit recursive array replace helper.
pub use array_reverse::emit_array_reverse;
/// Emit reversal for a borrowed boxed PHP array with runtime key preservation.
pub use array_reverse_boxed::emit_array_reverse_boxed;
/// Emit array reverse helper.
pub use array_reverse_refcounted::emit_array_reverse_refcounted;
/// Emit refcounted array reverse helper.
pub use array_search::emit_array_search;
/// Emit array search helper.
pub use array_shift::emit_array_shift;
/// Emit array shift (remove first) helper.
pub use array_slice::emit_array_slice;
/// Emit array slice extraction helper.
pub use array_slice_refcounted::emit_array_slice_refcounted;
/// Emit refcounted array slice helper.
pub use array_slice_to_hash::emit_array_slice_to_hash;
/// Emit key-preserving array slice helper (array_slice preserve_keys).
pub use array_splice::emit_array_splice;
pub use array_splice_insert::{
    emit_array_splice_insert, emit_array_splice_insert_boxed,
    emit_array_splice_insert_refcounted, emit_array_splice_insert_unboxed,
};
/// Emit array splice helper.
pub use array_splice_refcounted::emit_array_splice_refcounted;
pub use array_slice_str::emit_array_slice_str;
pub use array_splice_str::{emit_array_splice_insert_str, emit_array_splice_str};
/// Emit deep array strict-equality (`===`) helper.
pub use array_strict_eq::emit_array_strict_eq;
/// Emit refcounted array splice helper.
pub use array_sum::emit_array_sum;
/// Emit array sum helper.
pub use array_sum_mixed::emit_array_sum_mixed;
/// Emit boxed-Mixed array sum helper.
pub use array_to_hash::emit_array_to_hash;
/// Emit indexed-array-to-hash converter helper (shared by hash-based set ops).
pub use array_to_hash_reverse::emit_array_to_hash_reverse;
/// Emit key-preserving reversed indexed-array-to-hash converter helper (array_reverse preserve_keys).
pub use array_to_hash_unique::emit_array_to_hash_unique;
pub use hash_to_hash_unique::emit_hash_to_hash_unique;
/// Emit key-preserving deduplicating indexed-array-to-hash converter helper (array_unique).
pub use array_to_mixed::emit_array_to_mixed;
pub use array_to_pointer_words::emit_array_to_pointer_words;
/// Emit array-to-Mixed conversion helper.
/// Emit the `array_change_key_case()` key folding helper.
pub use array_change_key_case::emit_array_change_key_case;
pub use array_udiff_uintersect::emit_array_udiff_uintersect;
/// Mode bits of the comparator set helper, combined by the lowering of each set operation.
pub use array_udiff_uintersect::{
    SET_INTERSECT, SET_KEYS_BY_CALLBACK, SET_KEYS_IDENTICAL, SET_VALUES_AS_STRINGS,
    SET_VALUES_IGNORED,
};
/// Emit array udiff/uintersect comparator helper.
pub use array_union::emit_array_union;
/// Emit array union helper.
/// Emit array unique helper.
/// Emit refcounted array unique helper.
pub use array_unshift::emit_array_unshift;
/// Emit array unshift (prepend) helper.
pub use array_walk::emit_array_walk;
/// Emit boxed array walk and recursive walk helper.
pub use array_walk_boxed::emit_array_walk_boxed;
/// Emit recursive array walk helper.
pub use array_walk_recursive::emit_array_walk_recursive;
/// Emit recursive array walk helper.
pub use asort::emit_asort;
/// Emit associative sort helper.
pub use assoc_diff_intersect::emit_assoc_diff_intersect;
/// Emit associative diff/intersect helper (array_diff_assoc / array_intersect_assoc).
pub use decref_any::emit_decref_any;
/// Emit generic reference decrement helper.
pub use decref_mixed::emit_decref_mixed;
/// Emit Mixed reference decrement helper.
pub use deferred_free::emit_deferred_free;
/// Emit the stack-bounded deferred release helpers.
pub use hash_count::emit_hash_count;
/// Emit hash count helper.
pub use hash_append::emit_hash_append;
/// Emit hash append helper.
pub use hash_clone_shallow::emit_hash_clone_shallow;
/// Emit shallow hash clone helper.
pub use hash_chunk::emit_hash_chunk;
/// Emit the associative array_chunk() helper.
pub use gc_collect_cycles::emit_gc_collect_cycles;
/// Emit garbage collection cycle collector.
pub use gc_control::emit_gc_control;
pub use memory::emit_memory;
/// Emits the C-ABI routines that charge bridge allocations against `memory_limit`.
pub use bridge_memory::emit_bridge_memory;
/// Emits pinned destructor snapshots for both cycle collectors.
pub use gc_destructors::emit_gc_destructors;
/// Emits eval-owned object GC edges and final-release dispatch.
pub use gc_eval_object_children::emit_gc_eval_object_children;
pub use gc_callable_children::emit_gc_callable_children;
pub use gc_object_children::emit_gc_object_children;
/// Emit garbage collection control and status helpers.
pub use gc_mark_reachable::emit_gc_mark_reachable;
pub use gc_mark_stack::emit_gc_mark_stack;
/// Emit GC mark reachable helper.
pub use gc_note_child_ref::emit_gc_note_child_ref;
/// Emit GC note child reference helper.
pub use hash_fnv1a::emit_hash_fnv1a;
/// Emit FNV-1a hash helper.
pub use hash_free_deep::emit_hash_free_deep;
/// Emit deep hash free helper.
pub use hash_get::emit_hash_get;
/// Emit hash get helper.
pub use hash_grow::emit_hash_grow;
pub use hash_pin::emit_hash_pin;
pub use hash_write_guard::emit_hash_write_guards;
/// Emit hash grow helper.
pub use hash_array_union::emit_hash_array_union;
/// Emit hash array union helper.
pub use hash_key_eq::emit_hash_key_eq;
/// Emit hash key equality check.
pub use hash_key_hash::emit_hash_key_hash;
/// Emit hash key hash computation.
pub use hash_normalize_key::emit_hash_normalize_key;
/// Emit hash key normalization helper.
pub use hash_may_have_cyclic_values::emit_hash_may_have_cyclic_values;
/// Emit cyclic value detection helper.
pub use hash_ensure_unique::emit_hash_ensure_unique;
/// Emit hash uniqueness enforcement helper.
pub use hash_insert_owned::emit_hash_insert_owned;
/// Emit owned hash insert helper.
pub use hash_iter::emit_hash_iter;
/// Emit hash iterator helper.
pub use hash_new::emit_hash_new;
/// Emit new hash helper.
pub use hash_set::emit_hash_set;
/// Emit hash set helper.
pub use hash_sort::emit_hash_sort;
pub use hash_reindex_dense::emit_hash_reindex_dense;
/// Emit the hash key/value insertion-order sort helpers.
pub use hash_spread::emit_hash_spread;
/// Emit hash spread (array-literal flatten) helper.
pub use hash_sum_mixed::emit_hash_sum_mixed;
/// Emit boxed-Mixed associative-array sum helper.
pub use hash_to_mixed::emit_hash_to_mixed;
/// Emit hash-to-Mixed conversion helper.
pub use hash_union::emit_hash_union;
/// Emit hash union helper.
pub use hash_unset::emit_hash_unset;
/// Emit hash unset (single-key removal) helper.
pub use heap_alloc::emit_heap_alloc;
/// Emit the bin-merging consolidation pass and the bin reset helper.
pub use heap_consolidate::emit_heap_consolidate;
/// Bytes of the exact size-class bin table the runtime data reserves.
pub use heap_consolidate::{heap_bin_mark_bytes, HEAP_BIN_TABLE_BYTES};
/// Emit heap allocation helper.
pub use heap_debug_check_live::emit_heap_debug_check_live;
/// Emit heap debug live check helper.
pub use heap_debug_fail::emit_heap_debug_fail;
/// Emit heap debug failure helper.
pub use heap_debug_report::emit_heap_debug_report;
/// Emit heap debug report helper.
pub use heap_debug_validate_free_list::emit_heap_debug_validate_free_list;
/// Emit heap free list validation helper.
pub use heap_kind::emit_heap_kind;
/// Emit heap kind check helper.
pub use heap_free::emit_heap_free;
/// Emit heap free helper.
pub use in_array_mixed_int::emit_in_array_mixed_int;
/// Emit integer membership over boxed-Mixed indexed arrays.
pub use foreach_non_iterable_warning::{
    emit_foreach_non_iterable_warning, FOREACH_NON_ITERABLE_MESSAGES,
};
/// Emit the PHP `foreach()` non-iterable-argument warning helper.
pub use nan_bool_coercion_warning::{
    emit_nan_bool_coercion_probe, emit_nan_bool_coercion_probe_leaf,
    emit_nan_bool_coercion_warning, emit_nan_string_coercion_probe,
    nan_bool_coercion_warning_enabled,
    NAN_BOOL_COERCION_MESSAGES,
};
/// Emit the PHP 8.5 NAN-to-bool coercion warning helper and its inline call-site probe.
pub use iterable_unsupported_kind::emit_iterable_unsupported_kind;
/// Emit unsupported iterable kind error helper.
pub use iterable_write_stdout::emit_iterable_write_stdout;
/// Emit iterable write to stdout helper.
pub use natsort::emit_natsort;
/// Emit natural sort helper.
pub use min_max_container::{emit_min_max_hash, emit_min_max_mixed, emit_min_max_str};
/// Emit the single-array `min()` / `max()` reductions for Mixed, string, and hash containers.
pub use mixed_abs::emit_mixed_abs;
pub use mixed_bit_not::{emit_mixed_bit_not, BIT_NOT_PREFIX, BIT_NOT_TYPE_ROWS};
/// Emit boxed-Mixed-to-array cast helper.
pub use mixed_cast_array::emit_mixed_cast_array;
/// Emit a resource-aware owned Mixed value read.
pub use mixed_clone::emit_mixed_clone;
/// Emit the two-operand `min()` / `max()` selection over Mixed-shaped cells.
pub use mixed_min_max::emit_mixed_min_max;
/// Emit the in-place integer boxing helper for a uniquely owned Mixed local cell.
pub use mixed_reuse_int_cell::emit_mixed_reuse_int_cell;
pub use mixed_reference::emit_mixed_reference;
/// Emit Mixed from value conversion helper.
pub use mixed_from_value::{emit_mixed_from_owned_string, emit_mixed_from_value};
/// Emit Mixed instanceof check helper.
pub use mixed_instanceof::emit_mixed_instanceof;
pub use mixed_cast_bool::emit_mixed_cast_bool;
/// Emit Mixed-to-boolean cast helper.
pub use mixed_cast_float::emit_mixed_cast_float;
/// Emit Mixed-to-float cast helper.
pub use mixed_cast_int::emit_mixed_cast_int;
pub use mixed_intval_base::emit_mixed_intval_base;
/// Emit Mixed-to-integer cast helper.
pub use mixed_cast_string::emit_mixed_cast_string;
/// Emit Mixed-to-string cast helper.
pub use mixed_count::emit_mixed_count;
/// Emit Mixed count helper.
pub use mixed_free_deep::emit_mixed_free_deep;
/// Emit deep Mixed free helper.
pub use mixed_is_empty::emit_mixed_is_empty;
/// Emit Mixed emptiness check helper.
pub use mixed_numeric_binops::emit_mixed_numeric_binops;
pub use mixed_operator_binops::emit_mixed_operator_binops;
/// Emit Mixed numeric binary operations helper.
pub use int_checked_binops::emit_int_checked_binops;
pub use int_pow_checked::emit_int_pow_checked;
pub use mixed_numeric_pow::emit_mixed_numeric_pow;
/// Emit checked integer add/sub/mul helpers with overflow-to-float promotion.
pub use mixed_strict_eq::emit_mixed_strict_eq;
pub use in_array_boxed::{emit_array_search_boxed, emit_in_array_boxed};
/// Emit Mixed strict equality check helper.
pub use mixed_unbox::emit_mixed_unbox;
/// Emit Mixed unbox helper.
pub use mixed_write_stdout::emit_mixed_write_stdout;
/// Emit Mixed write to stdout helper.
pub use object_free_deep::emit_object_free_deep;
/// Emit deep object free helper.
pub use range::emit_range;
/// Emit range helper.
pub use refcount::emit_refcount;
/// Emit reference count helper.
pub use shuffle::{emit_hash_shuffle_links, emit_shuffle};
/// Emit array shuffle helper.
pub use sort_int::emit_sort_int;
/// Emit string sort helper.
pub use sort_str::emit_sort_str;
/// Emit undefined integer array key warning helper.
pub use undefined_array_key_warning::emit_undefined_array_key_warning;
pub use float_key_to_int::emit_float_key_to_int;
/// Emit the raw-float comparators used by the stable float sorter.
pub use float_compare_slots::emit_float_compare_slots;
/// Emit PHP-compatible sorting for raw float arrays.
pub use float_sort::emit_float_sort;
/// Emit the shared stable merge sort behind `sort()`, `rsort()` and `usort()`.
pub use merge_sort::emit_merge_sort;
/// Emit user-defined sort helper.
pub use php_compare_slots::{emit_hash_sort_require_scalars, emit_php_compare_slots};
pub use usort::emit_usort;
/// Emit user-defined string-array sort helper.
pub use usort_str::emit_usort_str;

pub use gc_frame_children::emit_gc_frame_children;
pub use gc_frame_slots::emit_gc_frame_slots;
