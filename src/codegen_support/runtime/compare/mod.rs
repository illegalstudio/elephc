//! Purpose:
//! Collects the runtime helpers that implement PHP's `==` (loose equality) for
//! values whose shape is only known at run time: boxed `Mixed` cells, arrays and
//! hashes compared pair-wise, and objects compared class-then-property.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - `__rt_mixed_loose_eq` is the single entry point every backend loose-equality
//!   fallback funnels through; the array and object walkers call back into it for
//!   element/property comparison, so all three share one PHP comparison table.
//! - `__rt_php_compare` is the *ordering* counterpart (PHP's `<`, `>`, `<=>` table) over
//!   unboxed `(tag, lo, hi)` triples; the single-array `min()` / `max()` reductions use it.
//! - Both tables convert an object compared with a string through `__rt_object_string_operand`,
//!   so either one can run user code and throw.
//! - Recursion carries an explicit depth argument instead of global state, so the
//!   helpers stay reentrant. Each level checks the stack floor and raises PHP's
//!   comparison call-stack `Error` below it (see `stack_error`); the depth is only
//!   a fallback cap for contexts without a published floor (see `MAX_LOOSE_EQ_DEPTH`).

mod array_loose_eq;
mod mixed_loose_eq;
mod obj_loose_eq;
mod object_string;
mod php_compare;
pub(in crate::codegen_support::runtime) mod stack_error;

pub use stack_error::emit_compare_stack_error;
pub use array_loose_eq::emit_mixed_array_loose_eq;
pub use mixed_loose_eq::emit_mixed_loose_eq;
pub use obj_loose_eq::emit_obj_loose_eq;
pub use object_string::emit_object_string_operand;
pub use php_compare::emit_php_compare;

/// Nesting cap the loose-equality walkers fall back to when no stack floor is published.
///
/// The walkers normally follow a structure as deep as the native stack allows and then
/// raise PHP's `Error: Maximum call stack size reached during comparison` (see
/// `stack_error`); a cyclic array/object graph ends the same way. When `_stack_limit` is
/// zero there is nothing to measure against, so they stop at this depth and report
/// inequality instead of recursing until the stack dies.
pub(crate) const MAX_LOOSE_EQ_DEPTH: i64 = 256;
