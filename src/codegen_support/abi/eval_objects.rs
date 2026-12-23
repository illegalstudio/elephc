//! Purpose:
//! Asks the eval bridge whether a raw object belongs to an eval-declared class that has
//! `__toString()`.
//!
//! Called from:
//! - Every native object-to-string route: the shared runtime casts and the EIR string contexts.
//!
//! Key details:
//! - An eval class that extends a compiled class keeps the compiled parent's class id in its
//!   object header, so class-id tables and vtables select the parent's method.
//! - Callers emit the probe only when the runtime links the eval bridge.
//! - The probe is a C call: every caller-saved register is lost and the stack must be aligned.

use crate::codegen_support::emit::Emitter;
use super as abi;

/// Leaves nonzero in the integer result register when the raw object in `receiver` converts to
/// a string through an eval-declared class. A native object always answers zero.
pub fn emit_eval_object_has_to_string(emitter: &mut Emitter, receiver: &str) {
    let argument = abi::int_arg_reg_name(emitter.target, 0);
    abi::emit_reg_move(emitter, argument, receiver);
    let probe = emitter.target.extern_symbol("__elephc_eval_dynamic_object_has_to_string");
    abi::emit_call_label(emitter, &probe);
}
