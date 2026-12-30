//! Purpose:
//! Generates heap, reference-counting and cycle-collection assembly for elephc.
//!
//! Called from:
//! - The compiler runtime orchestrator through its host emitter adapter.
//!
//! Key details:
//! - This code runs in the compiler and emits assembly; it is never a target-program library.

#![forbid(unsafe_code)]

mod architecture;
mod emitter;
pub(crate) mod abi;
pub mod layout;
pub mod portable;
pub mod persistent_text;
pub mod assertion_owners;
pub mod callback_queue;
pub mod getopt;
pub mod cleanup;
pub use architecture::Arch;
pub use emitter::{AssemblyEmitter, Emitter, GcStatusSelectors, MemoryContext, TargetAbi};
mod contracts;
pub use contracts::{FrameOffset, GuardLayout, HeapKind, RecordOffset};

pub mod deferred_free;
pub mod bridge_memory;
pub mod gc_mark_stack;
pub mod decref_any;
pub mod decref_array;
pub mod decref_hash;
pub mod decref_mixed;
pub mod decref_object;
pub mod eval_array_references;
pub mod eval_context_slot;
pub mod eval_registration_rows;
pub mod gc_callable_children;
pub mod gc_candidates;
pub mod gc_collect_budget;
pub mod gc_collect_cycles;
pub mod gc_collect_cycles_x86_64;
pub mod gc_control;
pub mod gc_destructors;
pub mod gc_eval_object_children;
pub mod gc_exceptions;
pub mod gc_frame_children;
pub mod gc_frame_slots;
pub mod gc_host_roots;
pub mod gc_mark_reachable;
pub mod gc_note_child_ref;
pub mod gc_object_children;
pub mod gc_weak_observers;
pub mod hash_layout;
pub mod hash_may_have_cyclic_values;
pub mod heap_alloc;
pub mod heap_consolidate;
pub mod heap_debug_check_live;
pub mod heap_debug_fail;
pub mod heap_debug_report;
pub mod heap_debug_validate_free_list;
pub mod heap_free;
pub mod heap_grow_tail;
pub mod heap_kind;
pub mod heap_live_bases;
pub mod heap_refcount;
pub mod incref;
/// Native calls that change ownership of the current pointer.
pub mod reference_count;
pub mod memory;
pub mod published_graph;
pub mod symbol_owners;

pub mod diagnostics;
pub mod values;
pub mod strings;
pub mod buffers;
pub mod reference_cells;
mod value_features;
pub use value_features::ValueFeatures;
pub mod data;
pub mod callables;
pub mod cleanup_preserve;
pub mod exception_state;
pub mod protected_callback;

pub mod temporary_owners;
pub mod terminal_cleanup;
pub mod identity_pin;
pub mod object_handles;
pub mod stacks;

pub mod interop;

pub mod cleanup_fast_paths;

pub mod activation_cleanup;
pub mod activation_records;
pub mod guarded_owners;
pub mod hydration_owners;
pub mod scoped_owners;

pub mod weak_cache;
pub mod hash_entry_references;

pub mod owner_records;

pub mod foreign_release;
pub mod foreign_pending;
pub mod conditional_owner;

pub mod frame_owners;

pub mod arena_reset;
pub mod deferred_owners;
pub mod handler_owners;
#[path = "return_ownership.rs"]
pub mod return_ownership;

pub mod coroutine_storage;

pub mod callback_result;
pub mod backtrace_storage;
pub mod pcntl_handlers;
