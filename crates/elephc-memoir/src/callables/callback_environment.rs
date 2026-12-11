//! Purpose:
//! Stages native callback environment words and transfers temporary callback owners.
//!
//! Called from:
//! - The compiler chooses the callback target and any required PHP value conversion.
//!
//! Key details:
//! - A one-slot environment uses the descriptor layout's alignment.
//! - An owned environment entry releases its descriptor while preserving the result.
//! - A direct wrapper keeps the caller's result live while retiring its temporary box.

use crate::{Arch, Emitter};

/// Bytes reserved by a callback environment with one storage slot.
pub const SLOT_BYTES: usize = super::layout::CALLBACK_ENVIRONMENT_SLOT_BYTES;

/// Reserves one aligned callback environment slot.
pub fn emit_reserve_one_slot(emitter: &mut impl Emitter) {
    emitter.emit_reserve_temporary_stack(SLOT_BYTES);
}

/// Stores the first native word of a reserved callback environment.
pub fn emit_store_entry(emitter: &mut impl Emitter, register: &str) {
    emitter.emit_store_to_sp(register, 0);
}

/// Passes the environment storage address or a null when it has no slot.
pub fn emit_environment_arg(emitter: &mut impl Emitter, register: &str, present: bool) {
    if present {
        emitter.emit_temporary_stack_address(register, 0);
    } else {
        emitter.emit_load_int_immediate(register, 0);
    }
}

/// Retires the descriptor stored at the current stack top while preserving one result word.
pub fn emit_release_descriptor_preserving_result(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    emitter.emit_push_reg(result);
    emitter.emit_load_temporary_stack_slot(result, SLOT_BYTES);
    emitter.emit_call_label(crate::cleanup::NativeOwnerRelease::Callable.entry());
    emitter.emit_pop_reg(result);
}

/// Adapts a raw element to a temporary owned box for a direct native callback.
pub fn emit_boxed_input_wrapper<E: Emitter>(
    emitter: &mut E,
    closure_symbol: &str,
    box_element: impl FnOnce(&mut E),
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // reserve the boxed input and result slots
            emitter.instruction("stp x29, x30, [sp, #16]");                     // preserve the caller frame across the closure call
            emitter.instruction("add x29, sp, #16");                            // establish a stable frame base
            box_element(emitter);
            emitter.instruction("str x0, [sp, #0]");                            // keep the owned input box across the closure call
            emitter.instruction(&format!("bl {closure_symbol}"));               // invoke the closure body directly
            emitter.instruction("str x0, [sp, #8]");                            // keep the owned Mixed result
            emitter.instruction("ldr x0, [sp, #0]");                            // reload the owned input box
            emitter.instruction("bl __rt_decref_mixed");                        // retire the temporary argument box
            emitter.instruction("ldr x0, [sp, #8]");                            // return the owned Mixed result
            emitter.instruction("ldp x29, x30, [sp, #16]");                     // restore the caller frame
            emitter.instruction("add sp, sp, #32");                             // release the wrapper frame
            emitter.instruction("ret");                                         // return the closure result to the map helper
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the caller frame across the closure call
            emitter.instruction("mov rbp, rsp");                                // establish a stable frame base
            emitter.instruction("sub rsp, 32");                                 // reserve the boxed input and result slots
            emitter.instruction("mov rax, rdi");                                // move the raw element into the boxing result register
            box_element(emitter);
            emitter.instruction("mov QWORD PTR [rbp - 8], rax");                // keep the owned input box across the closure call
            emitter.instruction("mov rdi, rax");                                // pass the boxed cell as the closure parameter
            emitter.instruction(&format!("call {closure_symbol}"));             // invoke the closure body directly
            emitter.instruction("mov QWORD PTR [rbp - 16], rax");               // keep the owned Mixed result
            emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                // reload the owned input box
            emitter.instruction("call __rt_decref_mixed");                      // retire the temporary argument box
            emitter.instruction("mov rax, QWORD PTR [rbp - 16]");               // return the owned Mixed result
            emitter.instruction("leave");                                       // restore the caller frame
            emitter.instruction("ret");                                         // return the closure result to the map helper
        }
    }
}
