//! Purpose:
//! Compares an object with a string through the object's `__toString()`.
//!
//! Called from:
//! - The ordinary object-versus-string arms in `super`.
//!
//! Key details:
//! - `__rt_mixed_cast_string` owns the dispatch: it asks the eval bridge before it reads the
//!   class-id table, because an eval class that extends a compiled one keeps the parent's id.
//! - Its ownership flag tells a conversion (always an owned copy) from a class without
//!   `__toString()`, which PHP treats as unequal without raising an error.
//! - The converted string lives in a borrowed stack cell and is released after the comparison;
//!   an exception guard releases it when the retried comparison throws.
//! - The string operand is reloaded, since `__toString()` may have assigned to its reference.

use super::object_numeric_retry::emit_reload_operand;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch, try_handlers::EXCEPTION_GUARD_SLOT_SIZE};

/// Borrowed `Mixed` cell (tag, pointer, length) that carries the converted string.
const CELL: usize = 0;
/// Comparison result saved while the converted string is released.
const RESULT: usize = 24;
/// Exception guard record that owns the converted string during the comparison.
const GUARD: usize = 32;
/// Temporary stack space of one conversion.
const RESERVED: usize = GUARD + EXCEPTION_GUARD_SLOT_SIZE;

/// Emits `__rt_mle_object_string_right` (`left_object`) or `__rt_mle_object_string_left`.
pub(super) fn emit_compare_object_as_string(emitter: &mut Emitter, left_object: bool) {
    let string_side = if left_object { "right" } else { "left" };
    emitter.label(&format!("__rt_mle_object_string_{string_side}"));
    // -- convert the object; a Closure or a class without __toString() is unequal --
    match emitter.target.arch {
        Arch::AArch64 => {
            let (cell, tag) = if left_object { (0, 24) } else { (8, 48) };
            emitter.instruction(&format!("ldr x9, [sp, #{tag}]"));              // reload the runtime tag of the non-string operand
            emitter.instruction("cmp x9, #6");                                  // Closure descriptors share this arm but never convert
            emitter.instruction("b.ne __rt_mle_false");                         // a Closure is never loosely equal to a string
            emitter.instruction(&format!("ldr x0, [sp, #{cell}]"));             // borrow the object's boxed operand
            abi::emit_call_label(emitter, "__rt_mixed_cast_string");
            emitter.instruction("cbz x15, __rt_mle_false");                     // no owned result means the class has no __toString()
        }
        Arch::X86_64 => {
            let (cell, tag) = if left_object { (8, 32) } else { (16, 56) };
            emitter.instruction(&format!("cmp QWORD PTR [rbp - {tag}], 6"));    // Closure descriptors share this arm but never convert
            emitter.instruction("jne __rt_mle_false");                          // a Closure is never loosely equal to a string
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {cell}]")); // borrow the object's boxed operand
            abi::emit_call_label(emitter, "__rt_mixed_cast_string");
            emitter.instruction("test r11, r11");                               // did the cast publish an owned conversion?
            emitter.instruction("jz __rt_mle_false");                           // no owned result means the class has no __toString()
        }
    }

    // -- describe the converted string in a borrowed cell and guard its owner --
    let (string, length) = abi::string_result_regs(emitter);
    let result = abi::int_result_reg(emitter);
    let scratch = abi::temp_int_reg(emitter.target);
    abi::emit_reserve_temporary_stack(emitter, RESERVED);
    abi::emit_store_to_sp(emitter, string, CELL + 8);
    abi::emit_store_to_sp(emitter, length, CELL + 16);
    abi::emit_load_int_immediate(emitter, scratch, 1);
    abi::emit_store_to_sp(emitter, scratch, CELL);
    abi::emit_guard_owned_at_stack(emitter, string, "__rt_exception_release_owned", GUARD);

    // -- compare it with the string operand's current value --
    emit_reload_operand(emitter, left_object, RESERVED, &format!("__rt_mle_string_{string_side}_loaded"));
    let object_arg = abi::int_arg_reg_name(emitter.target, usize::from(!left_object));
    let string_arg = abi::int_arg_reg_name(emitter.target, usize::from(left_object));
    abi::emit_reg_move(emitter, string_arg, result);
    abi::emit_temporary_stack_address(emitter, object_arg, CELL);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x2, [sp, #{}]", RESERVED + 16));  // keep the structural recursion depth
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");               // keep the structural recursion depth
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_loose_eq_d");

    // -- release the converted string and return the comparison result --
    abi::emit_store_to_sp(emitter, result, RESULT);
    abi::emit_unguard_owned_at_stack(emitter, GUARD);
    abi::emit_load_temporary_stack_slot(emitter, result, CELL + 8);
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    abi::emit_load_temporary_stack_slot(emitter, result, RESULT);
    abi::emit_release_temporary_stack(emitter, RESERVED);
    abi::emit_jump(emitter, "__rt_mle_done");
}
