//! Purpose:
//! Collects exception runtime emitters and re-exports the helper emission surface.
//! The module groups throw, rethrow, cleanup, dynamic instanceof, and catch matching helpers.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` via the exception runtime section.
//!
//! Key details:
//! - Exception matching and unwinding must keep handler-stack, call-frame cleanup, and class metadata invariants aligned.

pub mod boxed_owner;
pub mod cleanup_frames;
pub mod call_operand_owner;
pub mod cleanup_previous;
pub mod previous_storage;
pub mod owned_values;
pub mod protected;
pub mod deep_cleanup;
pub mod guards;
pub mod chain;
pub mod cleanup_call;
pub mod cleanup_preserve;
pub mod class_implements;
pub mod dynamic_instanceof;
pub mod destructor_throw;
pub mod initialize;
pub mod matches;
pub mod fatal_route;
pub mod fatal_site;
pub mod memory_fatal;
pub mod location;
pub mod scanned_location;
pub use location::{emit_location, emit_creation_line_load};
pub mod rethrow_current;
pub mod ref_cell_release;
pub mod previous;
pub mod throw_current;
pub mod throwable_trace;
pub mod uncaught_report;

pub use class_implements::emit_class_implements_interface;
pub use boxed_owner::emit_throwable_boxed_owners;
pub use cleanup_frames::emit_exception_cleanup_frames;
pub use call_operand_owner::emit_cleanup_call_operand_owner;
pub use protected::emit as emit_protected;
pub use protected::emit_status as emit_protected_status;
pub use chain::emit_exception_chain;
pub use cleanup_call::emit_cleanup_invoke;
pub use cleanup_preserve::emit_cleanup_preserve_exception;
pub use cleanup_call::emit_guarded_cleanup_call;
pub use dynamic_instanceof::emit_dynamic_instanceof;
pub use destructor_throw::emit_destructor_throw;
pub use initialize::emit_throwable_initialize;
pub use matches::emit_exception_matches;
// The fixed-data emitter defines the string this helper prints; both must agree on its bytes.
pub use matches::{ABSENT_MESSAGE, ABSENT_MESSAGE_SYMBOL};
pub use rethrow_current::emit_rethrow_current;
pub use ref_cell_release::emit_local_ref_cell_release;
pub use previous::emit_throwable_previous;
#[cfg(test)]
pub use throw_current::emit_throw_current;
pub use throw_current::emit_throw_current_for;
pub use throwable_trace::emit_throwable_trace;
pub use uncaught_report::emit_report_uncaught_exception;
pub use fatal_route::emit_fatal_route;
pub use fatal_site::emit_fatal_site_trace;
pub use memory_fatal::emit_memory_fatal_report;
pub use uncaught_report::{UNCAUGHT_EXIT_STATUS, UNCAUGHT_WARNING_MODE};
