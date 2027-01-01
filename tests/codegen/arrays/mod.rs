//! Purpose:
//! Groups the array suites integration test submodules into the parent suite.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Submodules group focused fixtures for associative arrays, indexed, associative-array helper builtins, nested arrays, array callbacks, list/key-edge builtins, the internal array pointer family, the hash key/value sorts that relink iteration order, runtime allocation-size guards, the maximum-size bounds reference PHP reports as a catchable `ValueError`, mutating builtins whose by-reference argument is a by-reference parameter or a property, static property, or container element, array builtin parameters widened to match reference PHP's parameter lists, the storage type stamped on array literals returned directly from a closure, when an element write reads its index relative to the right-hand side, the element type an array literal stamps on a builtin call, `array_values`/`array_flip`/`in_array` over a `mixed` receiver, float-key deprecations on compound updates through property, static-property, and boxed `mixed` receivers, integer keys that skip slots of a non-empty packed local, subclass or interface-implementation instances written into declared object element arrays, indexed literals whose items are instances of related classes, integer arithmetic appended to a declared `array<int>` local, `=&` aliases of one array written with values of another element type, `array_push()`/`array_splice()`/rebinding that widens a local's element type, and `uksort()` over hashes whose keys are statically `mixed`.

mod allocation_guards;
mod fill_boxed_integers;
mod size_bounds;
mod assoc;
mod autovivification;
mod assoc_push;
mod append_history;
mod append_receivers;
mod append_writes;
mod append_cancellation_review;
mod closure_literal_returns;
mod by_ref_params;
mod by_ref_places;
mod mixed_element_references;
mod reference_alias_storage;
mod array_push_widening;
mod boxed_global_and_property_receivers;
mod indexed;
mod internal_pointer;
mod key_sort;
mod key_case;
mod key_sort_flags;
mod set_callbacks_keyed;
mod assoc_helpers;
mod assoc_chunk;
mod nested;
mod callbacks;
mod boxed_filter;
mod boxed_predicates;
mod foreach_key_write;
mod foreach_by_ref_growth;
mod foreach_by_ref_call_source;
mod foreach_value_append;
mod foreach_hash_scalars;
mod element_value_views;
mod list_and_keys;
mod list_unpack;
mod nested_autovivify;
mod nested_mixed_write;
mod mixed_append_autovivify;
mod assoc_set_ops;
mod bare_array_values;
mod assoc_spread;
mod assoc_literal_spreads;
mod widened_signatures;
mod write_evaluation_order;
mod float_key_diagnostics;
mod float_key_compound_receivers;
mod declared_int_appends;
mod literal_element_types;
mod mixed_operators;
mod stream_constant_elements;
mod mixed_receiver_builtins;
mod object_element_literals;
mod object_element_upcasts;
mod sparse_int_keys;
mod uksort_mixed_keys;
