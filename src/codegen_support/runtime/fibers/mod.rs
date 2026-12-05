//! Purpose:
//! Emits runtime support for PHP 8.1-style cooperative Fibers.
//! Wires Memoir's coroutine storage into stack allocation, context switching, and public API helpers.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Memoir owns Fiber and Generator layout, lifecycle representation, argument slots, and payload initialization.
//! - Suspend, resume, and throw paths consume Memoir's semantic storage API so compiler code cannot duplicate physical geometry.

mod alloc;
mod api;
mod entry;
pub(crate) mod force_close;
mod switch;

pub(crate) use alloc::{emit_fiber_alloc_stack, emit_fiber_free_stack};
pub(crate) use api::{
    emit_fiber_construct, emit_fiber_get_current, emit_fiber_get_return, emit_fiber_resume,
    emit_fiber_start, emit_fiber_state_getter, emit_fiber_suspend, emit_fiber_throw,
    emit_fiber_throw_state_error,
};
pub(crate) use entry::emit_fiber_entry;
pub(crate) use switch::emit_fiber_switch;
