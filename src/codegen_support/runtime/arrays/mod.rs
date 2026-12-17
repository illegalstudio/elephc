//! Purpose:
//! Collects array, hash, heap, GC, iterable, and Mixed runtime emitters.
//! The module owns re-export wiring for helpers that are emitted by the runtime orchestrator.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` during the array runtime section.
//!
//! Key details:
//! - Array, hash, heap, GC, and Mixed helpers must preserve runtime layout, refcounts, and COW rules before mutating shared storage.
//! - A hash entry that belongs to a PHP reference set carries runtime value tag 11 and a managed
//!   reference cell in `value_lo`; `hash_entry_reference` owns that representation.

#[cfg(test)]
mod incref_register_tests;
#[cfg(test)]
mod gc_incoming_cache_tests;
#[cfg(test)]
mod overwrite_order_tests;

mod array_chunk;
mod array_chunk_refcounted;
mod array_chunk_to_hash;
mod call_argument_unpack;
mod container_refusal_owner;
mod array_count_values;
mod array_column;
mod array_column_boxed;
mod array_column_mixed;
mod array_column_ref;
mod array_column_str;
mod array_combine;
mod array_combine_refcounted;
mod array_clone_shallow;
mod array_diff;
mod array_diff_refcounted;
mod array_diff_key;
mod array_edge_key;
mod array_edge_value;
mod array_ensure_unique;
mod array_take_boxed;
mod array_fill;
mod array_fill_assoc;
mod array_fill_keys;
mod array_fill_keys_refcounted;
mod array_fill_refcounted;
mod array_fill_run;
mod array_fill_str;
mod array_filter_int_direct;
mod array_predicate_boxed;
mod array_filter_mixed;
mod array_reduce_int_direct;
mod array_flip;
mod array_flip_boxed;
mod array_flip_string;
mod array_free_deep;
mod array_from_mixed;
mod array_get_mixed_key;
mod array_grow;
mod array_hash_union;
mod array_internal_pointer;
mod array_intersect;
mod array_intersect_hash;
mod array_intersect_refcounted;
mod array_intersect_key;
mod array_has_refs;
mod packed_boxes;
mod array_is_list;
mod array_unbox_slots;
mod array_key_exists;
mod array_key_exists_mixed_key;
mod array_map;
mod array_map_boxed;
mod array_map_mixed;
mod array_map_str;
mod array_merge;
mod array_merge_str;
mod array_merge_boxed;
mod array_merge_into;
mod array_merge_into_refcounted;
mod array_merge_recursive;
mod array_merge_refcounted;
mod array_multisort;
mod array_new;
mod array_pad;
mod array_pad_refcounted;
mod array_product;
mod array_numeric_aggregate;
mod array_map_sum_probe;
mod array_sum_probe_small;
mod array_sum_int;
mod array_type_check;
mod keyed_kernels;
mod array_push_int;
mod array_push_refcounted;
mod array_push_str;
mod array_set_callable;
mod array_set_int;
mod array_set_mixed;
mod ref_marker_store;
mod elem_ref_cell;
mod array_set_mixed_key;
mod array_set_refcounted;
mod array_set_str;
mod mt_uniform;
mod random_u32;
mod random_uniform;
mod random_uniform64;
mod array_reduce;
mod array_reduce_boxed;
mod array_reduce_str;
mod array_replace;
mod array_replace_recursive;
mod array_reverse;
mod array_reverse_boxed;
mod array_reverse_refcounted;
mod array_search;
mod array_shift;
mod array_slice;
mod array_slice_refcounted;
mod array_slice_str;
mod array_slice_to_hash;
mod array_splice;
mod array_splice_insert;
mod array_splice_refcounted;
mod array_splice_str;
mod array_strict_eq;
mod array_sum;
mod array_sum_mixed;
mod array_to_hash;
mod array_to_hash_reverse;
mod array_to_hash_unique;
mod hash_reindex;
mod hash_to_hash_reverse;
mod hash_to_hash_unique;
mod array_to_mixed;
mod array_to_pointer_words;
mod array_change_key_case;
mod array_udiff_uintersect;
mod array_to_hash_if_indexed;
mod array_union;
mod array_union_gradual;
mod array_unshift;
mod array_walk;
mod array_walk_boxed;
mod array_walk_recursive;
mod asort;
mod assoc_diff_intersect;
mod decref_any;
mod decref_array;
mod decref_hash;
mod decref_mixed;
mod decref_object;
pub(super) mod deferred_free;
mod mixed_pop_shift;
mod mixed_from_array_kind;
mod mixed_to_owned_hash;
mod eval_array_references;
pub(crate) mod gc_candidates;
mod gc_collect_cycles;
mod gc_host_roots;
mod gc_safepoint;
mod gc_collect_cycles_x86_64;
mod gc_control;
mod gc_collect_budget;
mod memory;
mod bridge_memory;
mod gc_destructors;
mod gc_weak_observers;
mod gc_exceptions;
mod gc_eval_object_children;
mod gc_callable_children;
mod gc_object_children;
mod gc_frame_children;
mod gc_frame_slots;
pub(crate) use gc_frame_slots::emit_native_frame_owners;
mod gc_mark_reachable;
mod gc_mark_stack;
mod gc_note_child_ref;
mod global_ref_cell;
mod hash_count;
mod hash_append;
mod hash_append_error;
mod hash_next_index;
mod hash_clone_shallow;
mod hash_debug_chain;
mod hash_bytes;
mod hash_chunk;
mod hash_free_deep;
mod hash_get;
mod hash_grow;
mod hash_ref_element;
mod hash_bind_ref_element;
pub(crate) mod hash_layout;
mod hash_pin;
mod hash_write_guard;
mod hash_array_union;
mod hash_key_eq;
mod hash_key_hash;
mod hash_normalize_key;
mod hash_may_have_cyclic_values;
mod hash_ensure_unique;
mod hash_set_reference_layout;
mod hash_entry_reference;
mod hash_flip;
mod hash_slice;
mod hash_insert_owned;
mod hash_reindex_dense;
mod hash_map;
mod hash_iter;
mod hash_new;
mod hash_set;
mod hash_key_compare;
mod key_compare_flags;
mod hash_sort;
mod hash_spread;
mod hash_sum_mixed;
mod hash_to_mixed;
mod array_unbox_values;
mod hash_union;
mod hash_unshift_mixed;
mod hash_unset;
mod heap_alloc;
pub(crate) mod heap_live_bases;
mod heap_grow_tail;
mod heap_consolidate;
mod heap_debug_check_live;
mod heap_debug_fail;
mod heap_debug_report;
mod heap_debug_validate_free_list;
mod heap_kind;
mod heap_free;
mod in_array_mixed_container;
mod in_array_mixed_int;
mod min_max_container;
mod natsort;

