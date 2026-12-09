//! Purpose:
//! Emits runtime helpers for managed PHP values, containers, resources, objects, and buffers.
//!
//! Called from:
//! - `super::emit_runtime()` after the core runtime helpers.
//!
//! Key details:
//! - Keeps heap, GC, eval-scope, SPL, object, and buffer helpers in dependency order.

use super::super::{
    arrays, buffers, compare, eval_bridge, eval_scope, io, objects, resource_ids,
    resource_inventory, spl,
};
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::RuntimeFeatures;

/// Emits helpers for managed values and their container or object abstractions.
pub(super) fn emit_managed_runtime(emitter: &mut Emitter, features: RuntimeFeatures) {
    // Array runtime functions
    arrays::emit_heap_alloc(emitter);
    arrays::emit_heap_grow_tail(emitter);
    arrays::emit_heap_consolidate(emitter);
    super::super::reference_cells::emit_reference_cells(emitter, features.native_reference_validation);
    if features.native_reference_validation {
        super::super::reference_cells::emit_validation_coordinator(emitter);
        super::super::reference_cells::emit_validation_commit(emitter);
        super::super::reference_cells::emit_validation_publish(emitter);
        super::super::reference_cells::emit_source_lifecycle(emitter);
    }
    arrays::emit_heap_debug_fail(emitter);
    arrays::emit_heap_debug_check_live(emitter);
    arrays::emit_heap_debug_validate_free_list(emitter);
    arrays::emit_heap_debug_report(emitter);
    arrays::emit_heap_kind(emitter);
    arrays::emit_heap_free(emitter, features.eval_bridge, features.mbstring || features.eval_bridge);
    arrays::emit_array_free_deep(emitter);
    arrays::emit_array_clone_shallow(emitter);
    arrays::emit_array_ensure_unique(emitter);
    arrays::emit_array_grow(emitter);
    arrays::emit_array_new(emitter);
    arrays::emit_array_map_sum_probe_int(emitter);
    arrays::emit_array_sum_probe_small(emitter);
    arrays::emit_array_sum_int(emitter);
    arrays::emit_keyed_kernels(emitter);
    arrays::emit_array_type_check(emitter);
    arrays::emit_array_push_int(emitter);
    arrays::emit_array_push_refcounted(emitter);
    arrays::emit_array_push_str(emitter);
    arrays::emit_array_set_int(emitter);
    arrays::emit_array_set_mixed(emitter);
    arrays::emit_ref_marker_store(emitter);
    arrays::emit_elem_ref_cell(emitter);
    arrays::emit_array_set_mixed_key(emitter);
    arrays::emit_array_get_mixed_key(emitter);
    arrays::emit_array_set_callable(emitter);
    arrays::emit_array_set_refcounted(emitter);
    arrays::emit_array_set_str(emitter);
    arrays::emit_array_to_hash_if_indexed(emitter);
    arrays::emit_array_union(emitter);
    arrays::emit_array_union_gradual(emitter);
    arrays::emit_array_hash_union(emitter);
    arrays::emit_hash_array_union(emitter);
    arrays::emit_random_u32(emitter);
    arrays::emit_random_uniform(emitter);
    arrays::emit_random_u64(emitter);
    arrays::emit_random_uniform64(emitter);
    arrays::emit_merge_sort(emitter);
    arrays::emit_sort_int(emitter, false);
    arrays::emit_sort_int(emitter, true);
    arrays::emit_sort_str(emitter, false);
    arrays::emit_sort_str(emitter, true);
    arrays::emit_hash_bytes(emitter);
    arrays::emit_hash_key_hash(emitter);
    arrays::emit_hash_key_eq(emitter);
    arrays::emit_hash_normalize_key(emitter);
    arrays::emit_hash_clone_shallow(emitter);
    arrays::emit_hash_debug_validate_chain(emitter);
    arrays::emit_hash_ensure_unique(emitter);
    arrays::emit_hash_pin(emitter);
    arrays::emit_hash_write_guards(emitter);
    arrays::emit_hash_new(emitter);
    arrays::emit_hash_grow(emitter);
    arrays::emit_hash_may_have_cyclic_values(emitter);
    arrays::emit_hash_set(emitter);
    arrays::emit_hash_unset(emitter);
    arrays::emit_hash_append(emitter);
    arrays::emit_hash_insert_owned(emitter);
    arrays::emit_hash_get(emitter);
    arrays::emit_hash_iter(emitter);
    arrays::emit_call_argument_unpack(emitter);
    arrays::emit_hash_union(emitter);
    arrays::emit_hash_spread(emitter);
    arrays::emit_hash_to_mixed(emitter);
    arrays::emit_array_unbox_values(emitter);
    arrays::emit_hash_sum_mixed(emitter);
    arrays::emit_hash_unshift_mixed(emitter);
    arrays::emit_hash_count(emitter);
    arrays::emit_hash_free_deep(emitter);
    arrays::emit_array_key_exists(emitter);
    arrays::emit_array_key_exists_mixed_key(emitter);
    arrays::emit_undefined_array_key_warning(emitter);
    arrays::emit_float_key_to_int(emitter);
    arrays::emit_array_search(emitter);
    arrays::emit_in_array_mixed_container(emitter);
    arrays::emit_in_array_mixed_int(emitter);
    arrays::emit_array_reverse(emitter);
    arrays::emit_array_reverse_boxed(emitter);
    arrays::emit_array_reverse_refcounted(emitter);
    arrays::emit_array_sum(emitter);
    arrays::emit_array_sum_mixed(emitter);
    arrays::emit_array_product(emitter);
    arrays::emit_array_numeric_aggregate(emitter);
    arrays::emit_array_shift(emitter);
    arrays::emit_array_take_boxed(emitter);
    arrays::emit_array_unshift(emitter);
    arrays::emit_array_merge(emitter);
    arrays::emit_array_merge_boxed(emitter);
    arrays::emit_array_merge_refcounted(emitter);
    arrays::emit_array_merge_str(emitter);
    arrays::emit_array_slice(emitter);
    arrays::emit_array_slice_refcounted(emitter);
    arrays::emit_array_slice_to_hash(emitter);
    arrays::emit_hash_slice(emitter);
    arrays::emit_array_chunk_to_hash(emitter);
    arrays::emit_hash_chunk(emitter);
    arrays::emit_range(emitter);
    arrays::emit_shuffle(emitter);
arrays::emit_hash_shuffle_links(emitter);
    arrays::emit_mt_uniform(emitter);
    arrays::emit_array_fill(emitter);
    arrays::emit_array_fill_assoc(emitter);
    arrays::emit_array_fill_refcounted(emitter);
    arrays::emit_array_fill_run(emitter);
    arrays::emit_array_fill_str(emitter);
    arrays::emit_array_pad(emitter);
    arrays::emit_array_pad_refcounted(emitter);
    arrays::emit_array_diff(emitter);
    arrays::emit_array_diff_refcounted(emitter);
    arrays::emit_array_is_list(emitter);
    arrays::emit_array_has_refs(emitter);
    arrays::emit_packed_box_layout(emitter);
    arrays::emit_array_merge_packed(emitter);
    arrays::emit_array_pad_packed(emitter);
    arrays::emit_array_unbox_slots(emitter);
    arrays::emit_array_edge_key(emitter);
    arrays::emit_array_edge_value(emitter);
    arrays::emit_array_ptr_seek(emitter);
    arrays::emit_array_ptr_key(emitter);
    arrays::emit_array_ptr_value(emitter);
    arrays::emit_array_intersect(emitter);
    arrays::emit_array_intersect_hash(emitter);
    arrays::emit_array_intersect_refcounted(emitter);
    arrays::emit_array_flip(emitter);
    arrays::emit_array_flip_boxed(emitter);
    arrays::emit_array_count_values(emitter);
    arrays::emit_array_flip_string(emitter);
    arrays::emit_hash_flip(emitter);
    arrays::emit_hash_map(emitter);
    arrays::emit_array_combine(emitter);
    arrays::emit_array_combine_refcounted(emitter);
    arrays::emit_array_fill_keys(emitter);
    arrays::emit_array_fill_keys_refcounted(emitter);
    arrays::emit_array_chunk(emitter);
    arrays::emit_array_chunk_refcounted(emitter);
    arrays::emit_array_column(emitter);
    arrays::emit_array_column_boxed(emitter);
    arrays::emit_array_column_mixed(emitter);
    arrays::emit_array_column_ref(emitter);
    arrays::emit_array_column_str(emitter);
    arrays::emit_array_splice(emitter);
    arrays::emit_array_splice_refcounted(emitter);
    arrays::emit_array_splice_insert(emitter);
    arrays::emit_array_splice_insert_refcounted(emitter);
    arrays::emit_array_splice_insert_boxed(emitter);
    arrays::emit_array_splice_insert_unboxed(emitter);
    arrays::emit_array_slice_str(emitter);
    arrays::emit_array_splice_str(emitter);
    arrays::emit_array_splice_insert_str(emitter);
    arrays::emit_array_diff_key(emitter);
    arrays::emit_array_intersect_key(emitter);
    arrays::emit_array_to_hash(emitter);
    arrays::emit_array_to_hash_steal(emitter);
    arrays::emit_array_to_hash_reverse(emitter);
    arrays::emit_array_to_hash_unique(emitter);
    arrays::emit_hash_to_hash_reverse(emitter);
    arrays::emit_hash_reindex(emitter);
    arrays::emit_hash_to_hash_unique(emitter);
    arrays::emit_array_replace(emitter);
    arrays::emit_array_replace_recursive(emitter);
    arrays::emit_assoc_diff_intersect(emitter);
    arrays::emit_amr_box_value(emitter);
    arrays::emit_array_merge_recursive(emitter);
    arrays::emit_array_multisort(emitter);
    arrays::emit_asort(emitter);
    arrays::emit_hash_sort(emitter);
arrays::emit_hash_reindex_dense(emitter);
    arrays::emit_natsort(emitter);
    arrays::emit_array_map(emitter);
    arrays::emit_array_map_boxed(emitter);
    arrays::emit_in_array_boxed(emitter);
    arrays::emit_array_search_boxed(emitter);
    arrays::emit_array_map_mixed(emitter);
    arrays::emit_array_map_str(emitter);
    arrays::emit_array_map_str_owned(emitter);
    arrays::emit_array_filter_int_direct(emitter);
    arrays::emit_array_predicate_boxed(emitter);
    arrays::emit_array_filter_mixed(emitter);
    arrays::emit_array_reduce_int_direct(emitter);
    arrays::emit_array_reduce(emitter);
    arrays::emit_array_reduce_str(emitter);
    arrays::emit_array_reduce_boxed(emitter);
    arrays::emit_array_walk(emitter);
    arrays::emit_array_walk_ref(emitter);
    arrays::emit_array_walk_boxed(emitter);
    arrays::emit_array_walk_recursive(emitter);
    arrays::emit_array_udiff_uintersect(emitter);
    arrays::emit_array_change_key_case(emitter);
    arrays::emit_php_compare_slots(emitter);
arrays::emit_hash_sort_require_scalars(emitter);
    arrays::emit_float_compare_slots(emitter);
    arrays::emit_float_sort(emitter);
    arrays::emit_usort(emitter);
    arrays::emit_usort_str(emitter);
    arrays::emit_array_to_mixed(emitter);
    arrays::emit_array_to_pointer_words(emitter);
    arrays::emit_array_from_mixed(emitter);
    arrays::emit_array_merge_into(emitter);
    arrays::emit_array_merge_into_refcounted(emitter);
    arrays::emit_decref_any(emitter);
    arrays::emit_decref_mixed(emitter);
    arrays::emit_deferred_free(emitter);
    arrays::emit_global_ref_cell(emitter);
    arrays::emit_ref_cell_alloc(emitter);
    arrays::emit_ref_cell_incref(emitter);
    arrays::emit_ref_cell_release_claim(emitter);
    arrays::emit_ref_cell_decref(emitter);
    arrays::emit_ref_cell_free_deep(emitter);
    arrays::emit_deref_if_reference(emitter);
    arrays::emit_ref_cell_store(emitter);
    arrays::emit_hash_ref_element(emitter);
    arrays::emit_hash_bind_ref_element(emitter);
    arrays::emit_mixed_box_raw(emitter);
    arrays::emit_indexed_pop(emitter);
    arrays::emit_hash_pop(emitter);
    arrays::emit_indexed_shift(emitter);
    arrays::emit_hash_shift(emitter);
    arrays::emit_mixed_from_array_kind(emitter);
    arrays::emit_mixed_to_owned_hash(emitter);
    arrays::emit_gc_note_child_ref(emitter);
    arrays::emit_gc_eval_object_children(emitter);
    arrays::emit_gc_callable_children(emitter);
    arrays::emit_gc_object_children(emitter);
    arrays::emit_gc_frame_children(emitter);
    arrays::emit_gc_frame_slots(emitter);
    arrays::emit_gc_mark_reachable(emitter);
    arrays::emit_gc_mark_stack(emitter);
    arrays::emit_gc_control(emitter);
    arrays::emit_memory(emitter);
    arrays::emit_bridge_memory(emitter);
    arrays::emit_gc_destructors(emitter);
    arrays::gc_candidates::emit(emitter);
    arrays::emit_gc_collect_cycles(emitter);
    arrays::emit_gc_safepoint(emitter);
    arrays::emit_mixed_reference(emitter);
    arrays::emit_mixed_clone(emitter);
    arrays::emit_mixed_from_value(emitter);
    arrays::emit_mixed_reuse_int_cell(emitter);
    arrays::emit_mixed_from_owned_string(emitter);
    arrays::emit_mixed_cast_array(emitter);
    arrays::emit_mixed_abs(emitter);
    arrays::emit_mixed_bit_not(emitter);
    arrays::emit_mixed_instanceof(emitter);
    arrays::emit_iterable_unsupported_kind(emitter);
    arrays::emit_foreach_non_iterable_warning(emitter);
    arrays::emit_nan_bool_coercion_warning(emitter);
    arrays::emit_iterable_write_stdout(emitter);
    arrays::emit_mixed_cast_bool(emitter);
    arrays::emit_mixed_cast_float(emitter);
    arrays::emit_mixed_cast_int(emitter);
    arrays::emit_mixed_intval_base(emitter);
    arrays::emit_mixed_cast_string(emitter);
    arrays::emit_mixed_count(emitter);
    arrays::emit_mixed_free_deep(emitter, features);
    arrays::emit_mixed_is_empty(emitter);
    arrays::emit_mixed_numeric_binops(emitter);
    arrays::emit_mixed_bitwise(emitter);
    arrays::emit_int_checked_binops(emitter);
    arrays::emit_int_pow_checked(emitter);
    arrays::emit_int_div_checked(emitter);
    arrays::emit_mixed_numeric_div(emitter);
    arrays::emit_mixed_numeric_pow(emitter);
    arrays::emit_arith_operand_errors(emitter);
    arrays::emit_mixed_strict_eq(emitter);
    arrays::emit_array_strict_eq(emitter);
    arrays::emit_mixed_unbox(emitter);
    arrays::emit_mixed_write_stdout(emitter);
    io::emit_backtrace_print_arg(emitter);
    io::emit_backtrace_print_frame(emitter);
    crate::codegen_support::backtrace_tail::emit_runtime(emitter);
    crate::codegen_support::runtime::exceptions::emit_include_frame_reader(emitter);
    crate::codegen_support::arrays::emit_array_stamp_runtime(emitter);
    crate::codegen_support::object_template::emit_object_new_template(emitter);
    crate::codegen_support::object_template::emit_dynamic_new_lookup(emitter);
    crate::codegen_support::value_boxing::emit_box_dynamic_container_runtime(emitter);
    arrays::emit_object_free_deep(emitter, features);
    arrays::emit_refcount(emitter);
    // Native `clone()` and Magician share this compact boxed adapter. Omit it when neither
    // surface is reachable so native-only literal eval keeps its runtime dependency-pure.
    if features.object_clone || features.eval_bridge {
        eval_bridge::emit_object_clone_shallow_runtime(emitter, features.native_reference_validation);
    }
    if features.eval_bridge {
        eval_bridge::emit_eval_bridge_runtime(emitter, features);
    } else if features.eval_scope {
        // Scope-only programs run compiled eval fragments natively: they need
        // the self-contained value wrappers plus the native scope helpers
        // (the magician staticlib supplies the scope symbols only in the full
        // bridge configuration).
        eval_bridge::emit_eval_value_runtime(emitter, features);
        eval_scope::emit_eval_scope_runtime(emitter);
    }

    // SPL runtime-managed containers
    spl::emit_doubly_linked_list_runtime(emitter);
    spl::emit_fixed_array_runtime(emitter);
    spl::emit_spl_offset_runtime(emitter);

    // PHP resource-id registry (its own numbering space, unrelated to object handles)
    resource_ids::emit_resource_ids(emitter);
    resource_inventory::emit_resource_inventory(emitter, features);

    // Object runtime functions
    objects::emit_object_handles(emitter);
    objects::emit_object_to_hash(emitter);
    objects::emit_stdclass_new(emitter);
    objects::emit_stdclass_from_hash(emitter);
    objects::emit_stdclass_get(emitter);
    objects::emit_stdclass_set(emitter);
    objects::emit_mixed_property_get(emitter);
    objects::emit_mixed_property_set(emitter);
    objects::emit_magic_set_guard(emitter);
    objects::emit_mixed_cell_autovivify_array(emitter);
    objects::emit_mixed_array_get(emitter);
    objects::emit_throw_object_not_array(emitter);
    objects::emit_throw_buffer_as_value(emitter);
    objects::emit_mixed_object_offset_unset(emitter);
    objects::emit_throw_serialization_denied(emitter);
    objects::emit_throw_unserialization_denied(emitter);
    objects::emit_mixed_array_set(emitter);
    objects::emit_mixed_buffer_access(emitter);
    objects::emit_mixed_array_append(emitter);
    objects::emit_mixed_array_fetch_for_write(emitter);
    objects::emit_new_by_name(emitter, features.native_reference_validation);
    objects::emit_class_id_by_name(emitter);
    objects::emit_class_alias(emitter);
    objects::emit_stdclass_prop_ref_cell(emitter);
    objects::emit_object_hash_prop_ref_cell(emitter);
    objects::emit_prop_scope_denied(emitter);
    objects::emit_call_object_destructor(emitter);
    objects::emit_shutdown_destructors(emitter);
    // PHP `==` walkers: one boxed-Mixed dispatcher plus the array and object
    // recursion it delegates to. Emitted after the object property accessors it calls.
    compare::emit_mixed_loose_eq(emitter);
    compare::emit_compare_stack_error(emitter);
    compare::emit_mixed_array_loose_eq(emitter);
    compare::emit_obj_loose_eq(emitter);
    compare::emit_php_compare(emitter);
    arrays::emit_min_max_mixed(emitter);
    arrays::emit_min_max_str(emitter);
    arrays::emit_min_max_hash(emitter);
    arrays::emit_mixed_min_max(emitter);
    objects::emit_obj_enum_kind(emitter);
    objects::emit_obj_enum_name_offset(emitter);
    objects::emit_obj_enum_case_name(emitter);
    objects::emit_var_dump_emit_enum_line(emitter);
    objects::emit_pr_obj_desc(emitter);
    objects::emit_print_r_object(emitter);
    objects::emit_native_debug(emitter);
    objects::emit_obj_dump_dyn_props(emitter);
    objects::emit_obj_debuginfo_fetch(emitter);
    objects::emit_vd_debuginfo_object(emitter);
    objects::emit_pr_debuginfo_object(emitter);
    objects::emit_obj_dyn_prop_at(emitter);
    objects::emit_obj_prop_count(emitter);
    objects::emit_obj_prop_name(emitter);
    objects::emit_obj_prop_cast_name(emitter);
    objects::emit_obj_prop_value(emitter);
    objects::emit_object_to_array(emitter);
    objects::emit_json_encode_stdclass(emitter);

    // Buffer runtime functions
    buffers::emit_buffer_resolve(emitter);
    buffers::emit_buffer_try_resolve(emitter);
    buffers::emit_buffer_new(emitter);
    buffers::emit_buffer_free(emitter);
    buffers::emit_buffer_len(emitter);
    buffers::emit_buffer_bounds_fail(emitter);
    buffers::emit_buffer_registry_fail(emitter);
    buffers::emit_buffer_use_after_free(emitter);
}
