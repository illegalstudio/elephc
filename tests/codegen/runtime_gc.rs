//! Purpose:
//! Groups the runtime GC integration test submodules into the parent suite.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Submodules group focused fixtures for basics, regressions, stack args, copy-on-write and cycle handling, growth, related suites, resource scope-cleanup, by-reference builtin arguments that name a property, static property, or container element, calls that OMIT an optional by-reference argument (whose caller-side cell nothing reads back), the reference a `foreach` loop holds on an object source, the containers an array literal allocates when it defaults a property, boxed or nested, and read-modify-write stores into a typed static property or a property array element.
//! - Submodules group focused fixtures for basics, regressions, stack args, copy-on-write and cycle handling, growth, related suites, resource scope-cleanup, by-reference builtin arguments that name a property, static property, or container element, calls that OMIT an optional by-reference argument (whose caller-side cell nothing reads back), the reference a `foreach` loop holds on an object source, and the ownership of an array literal whose element is an array-returning builtin call.
//! - The `assoc_chunk` submodule checks heap balance when `array_chunk()` copies an associative receiver.
//! - The `deep_release` submodule checks that releasing or collecting deeply nested values stays off the native stack.
//! - The `mixed_receiver_property_writes` submodule checks the ownership of a property write whose receiver is statically `mixed`.
//! - The `property_hook_set_owners` submodule checks that a throwing set-hook accessor releases the caller's owning RHS temporary.
//! - The `declared_int_return_refusals` submodule checks that a refused declared `int` return releases the temporary it returned.