pub(super) mod deep_cleanup;
mod object_free_deep;
mod native_reference_source_retirement;
mod range;
mod incref;
mod foreach_non_iterable_warning;
mod float_key_to_int;
mod nan_bool_coercion_warning;
mod iterable_unsupported_kind;
mod iterable_write_stdout;
mod mixed_abs;
mod mixed_bit_not;
mod mixed_cast_array;
mod mixed_clone;
mod mixed_min_max;
mod mixed_reuse_int_cell;
mod mixed_reference;
mod mixed_cast_bool;
mod mixed_cast_float;
mod mixed_cast_int;
mod mixed_intval_base;
mod mixed_cast_string;
mod mixed_from_value;
mod mixed_instanceof;
mod mixed_free_deep;
mod mixed_count;
mod mixed_is_empty;
mod mixed_numeric_binops;
mod mixed_bitwise;
mod int_checked_binops;
mod int_div_checked;
mod mixed_numeric_div;
mod int_pow_checked;
mod mixed_numeric_pow;
mod arith_operand_error;
mod mixed_strict_eq;
mod in_array_boxed;
mod mixed_unbox;
mod mixed_write_stdout;
mod refcount;
mod ref_cell;
mod shuffle;
mod slice_bounds;
mod sort_int;
mod sort_str;
mod undefined_array_key_warning;
mod float_compare_slots;
mod float_sort;
mod merge_sort;
mod php_compare_slots;
mod usort;
mod usort_str;
pub(super) mod value_error;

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
pub use array_fill_run::emit_array_fill_run;
/// Emit refcounted array fill helper.
pub use array_fill_str::emit_array_fill_str;
/// Emit storage-neutral array search and filter predicates.
pub use array_filter_int_direct::emit_array_filter_int_direct;
pub use array_predicate_boxed::emit_array_predicate_boxed;
/// Emit runtime-dispatched array filter support for boxed gradual arrays (`preg_grep()`).
pub use array_filter_mixed::emit_array_filter_mixed;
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
/// Emits the `(array)` cast dispatcher for a boxed runtime value.
pub use array_from_mixed::emit_array_from_mixed;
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
pub use array_has_refs::emit_array_has_refs;
/// Emit the packed-list guard and the native boxed merge built on it.
pub use packed_boxes::{emit_array_merge_packed, emit_array_pad_packed, emit_packed_box_layout};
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
/// Emit the string-slot array merge helper.
pub use array_merge_str::emit_array_merge_str;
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
pub use ref_marker_store::emit_ref_marker_store;
pub use elem_ref_cell::emit_elem_ref_cell;
#[cfg(test)]
pub use elem_ref_cell::emit_ref_copy_slot;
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
pub use array_slice_str::emit_array_slice_str;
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
pub use array_splice_str::{emit_array_splice_insert_str, emit_array_splice_str};
/// Emit deep array strict-equality (`===`) helper.
pub use array_strict_eq::emit_array_strict_eq;
/// Emit refcounted array splice helper.
pub use array_sum::emit_array_sum;
/// Emit array sum helper.
pub use array_sum_mixed::emit_array_sum_mixed;
/// Emit boxed-Mixed array sum helper.
pub use array_to_hash::{emit_array_to_hash, emit_array_to_hash_steal};
/// Emit indexed-array-to-hash converter helper (shared by hash-based set ops).
pub use array_to_hash_reverse::emit_array_to_hash_reverse;
/// Emit key-preserving reversed indexed-array-to-hash converter helper (array_reverse preserve_keys).
pub use array_to_hash_unique::emit_array_to_hash_unique;
pub use hash_reindex::emit_hash_reindex;
pub use hash_to_hash_reverse::emit_hash_to_hash_reverse;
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
pub use array_to_hash_if_indexed::emit_array_to_hash_if_indexed;
pub use array_union::emit_array_union;
pub use array_union_gradual::emit_array_union_gradual;
/// Emit array union helper.
/// Emit array unique helper.
/// Emit refcounted array unique helper.
pub use array_unshift::emit_array_unshift;
/// Emit array unshift (prepend) helper.
pub use array_walk::{emit_array_walk, emit_array_walk_ref};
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
pub use mixed_pop_shift::{
    emit_hash_pop, emit_hash_shift, emit_indexed_pop, emit_indexed_shift, emit_mixed_box_raw,
};
/// Emit in-place pop/shift helpers for boxed gradual array containers.
pub use mixed_from_array_kind::emit_mixed_from_array_kind;
/// Emit runtime-kind-aware boxing for an erased array/hash pointer.
pub use mixed_to_owned_hash::emit_mixed_to_owned_hash;
/// Emit gradual boxed-array to independently owned hash conversion.
pub use hash_count::emit_hash_count;
/// Emit hash count helper.
pub use hash_append::emit_hash_append;
/// Emit hash append helper.
pub use hash_clone_shallow::emit_hash_clone_shallow;
pub use hash_debug_chain::emit_hash_debug_validate_chain;
/// Emit shallow hash clone helper.
pub use hash_chunk::emit_hash_chunk;
/// Emit the associative array_chunk() helper.
pub use gc_collect_cycles::emit_gc_collect_cycles;
pub use gc_safepoint::emit_gc_safepoint;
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
pub use global_ref_cell::emit_global_ref_cell;
/// Emit request-global reference-cell ownership helpers.
pub use ref_cell::{
    emit_deref_if_reference, emit_ref_cell_alloc, emit_ref_cell_decref,
    emit_ref_cell_free_deep, emit_ref_cell_incref, emit_ref_cell_release_claim,
    emit_ref_cell_store,
};
/// Emit managed PHP reference-cell ownership and dereference helpers.
pub use hash_bytes::emit_hash_bytes;
/// Emit FNV-1a hash helper.
pub use hash_free_deep::emit_hash_free_deep;
/// Emit deep hash free helper.
pub use hash_get::emit_hash_get;
/// Emit hash get helper.
pub use hash_grow::emit_hash_grow;
pub use hash_pin::emit_hash_pin;
pub use hash_write_guard::emit_hash_write_guards;
/// Emit hash grow helper.
pub use hash_ref_element::emit_hash_ref_element;
/// Emit associative element promotion to a managed reference cell.
pub use hash_bind_ref_element::emit_hash_bind_ref_element;
/// Emit associative element binding to an existing managed reference cell.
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
pub use array_unbox_values::emit_array_unbox_values;
/// Emit hash-to-Mixed conversion helper.
pub use hash_union::emit_hash_union;
/// Emit hash union helper.
pub use hash_unshift_mixed::emit_hash_unshift_mixed;
/// Emit boxed-value prepend support for associative arrays.
pub use hash_unset::emit_hash_unset;
/// Emit hash unset (single-key removal) helper.
pub use heap_alloc::emit_heap_alloc;
/// Emit the bin-merging consolidation pass and the bin reset helper.
pub use heap_consolidate::emit_heap_consolidate;
/// Bytes of the exact size-class bin table the runtime data reserves.
pub(crate) use heap_consolidate::{heap_bin_mark_bytes, HEAP_BIN_TABLE_BYTES};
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
pub use in_array_mixed_container::emit_in_array_mixed_container;
/// Emit membership over indexed or associative arrays stored in boxed gradual values.
pub use in_array_mixed_int::emit_in_array_mixed_int;
/// Emit integer membership over boxed-Mixed indexed arrays.
pub use foreach_non_iterable_warning::{
    emit_foreach_non_iterable_warning, FOREACH_NON_ITERABLE_MESSAGES,
};
/// Emit the PHP `foreach()` non-iterable-argument warning helper.
pub use nan_bool_coercion_warning::{
    emit_nan_bool_coercion_probe, emit_nan_bool_coercion_probe_call,
    emit_nan_bool_coercion_probe_guard, emit_nan_bool_coercion_probe_leaf,
    emit_nan_bool_coercion_warning, emit_nan_string_coercion_probe,
    emit_nan_string_coercion_probe_call, emit_nan_string_coercion_probe_guard,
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
pub(crate) use mixed_bit_not::{emit_mixed_bit_not, BIT_NOT_PREFIX, BIT_NOT_TYPE_ROWS};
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
pub(crate) use mixed_numeric_binops::{emit_numeric_site_entry, numeric_site_table_seed};
pub use mixed_bitwise::emit_mixed_bitwise;
/// Emit Mixed numeric binary operations helper.
pub use int_checked_binops::emit_int_checked_binops;
pub use int_div_checked::emit_int_div_checked;
pub use mixed_numeric_div::emit_mixed_numeric_div;
pub use arith_operand_error::emit_arith_operand_errors;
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