#[path = "runtime_gc/mixed_inc_dec_in_place.rs"]
mod mixed_inc_dec_in_place;
#[path = "runtime_gc/case_transform_owners.rs"]
mod case_transform_owners;
#[path = "runtime_gc/borrowed_numeric.rs"]
mod borrowed_numeric;
#[path = "runtime_gc/print_r_capture.rs"]
mod print_r_capture;
#[path = "runtime_gc/owned_tostring.rs"]
mod owned_tostring;
#[path = "runtime_gc/invoker_stringable_arguments.rs"]
mod invoker_stringable_arguments;
#[path = "runtime_gc/borrowed_string_reads.rs"]
mod borrowed_string_reads;
mod shared_property_reads;
mod foreach_hash_scalars;
mod global_return_owners;
mod global_array_references;
mod xml_mixed_append;
mod shared_property_writes;
mod native_raw_property_guards;
mod late_string_arguments;
mod native_isset_key_owners;
mod conditional_indexed_accumulation;
#[path = "runtime_gc/ref_local_append.rs"]
mod ref_local_append;
#[path = "runtime_gc/string_offset_lifetime.rs"]
mod string_offset_lifetime;
#[path = "runtime_gc/stream_filter_owners.rs"]
mod stream_filter_owners;
mod leaf_array_cycles;
mod eval_method_adapter_owners;
mod eval_builtin_argument_operands;
#[path = "runtime_gc/eval_call_adapter_owners.rs"]
mod eval_call_adapter_owners;
mod eval_reflection_factory_owners;
mod eval_reflection_parameter_target_owners;
mod method_receiver_owners;
mod file_write_owners;
mod eval_string_split_owners;
mod eval_persistent_owners;
#[path = "runtime_gc/static_eval_arrays.rs"]
mod static_eval_arrays;
mod scalar_widening_owners;
#[path = "runtime_gc/json_decode_owners.rs"]
mod json_decode_owners;
#[path = "runtime_gc/string_append.rs"]
mod string_append;
#[path = "runtime_gc/bcmath_number.rs"]
mod bcmath_number;
#[path = "runtime_gc/basics.rs"]
mod basics;
#[path = "runtime_gc/branch_conditions.rs"]
mod branch_conditions;
#[path = "runtime_gc/conditional_assignment_owners.rs"]
mod conditional_assignment_owners;
#[path = "runtime_gc/receiver_parameter_owners.rs"]
mod receiver_parameter_owners;
mod guarded_interface_mutations;
#[path = "runtime_gc/large_unary_string_results.rs"]
mod large_unary_string_results;
#[path = "runtime_gc/static_local_initializers.rs"]
mod static_local_initializers;
#[path = "runtime_gc/ini_lookup_arguments.rs"]
mod ini_lookup_arguments;
#[path = "runtime_gc/memory_limit_runtime.rs"]
mod memory_limit_runtime;
#[path = "runtime_gc/fatal_display_errors.rs"]
mod fatal_display_errors;
#[path = "runtime_gc/memory_fatal_report.rs"]
mod memory_fatal_report;
#[path = "runtime_gc/mixed_string_cast_return.rs"]
mod mixed_string_cast_return;
#[path = "runtime_gc/stream_registry.rs"]
mod stream_registry;
#[path = "runtime_gc/pointer_read_owners.rs"]
mod pointer_read_owners;
mod filter_brigade_owners;
#[path = "runtime_gc/pending_return_owners.rs"]
mod pending_return_owners;
#[path = "runtime_gc/object_cast.rs"]
mod object_cast;
#[path = "runtime_gc/array_cast.rs"]
mod array_cast;
#[path = "runtime_gc/nullable_string_return.rs"]
mod nullable_string_return;
mod nullable_flow_slots;
#[path = "runtime_gc/nullable_array_read_owners.rs"]
mod nullable_array_read_owners;
#[path = "runtime_gc/nullable_native_isset.rs"]
mod nullable_native_isset;
#[path = "runtime_gc/iconv.rs"]
mod iconv;
#[path = "runtime_gc/mbstring.rs"]
mod mbstring;
#[path = "runtime_gc/mbstring_capture_hash.rs"]
mod mbstring_capture_hash;
#[path = "runtime_gc/destructor_resurrection.rs"]
mod destructor_resurrection;
#[path = "runtime_gc/argument_guards.rs"]
mod argument_guards;
#[path = "runtime_gc/deep_cleanup.rs"]
mod deep_cleanup;
#[path = "runtime_gc/scalar_mixed_cleanup.rs"]
mod scalar_mixed_cleanup;
mod scalar_set_fast_path;
mod heap_tail_scan;
#[path = "runtime_gc/eval_constructor.rs"]
mod eval_constructor;
#[path = "runtime_gc/eval_native_calls.rs"]
mod eval_native_calls;
#[path = "runtime_gc/eval_cycles.rs"]
mod eval_cycles;
#[path = "runtime_gc/eval_declared_array_properties.rs"]
mod eval_declared_array_properties;
#[path = "runtime_gc/parse_url.rs"]
mod parse_url;
#[path = "runtime_gc/getenv.rs"]
mod getenv;
#[path = "runtime_gc/pcntl.rs"]
mod pcntl;
#[path = "runtime_gc/putenv.rs"]
mod putenv;
#[path = "runtime_gc/regressions.rs"]
mod regressions;
#[path = "runtime_gc/assoc_rebind_release.rs"]
mod assoc_rebind_release;
#[path = "runtime_gc/hash_value_widening.rs"]
mod hash_value_widening;
#[path = "runtime_gc/branch_join_boxing.rs"]
mod branch_join_boxing;
#[path = "runtime_gc/by_ref_foreach_reference_cells.rs"]
mod by_ref_foreach_reference_cells;
#[path = "runtime_gc/compound_assign_stores.rs"]
mod compound_assign_stores;
#[path = "runtime_gc/assoc_chunk.rs"]
mod assoc_chunk;
#[path = "runtime_gc/literal_builtin_elements.rs"]
mod literal_builtin_elements;
#[path = "runtime_gc/mixed_receiver_property_writes.rs"]
mod mixed_receiver_property_writes;
mod property_dimension_fetch_modes;
mod property_magic_dimension_guards;
mod property_magic_appends;
mod property_append_storage;
#[path = "runtime_gc/assoc_literal_spreads.rs"]
mod assoc_literal_spreads;
mod nested_nullable_property_compound;
#[path = "runtime_gc/nullable_property_writes.rs"]
mod nullable_property_writes;
mod property_source_destructor_owners;
#[path = "runtime_gc/object_supertype_rebind.rs"]
mod object_supertype_rebind;
#[path = "runtime_gc/boxed_property_defaults.rs"]
mod boxed_property_defaults;
#[path = "runtime_gc/by_ref_place_args.rs"]
mod by_ref_place_args;
#[path = "runtime_gc/nullable_ref_writeback.rs"]
mod nullable_ref_writeback;
#[path = "runtime_gc/by_ref_variadic_writeback.rs"]
mod by_ref_variadic_writeback;
#[path = "runtime_gc/heterogeneous_variadics.rs"]
mod heterogeneous_variadics;
#[path = "runtime_gc/variadic_key_writes.rs"]
mod variadic_key_writes;
#[path = "runtime_gc/omitted_by_ref_default_args.rs"]
mod omitted_by_ref_default_args;

#[path = "runtime_gc/callable_property_owners.rs"]
mod callable_property_owners;
#[path = "runtime_gc/foreach_object_source.rs"]
mod foreach_object_source;
mod foreach_nested_owners;
mod fiber_transfer_owners;
#[path = "runtime_gc/foreach_iterator_aggregate_owner.rs"]
mod foreach_iterator_aggregate_owner;
#[path = "runtime_gc/nested_property_defaults.rs"]
mod nested_property_defaults;
#[path = "runtime_gc/spread_promotion.rs"]
mod spread_promotion;
#[path = "runtime_gc/stack_args.rs"]
mod stack_args;
#[path = "runtime_gc/cow_and_cycles.rs"]
mod cow_and_cycles;
mod missing_key_unset;
#[path = "runtime_gc/core_builtins.rs"]
mod core_builtins;
#[path = "runtime_gc/dynamic_property_cycles.rs"]
mod dynamic_property_cycles;
mod gc_exception_recovery;
mod destructor_cleanup;
mod destructor_catch_cleanup;
mod callback_argument_cleanup;
mod argument_evaluation_owners;
mod codegen_guard_operand_owners;
mod property_hook_set_owners;
mod offset_unset_key_guards;
mod array_edge_type_errors;
mod call_coercion_owners;
#[path = "runtime_gc/declared_int_return_refusals.rs"]
mod declared_int_return_refusals;
mod eval_sparse_arrays;
mod boxed_array_merge;
mod boxed_array_flip;
mod boxed_array_membership;
mod boxed_array_spread;
mod boxed_array_map;
mod boxed_array_reduce;
mod boxed_array_walk;
mod boxed_array_aggregates;
mod boxed_array_multisort;
mod instanceof_operand_owners;
mod boxed_array_set_comparators;
mod boxed_array_write_owners;
mod key_set_callable_owners;
mod static_callable_string_owners;
mod boxed_array_implode;
mod boxed_array_reference_outputs;
mod boxed_array_column;
mod boxed_array_take;
mod boxed_array_unshift;
mod boxed_array_sort;
mod boxed_array_reverse;
mod boxed_array_splice;
mod boxed_array_slice;
mod boxed_array_key_sort;
mod boxed_array_usort;
mod reference_cell_owners;
mod callable_operand_owners;
mod first_class_callable_condition_owners;
mod mixed_string_offset_write_owners;
mod capture_view_owners;
mod descriptor_reference_args;
#[path = "runtime_gc/typed_reference_storage.rs"]
mod typed_reference_storage;
#[path = "runtime_gc/null_into_scalar_local.rs"]
mod null_into_scalar_local;
mod descriptor_callable_owners;
mod descriptor_unpack_keys;
mod descriptor_variadic_container;
mod keyed_closure_collector;
mod class_name_owners;
mod handler_registration_owners;
mod closure_reference_owners;
mod boxed_array_call_results;
mod compiled_method_results;
#[path = "runtime_gc/class_override_results.rs"]
mod class_override_results;
mod intrinsic_method_results;
mod mixed_parameters;
mod issue_551_ownership;
mod object_mixed_return_owners;
mod native_string_arguments;
mod native_property_unset;
#[path = "runtime_gc/native_mixed_property_aliases.rs"]
mod native_mixed_property_aliases;
#[path = "runtime_gc/native_reference_validation_support.rs"]
mod native_reference_validation_support;
#[path = "runtime_gc/native_reference_publication.rs"]
mod native_reference_publication;
mod native_static_reference_cells;
mod native_reference_object_constraints;
mod native_reference_eval_snapshots;
mod native_reference_body_views;
#[path = "runtime_gc/native_reference_validation_pins.rs"]
mod native_reference_validation_pins;
#[path = "runtime_gc/native_reference_parameter_leases.rs"]
mod native_reference_parameter_leases;
mod shared_return_epilogues;
mod eval_closure_receivers;
mod eval_alias_unwind;
mod eval_call_result_owners;
mod eval_argument_lifetimes;
mod eval_array_references;
mod eval_operand_owners;
mod eval_scope_writeback;
mod unserialize_hydration_data;
mod serialize_magic_results;
#[path = "runtime_gc/growth.rs"]
mod growth;
#[path = "runtime_gc/allocator_bins.rs"]
mod allocator_bins;
#[path = "runtime_gc/heap.rs"]
mod heap;
mod split_remainders;
#[path = "runtime_gc/implode_boxed_operand.rs"]
mod implode_boxed_operand;
#[path = "runtime_gc/heap_codegen.rs"]
mod heap_codegen;
#[path = "runtime_gc/memory_metrics.rs"]
mod memory_metrics;
#[path = "runtime_gc/resource_scope_cleanup.rs"]
mod resource_scope_cleanup;
#[path = "runtime_gc/resource_inventory.rs"]
mod resource_inventory;
#[path = "runtime_gc/class_param_return.rs"]
mod class_param_return;
#[path = "runtime_gc/string_param_return.rs"]
mod string_param_return;
#[path = "runtime_gc/reflection_attribute_filter.rs"]
mod reflection_attribute_filter;
#[path = "runtime_gc/tagged_scalar_boxing.rs"]
mod tagged_scalar_boxing;
#[path = "runtime_gc/string_offset_writes.rs"]
mod string_offset_writes;
#[path = "runtime_gc/gc_incoming_cache.rs"]
mod gc_incoming_cache;
#[path = "runtime_gc/unshift_reference_cow.rs"]
mod unshift_reference_cow;
mod native_callback_results;
mod entity_slot_owners;

#[path = "runtime_gc/heap_small_bins.rs"]
mod heap_small_bins;

#[path = "runtime_gc/gc_candidate_cost.rs"]
mod gc_candidate_cost;

mod callable_cycles;

mod native_object_cycles;

mod incomplete_object_cycles;

mod coroutine_cancellation;
#[path = "runtime_gc/coroutine_boundaries.rs"]
mod coroutine_boundaries;
#[path = "runtime_gc/coroutine_eval.rs"]
mod coroutine_eval;

#[path = "runtime_gc/coroutine_debuginfo.rs"]
mod coroutine_debuginfo;

mod coroutine_slot_set;
#[path = "runtime_gc/counter_regions.rs"]
mod counter_regions;
#[path = "runtime_gc/numeric_seed_cells.rs"]
mod numeric_seed_cells;
#[path = "runtime_gc/settype_foreach.rs"]
mod settype_foreach;
#[path = "runtime_gc/static_object_exports.rs"]
mod static_object_exports;
#[path = "runtime_gc/var_export_owners.rs"]
mod var_export_owners;
#[path = "runtime_gc/gmp_exception_operands.rs"]
mod gmp_exception_operands;

mod eval_reference_escape;
mod leaf_unset_collection;
mod foreach_hash_objects;
mod property_element_writes;
mod null_receiver_property_writes;
mod nullable_identity_guards;
mod safe_point_budget;

#[path = "runtime_gc/exit_destructors.rs"]
mod exit_destructors;
#[path = "runtime_gc/uncaught_destructors.rs"]
mod uncaught_destructors;
#[path = "runtime_gc/dynamic_first_class.rs"]
mod dynamic_first_class;
#[path = "runtime_gc/closure_factory_storage.rs"]
mod closure_factory_storage;
#[path = "runtime_gc/deep_release.rs"]
mod deep_release;
#[path = "runtime_gc/property_receiver_arguments.rs"]
mod property_receiver_arguments;
#[path = "runtime_gc/consuming_reference_cow.rs"]
mod consuming_reference_cow;
#[path = "runtime_gc/magic_call_argument_owners.rs"]
mod magic_call_argument_owners;
#[path = "runtime_gc/formatter_argument_owners.rs"]
mod formatter_argument_owners;
#[path = "runtime_gc/hidden_null_returns.rs"]
mod hidden_null_returns;
#[path = "runtime_gc/null_array_operands.rs"]
mod null_array_operands;
#[path = "runtime_gc/static_array_returns.rs"]
mod static_array_returns;
#[path = "runtime_gc/static_references.rs"]
mod static_references;
#[path = "runtime_gc/global_array_returns.rs"]
mod global_array_returns;
#[path = "runtime_gc/global_references.rs"]
mod global_references;
#[path = "runtime_gc/loop_object_cursors.rs"]
mod loop_object_cursors;
#[path = "runtime_gc/scalar_default_storage.rs"]
mod scalar_default_storage;
